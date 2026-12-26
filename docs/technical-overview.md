# xms-app 技术文档

xms-app 是一个离线桌面文档助手：把本机文件夹里的 PDF、Word、PowerPoint、Excel、图片和文本收进一个本地索引，可以搜索、预览、打标签，用本地或在线模型问答，并能直接编辑文档、给 PDF 加水印（含隐形水印）和追溯泄露。

本文描述当前代码的实际结构，写给要维护或扩展它的开发者。更早的 [`README.md`](../README.md) 和 [`docs/DESIGN.md`](DESIGN.md) 是项目初期的设计稿，部分内容已过时（例如只写了 Tesseract OCR，没有 PaddleOCR；"app 待建"）。

## 1. 技术栈

| 层 | 选型 |
|---|---|
| 桌面壳 | Tauri 2（Rust） |
| 前端 | React 19 + TypeScript + Vite |
| 核心库 | Rust crate `xms-core`（独立仓库，按固定提交作为 git 依赖引用），与界面无关 |
| 存储与搜索 | SQLite（rusqlite，内置编译）+ FTS5 trigram，WAL 模式 |
| 文档渲染与编辑 | storytold 的 Rust 开源库：craft-libs（hayro PDF）、pdfcraft、wordcraft、deckcraft、gridcraft，按固定提交引入 |
| OCR | PaddleOCR PP-OCRv4（ONNX Runtime）优先，Tesseract 作后备 |
| 本地模型 | llama.cpp（`llama-cpp-2`），GGUF 格式，进程内运行 |

整个运行期不依赖网络。唯一会联网的是用户主动触发的两件事：下载模型文件，以及使用在线聊天模型 API。

## 2. 目录结构

```
xms-app/
├─ Cargo.toml            工作区；第三方库的固定提交；deckcraft 的本地补丁
├─ crates/
│  └─ xms-cli/           命令行前端，用来脚本化和验证核心
├─ app/
│  ├─ src/               React 前端
│  ├─ src-tauri/         Tauri 壳：把 xms-core 包成命令
│  └─ dist/              前端构建产物（可再生）
├─ craft/                第三方源码的本地副本（见第 9 节）
├─ models/paddle/        OCR 模型：det.onnx、cls.onnx、rec.onnx、keys.txt
├─ tests/                样例文件，供手工和集成测试使用
├─ .build-tools/libclang bindgen 需要的 libclang.dll
└─ docs/                 本文档
```

工作区成员：`xms-cli`、`app/src-tauri`。核心库 `xms-core` 独立维护在 https://github.com/lumpchen/xms-core ，本仓库通过固定提交的 git 依赖引用（Cargo.lock 记录具体提交）。

## 3. 总体架构

```
┌────────────────────────── Tauri 窗口 (WebView2) ─────────────────────────┐
│ React 界面：侧栏 / 结果列表 / 预览与编辑 / 问答 / 设置                      │
└───────────────▲──────────────────────────────────────────────────────────┘
                │ invoke（约 150 个命令）+ 事件（扫描进度、下载进度等）
┌───────────────┴────────────── app/src-tauri ─────────────────────────────┐
│ lib.rs：命令 | AppState（各类编辑会话表） | watch.rs 目录监听               │
│ ask.rs / models.rs / remote.rs / embed.rs / edit_ai.rs                    │
└───────────────▲──────────────────────────────────────────────────────────┘
                │ 每个命令在工作线程池上独立打开一个 Library
┌───────────────┴──────────────── xms-core ────────────────────────────────┐
│ db / scan / extract / search / tags / chunks / ask / preview              │
│ pdf_edit / docx_edit / pptx_edit / pptx_show / ai_edit                    │
│ forensic / deliveries / unlock / fonts / history / stats / llm / embed    │
└───────────────▲──────────────────────────────────────────────────────────┘
                │
        SQLite 单文件库（%APPDATA%\com.xms.app\library.db）
```

几个关键设计：

- **核心与界面解耦。** 所有业务逻辑在 `xms-core`，Tauri 层只是薄封装，所以 CLI 和测试可以不启动界面。
- **每个命令各开一个数据库连接。** SQLite 用 WAL 模式，长时间的扫描在自己的线程里跑，不会阻塞搜索和预览。
- **编辑会话放在内存。** `AppState` 里有四张表：PDF 编辑、Word 编辑、PPT 编辑、放映，键是会话号，值是 `Arc<Mutex<会话>>`。打开文件得到会话号，之后所有操作带这个号。
- **原文件从不被改。** 所有编辑只改内存里的工作副本，保存一律"另存为新文件"。
- **解析不可信文件时防崩溃。** 工作区不设 `panic = "abort"`，扫描和缩略图都用 `catch_unwind` 包住文档解析器，一个坏文件不会拖垮整个应用。

## 4. 核心库模块（`xms-core` 仓库 `src/`）

### 4.1 收集与索引

| 模块 | 职责 |
|---|---|
| `db.rs` | 建表、`Library`（数据库句柄）、设置的读写 |
| `scan.rs` | 增量扫描：按"大小 + 修改时间"判断是否变化，清理已删除文件，跳过隐藏目录和 `node_modules`，跳过 Office 临时文件 |
| `extract/` | 提取元数据和正文，见下 |
| `chunks.rs` | 把正文切成几句话一块的片段，存入 `chunks` 表，供问答检索 |
| `search.rs` | 全文搜索、排序、高亮片段、按页命中 |
| `tags.rs` | 标签：创建、删除、打标、去标，`/` 表示层级，名称大小写不敏感 |
| `stats.rs` | 各文件夹的数量统计，给设置页用 |

**文档状态**（`documents.status`）：`pending`（待提取）、`ok`、`partial`、`needs_ocr`（扫描件，OCR 不可用时的状态）、`ocr_unavailable`、`unsupported`（旧版 `.doc/.xls/.ppt`，只记元数据）、`error`。OCR 变得可用后，`needs_ocr` 和 `ocr_unavailable` 的文档会在下次扫描时被重新排队。

**提取**（`extract/mod.rs`）：

- 文本类（txt/md/csv/log/json）：自动识别 UTF-8、UTF-16、GBK。
- docx/pptx/xlsx：优先用 wordcraft、deckcraft、gridcraft 解析出的文档取文本（`extract/craft.rs`），这样搜索的内容和预览显示的一致；失败时退回到直接读 XML（`extract/office.rs`）。Word 的分页和幻灯片之间用换页符分隔。
- odt/ods/odp：读 `meta.xml`、`content.xml`。
- PDF：先取文本层；没有文本层时走 OCR。
- 图片：走 OCR。
- 单个文档的索引文本上限 4 MB。

**OCR**（`extract/ocr.rs`、`extract/paddle.rs`）：优先 PaddleOCR（检测 + 识别，ONNX Runtime 运行，不需要 Python），结果为空或失败时用 Tesseract。扫描版 PDF 先把页面渲染成图再 OCR，页数上限由 `XMS_OCR_MAX_PAGES` 控制。

**搜索**（`search.rs`）：`doc_fts` 是 FTS5 虚表，用 trigram 分词器，所以子串匹配对中文也有效，无需分词。多个词之间是 AND；不足 3 个字符的词退化为 `LIKE`。结果带 `<mark>` 高亮的片段。

### 4.2 预览

`preview.rs` 在进程内渲染，不调用外部程序：

| 格式 | 渲染方式 |
|---|---|
| PDF | craft-pdf（hayro 栅格化） |
| docx | wordcraft 排版后渲染 |
| pptx | deckcraft 渲染 |
| xlsx | gridcraft 引擎；表格视图直接取单元格，导出 PDF 用 gridcraft 转 PDF |
| 图片 | image crate 解码和缩放 |

缩略图在扫描时生成（每个文档的第一页或第一张幻灯片），以 PNG 存在 `thumbnails` 表。`fonts.rs` 管用户额外添加的字体目录，交给 Word 和 PPT 渲染器使用；中日韩字体的查找顺序是 `XMS_CJK_FONT`、程序旁的 `fonts/NotoSansCJKsc-Regular.otf`、系统字体。

### 4.3 编辑

三个编辑器结构相似：会话持有一份内存副本，每一步操作可撤销和重做，坐标来自排版结果（点击页面上某点就是文本里的某个位置）。

| 模块 | 内容 |
|---|---|
| `pdf_edit.rs` | 页面旋转、插入、删除、提取、重排；加文字、图片、页眉页脚、水印、背景、Bates 编号；改已有的页面元素；加密保护 |
| `docx_edit.rs` | Word 就地编辑：光标和选区、输入、删除、回车、方向键、字符和段落格式；表格（增删行列、底纹）；图片和形状（移动、缩放、旋转、裁剪、替换、环绕方式、层级、复制、删除）；撤销用整份文档快照 |
| `pptx_edit.rs` | PPT 就地编辑：文本框内编辑和格式；幻灯片操作（复制、删除、移动、隐藏）；表格（单元格编辑、增删行列、填充）；图片和形状（移动、缩放、旋转、填充、边框、层级、复制、裁剪、替换、插入图片）；撤销分两种：文本步骤和整份幻灯片快照 |
| `pptx_show.rs` | 幻灯片放映：当前页、动画步骤、切换效果、备注；由 DeckCraft 的放映状态决定一次点击做什么，本模块把结果转成画面 |
| `ai_edit.rs` | 对话式编辑：模型把一句话转成经过检查的小操作（加水印、转页等），再由 PDF 编辑器执行。**模型从不接触文件** |

PPT 编辑所依赖的 DeckCraft 做了本地补丁（`craft/deckcraft-xms`），加了表格单元格的版面信息输出，详见第 9 节。Word 和 PPT 编辑器改动绘图对象后，会重置版面缓存，因为缓存感知不到图形尺寸变化。

### 4.4 水印与追溯

- **显式水印**（`pdf_edit.rs`）：可见的文字或图片水印。
- **隐形水印**（`forensic.rs`）：把一个 32 位的"发放编号"加 16 位 CRC 藏进页面的像素里。每份副本叠加一层很淡的重复纹理（128×128 的图块，把页面压暗几个灰度级），图块由"每个比特一个带密钥的随机图案"加一个已知的同步图案叠成。读取时把图片折叠成一个图块，找到同步图案的位置，再逐位做相关。
  - 能抗：不同缩放、JPEG 压缩、裁出一块、轻微亮度变化。
  - 不能抗：拍屏幕的照片、大幅裁剪、多份副本互相比对。
  - 算法版本号 `ALGO_VERSION` 随每次发放记录，改算法时必须递增并保留旧版读取代码。
- **发放记录**（`deliveries.rs`）：`deliveries` 表记录每份副本发给了谁、文件、时间、算法版本和强度。从泄露的截图读出编号后在这里查人。
- **密钥**：不是证书，而是 32 字节的对称密钥，随机生成，十六进制存在库的 `settings` 表，键为 `forensic_key`。持有密钥的人既能读出水印，也能伪造水印。设置页的"水印密钥"可以显示密钥标识（SHA-256 前 4 字节）、导出（文本文件，首行 `xms-watermark-key v1`，次行十六进制）和导入。导入新密钥后，用旧密钥做的水印将无法识别。导出文件没有加密。

### 4.5 问答与模型

- `ask.rs`：把自然语言问题拆成检索词（拉丁词去停用词；中文做三字窗口，适配 trigram 索引），先用全文索引找相关文档，再在文档里挑最相关的片段；有嵌入向量时再混入向量检索结果。每次取最多 10 个文档、每文档 3 个片段、总共约 5000 字符送给模型，并要求回答带 `[1]` 这样的引用，可点开对应页。
- `chunks.rs`：片段表 `chunks`，含页码、顺序、文本、嵌入模型名和向量。
- `embed.rs` / `llm.rs`（feature `llm`）：llama.cpp 进程内运行嵌入模型和聊天模型。
- 界面层（`app/src-tauri`）：
  - `models.rs`：模型配置、可下载的本地模型目录、下载和取消。下载源默认 Hugging Face，也可选镜像 hf-mirror.com。
  - `remote.rs`：在线聊天模型，任何兼容 OpenAI 接口的服务（OpenAI、DeepSeek、Moonshot、通义、Ollama 等）。
  - `embed.rs`：嵌入模型的选择、下载，以及后台给所有片段补向量的任务。
  - `ask.rs`：问答命令、历史、取消。

注意：在线模式只把**问题文本和检索到的片段**发给所配置的服务。对话式编辑（`edit_ai.rs`）只发请求文字，不发文档。在线服务的地址、模型名和 API 密钥以 JSON 形式保存在库的 `settings` 表（键 `llm`），**是明文**。

### 4.6 其他

| 模块 | 内容 |
|---|---|
| `unlock.rs` | 受密码保护的 PDF：输入的密码只用一次生成无密码副本，副本只放内存、仅本次运行有效，密码和副本都不写盘 |
| `history.rs` | 搜索历史和问答历史 |
| `model.rs` | 对外的数据结构（`Document`、`Source`、`SearchHit`、`SearchQuery`、默认扩展名等） |

## 5. 数据库

文件：`%APPDATA%\com.xms.app\library.db`（WAL 模式，开启外键）。命令行默认用 `./xms.db`，可用 `--db` 或 `XMS_DB` 指定。

| 表 | 内容 |
|---|---|
| `sources` | 被收集的文件夹、扩展名列表；`removing=1` 表示正在后台清除，所有查询都会隐藏 |
| `documents` | 每个文件一行：路径、大小、修改时间、哈希、标题、作者、日期、页数、状态、错误 |
| `doc_fts` | FTS5 虚表（`name`、`content`，trigram），rowid 即 `documents.id` |
| `tags`、`document_tags` | 标签及关联 |
| `recent_access` | 最近访问时间 |
| `thumbnails` | 每个文档的 PNG 缩略图 |
| `chunks` | 问答用的文本片段和向量 |
| `ask_history`、`search_history` | 历史 |
| `deliveries` | 隐形水印的发放记录 |
| `settings` | 键值设置：`llm`、`forensic_key`、字体目录等 |

## 6. 前端（`app/src`）

- `App.tsx`：整体布局和状态；`api.ts`：对每个 Tauri 命令的类型化封装；`types.ts`：共享类型；`mock.ts`：仅开发时用，在普通浏览器里用 `npm run dev` 就能看界面，无需 Tauri。
- `components/`：
  - 浏览：`Sidebar`、`ResultList`、`DetailPane`、`Thumb`、`FolderStats`、`FolderTypes`。
  - 预览与编辑：`PreviewViewer`（预览主体，顶部有"保存为新文件…"和"导出 PDF"）、`PageGrid`、`PageItemsLayer`、`SheetGrid`、`SlideShow`（含 WebGL 切换效果 `transitionGl`）、`DocxEditLayer` 加 `DocxToolbar`（Word 与 PPT 共用的功能区工具栏：编辑、字体、段落、表格、形状、图片六组）、`useDocxEditor`、`usePdfEditor`。
  - 问答：`AskDialog`、`AskHistory`、`AiChatPanel`。
  - 设置：`SettingsDialog`（含"水印密钥"页）、`ModelSettings`、`EmbedSettings`。
  - 其他对话框：`AddContentDialog`、`EncryptDialog`、`ForensicDialog`、`TraceDialog`、`UnlockForm`。
- 国际化：`i18n.ts` 以中文原文作为键，英文译文在 `i18n/en.*.ts`；带参数的写法是 `t("已导出到 {path}", { path })`。新增界面文字必须同时补英文。
- Word/PPT 编辑界面：页面上叠一层透明的编辑层（`DocxEditLayer`），负责点击、拖选、键盘、对象的移动缩放旋转手柄；真正的光标、选区和版面都在后端，前端只把鼠标和键盘事件翻译成命令，再显示后端渲染出的图。

## 7. Tauri 命令一览（`app/src-tauri/src/lib.rs`）

按功能分组（共约 150 个，全部在 `generate_handler!` 里登记）：

| 分组 | 命令前缀或示例 |
|---|---|
| 文件夹与扫描 | `list_sources`、`add_source`、`remove_source`、`set_source_extensions`、`start_scan`、`is_scanning`、`default_extensions` |
| 搜索与浏览 | `search`、`count_documents`、`status_counts`、`source_stats`、`format_counts`、`get_document`、`get_content`、`touch_document`、`list_tags`、`tag_document`、`untag_document`、`delete_tag` |
| 预览 | `get_thumbnail`、`render_preview`、`grid_meta`、`grid_cells`、`page_layer`、`trace_preview` |
| 文件操作 | `open_document`、`reveal_document`、`trash_document(s)`、`open_copy`、`export_pdf` |
| PDF 编辑 | `edit_*`：打开、旋转、删除、移动、插入空白页或 PDF、加内容、加文字或图片、改页面元素、撤销重做、渲染、另存为、提取、加密 |
| PDF 解锁与水印 | `unlock_pdf`、`edit_forensic`、`edit_forensic_batch`、`trace_leak`、`forensic_key_id`、`export_forensic_key`、`import_forensic_key` |
| Word 编辑 | `docx_*`：打开、点击、选词、全选、输入、按键、格式、撤销重做、渲染、另存为、`docx_table`、`docx_object`、`docx_insert_picture` |
| PPT 编辑 | `pptx_*`：同上，另有 `pptx_slide_insert/duplicate/delete/move/hide`、`pptx_table`、`pptx_object`、`pptx_insert_picture` |
| 放映 | `show_open/close/next/prev/goto/frame/prefetch/step_done`、`show_transition_pack`、`show_step_pack` |
| 问答与模型 | `ask`、`ask_document`、`ask_cancel`、各类历史；`list_models`、`get/set_llm_config`、`test_api`、`download_model`、`cancel_download`、`delete_model`；嵌入模型相关 |
| 字体 | `list_fonts`、`get/set_font_dirs` |
| 对话式编辑 | `plan_edit`、`apply_watermark` |

后台线程：`watch.rs` 监听所有来源文件夹，文件系统安静一小段时间后触发增量扫描。

## 8. 构建、测试与打包

环境：Rust 1.95 以上、Node.js、CMake、Visual Studio 的 C++ 工具链、`libclang.dll`（放在 `.build-tools/libclang/`，路径写在 `.cargo/config.toml` 里）。首次构建需要联网拉取 git 依赖。CMake 找不到 Visual Studio 时用环境变量 `CMAKE_GENERATOR` 指定。

xms-core 的 feature：

| feature | 作用 |
|---|---|
| `pdf-preview` | PDF 渲染 |
| `pdf-edit` | PDF 编辑（含 pdf-preview） |
| `word-preview` | Word 渲染，同时启用 `docx_edit` |
| `pptx-preview` | PPT 渲染，同时启用 `pptx_edit`、`pptx_show` |
| `excel-preview` | Excel 渲染（含 pdf-preview） |
| `image-preview` | 图片解码缩放 |
| `llm` | llama.cpp 本地模型（要编译 C++） |
| `paddle-ocr` | PaddleOCR（ONNX Runtime） |

常用命令（PowerShell 或 bash 均可，bash 里先把 CMake 加进 PATH）：

```powershell
# 开发运行
cd app; npx tauri dev

# 检查
cargo check -p app
cd app; npx tsc --noEmit

# 测试
cargo test            # 本仓库（xms-cli / app）
# 核心库的测试在 xms-core 仓库里运行：
# cargo test --release --features pptx-preview --lib pptx_
# cargo test --release --features word-preview --lib docx_edit
# cargo test --release --lib key_tests
# cargo test            # 全部（含 tests/ 下的集成测试）

# 打包安装程序
cd app; npx tauri build
```

打包产物在 `target\release\bundle\`：`msi\xms-app_0.1.0_x64_en-US.msi` 和 `nsis\xms-app_0.1.0_x64-setup.exe`。安装包会带上 `models/paddle/` 的 OCR 模型和 `app/src-tauri/tesseract/` 目录（`tauri.conf.json` 的 `resources`）。后者目前只有一份 README，没有放 Tesseract 程序本身，所以 Tesseract 后备只在用户自己装了它（或设了 `XMS_TESSERACT`）时才有效。NSIS 包默认装到 `%LOCALAPPDATA%\xms-app`。

注意事项：

- 在前台长时间运行 `cargo` 容易被工具超时杀掉，长任务请放后台。
- 开发模式下依赖也按 `opt-level = 3` 编译（见根 `Cargo.toml`），否则文档渲染在调试版里慢很多倍。
- 内容安全策略（CSP）限制前端只能连本机和 Tauri IPC。
- `target/` 会增长到几十 GB（调试版加发布版），可以随时删除，下次构建会重新生成。

## 9. 第三方源码与补丁

- 渲染和编辑库以 **固定提交的 git 依赖** 引入，版本集中写在根 `Cargo.toml` 的 `[workspace.dependencies]` 和 `[patch.crates-io]`。`craft-libs` 升级时，`craft-pdf` 和 `[patch.crates-io]` 里所有条目要一起改。
- `craft/` 是这些源码的本地副本，方便阅读和打补丁。其中 `craft/deckcraft-xms` 是带 xms 改动的 DeckCraft，通过 `[patch."https://github.com/storytold/deckcraft"]` 指向本地路径，所以**构建会用到它**，不能删。xms-core 仓库也带一份相同的 `craft/` 以便独立构建和测试；由于 Cargo 会忽略依赖清单里的 `[patch]`，本仓库根 `Cargo.toml` 也必须保留相同的 `[patch]` 段，升级这些固定提交时两边要一起改。主要改动：渲染输出里增加表格每个单元格的版面（`PlacedTable`、`PlacedCell`），即使单元格为空也排版，用于点击定位。
- wordcraft 是固定提交 `700c309` 的 git 依赖（本地 `craft/wordcraft` 是另一个版本，仅供阅读）。
- DeckCraft 自带的 AGENTS.md、CLAUDE.md 规则只适用于它自己的仓库，不适用于 xms-app。

## 10. 环境变量

| 变量 | 作用 |
|---|---|
| `XMS_DB` | 命令行用的数据库路径 |
| `XMS_TESSERACT`、`XMS_OCR_LANGS` | Tesseract 程序路径、语言（默认 `chi_sim+eng`） |
| `XMS_PADDLE_DIR` | PaddleOCR 模型目录（否则找程序旁的 `paddle/`、`models/paddle/`） |
| `XMS_OCR_MAX_PAGES`、`XMS_OCR_DEBUG` | 扫描版 PDF 的 OCR 页数上限、调试输出 |
| `XMS_LLM_MODEL`、`XMS_EMBED_MODEL` | 指定聊天模型、嵌入模型的 `.gguf` 文件 |
| `XMS_LLM_THREADS`、`XMS_LLM_DEBUG` | 本地模型线程数、调试输出 |
| `XMS_CJK_FONT` | 中日韩字体文件 |
| `CMAKE_GENERATOR` | 构建 llama.cpp 时指定 Visual Studio 版本 |

另有若干 `XMS_*` 变量只用于测试夹具（如 `XMS_PDFS`、`XMS_BIG_FILE`、`XMS_TABLE_PDF`）。

## 11. 数据位置与安全要点

| 项 | 位置 | 说明 |
|---|---|---|
| 数据库 | `%APPDATA%\com.xms.app\library.db` | 索引、标签、历史、设置、发放记录 |
| 模型文件 | 应用数据目录下的 `models/` | 聊天和嵌入用的 GGUF，不随安装包发布 |
| 水印密钥 | 数据库 `settings` 表 `forensic_key` | 明文十六进制；新建库会生成新密钥，旧水印无法识别 |
| 在线 API 密钥 | 数据库 `settings` 表 `llm` | 明文 JSON |
| PDF 密码 | 仅内存 | 不写盘 |

需要留意的点：

1. 数据库文件里有水印密钥和在线 API 密钥，备份或分享数据库等于交出这些密钥。
2. 导出的密钥文件没有加密；如需口令保护，是后续可做的改进。
3. 中文图片水印、macOS 兼容修复、已出错 PDF 的重新入队，评估后暂不做，不在当前范围。

## 12. 已知限制

- 旧版 `.doc`、`.xls`、`.ppt` 只收集和记录元数据，不提取正文。
- trigram 搜索没有词形和同义词理解，排序靠 FTS5 的 `rank`。
- Word 和 PPT 编辑器的界面交互（手柄拖动、裁剪、功能区工具栏等）已通过后端测试验证逻辑，但没有自动化的界面测试。
- PPT 表格新增列后，表格总宽度可能超出幻灯片，目前没有自动缩放。
- 隐形水印不抗拍屏。
- 代码没有纳入 git（当前目录不是仓库）。
