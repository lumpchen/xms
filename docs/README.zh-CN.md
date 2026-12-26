<p align="center">
  <img src="../app/src-tauri/icons/icon.png" alt="xms-app 图标" width="112" />
</p>

# xms-app

**离线桌面文档助手 · 本地文档 RAG 与文档工具集**

我一直在做文档 RAG 相关的工作，工作电脑里积累了超过 20 GB 的文档：PDF、PPTX、DOCX、XLSX、Markdown 等各种格式，而且很多文件名和内容毫无关系。每次想找“上个月做的那个关于 RAG 技术发展趋势的 PPTX 放到哪里了”，都像大海捞针。Everything 这类只能搜文件名的工具解决不了；在线 RAG 系统虽然好用，但我既不想也不能把电脑里的文档全部上传到云系统，也不愿意为各种收费 SaaS 付费。

所以我用 Claude 写了 **xms-app**：不挪动、不上传文件，直接给本机文档原来所在的目录建立本地索引，并且**默认完全离线运行**，数据始终留在本机。建索引、搜索、预览、内置 PaddleOCR 识别、编辑、水印以及使用本地 GGUF 模型的问答都在本机完成，无需联网。在线 LLM API 仅作为可选项：只有当你主动选择在线模型问答时，问题文本和检索到的文档片段才会发送到对应 API。

**下载：** [macOS Apple Silicon](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_aarch64.dmg) · [macOS Intel](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64.dmg) · [Windows x64 (.exe)](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64-setup.exe) · [Windows x64 (.msi)](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64_en-US.msi) · [全部发布版本](https://github.com/lumpchen/xms-app/releases)

简体中文 | [English](../README.md)

![xms-app 界面截图](xms_cn.png)

---

## xms-app 能为你做什么

1. **原地索引，自动更新**
   - 只需指定本机的文档目录，不需要挪动或上传文件
   - 支持为每个目录单独指定需要索引的文档格式
   - 增量扫描并监听文件变化自动更新索引；移除目录会同步删除对应索引（磁盘文件不受影响）
2. **支持多种文档格式**
   - 支持 Office（DOCX / PPTX / XLSX）、PDF、Markdown、纯文本、图片等常见格式
   - 扫描版 PDF 自动 OCR 后建立索引
3. **关键词检索、语义检索、标签过滤与 OCR**
   - 支持文档 tag 过滤，以及针对文件名、标题、正文的快速关键词全文检索（支持中文子串）
   - 可选嵌入模型做 Semantic search，按意思找内容，而不只是匹配字面关键词
   - 离线 OCR：内置 PaddleOCR，Tesseract 作为后备，覆盖扫描版 PDF 和图片
4. **文档预览与强大的 PDF 工具**
   - 进程内预览 PDF、Word、PowerPoint、Excel、Markdown/文本和图片，支持文本查找与高亮
   - PDF 提供大量操作：页面旋转、插入、删除、提取、重排；文字和图片编辑；页眉页脚；加密保护
   - 支持可见水印与隐形水印，记录发放信息，并从泄露的截图或 PDF 追溯对象
5. **Office 编辑与 PPT 演示**
   - DOCX / PPTX 支持简单的文字、格式、表格、图片和形状编辑
   - PPTX 还支持幻灯片复制、删除、重排、隐藏，以及带转场和动画的演示放映
6. **本地 AI 问答与 AI 编辑（取决于电脑性能）**
   - 电脑性能足够时，可下载轻量级 GGUF 模型，进行本地文档问答、语义检索和对话式 AI 编辑
   - 也支持可选的 OpenAI 兼容在线接口

---

## 功能详解

### 收集、索引与搜索

- 添加多个本机文件夹作为资料源，自定义要收集的文件类型；增量扫描（按大小 + 修改时间），自动移除已删除文件，后台监听目录变化并自动重扫。
- 提取文件名、标题、作者、日期、页数、正文；文本编码自动识别 UTF-8 / UTF-16 / GBK。
- 基于 SQLite FTS5 trigram 的本地全文搜索：文件名、标题、正文一起搜，中文子串无需分词；结果带高亮片段和命中页码。
- 按类型、状态、标签筛选；按相关度、名称、大小、类型、修改时间、加入时间排序；支持列表、紧凑、画廊视图；支持最近添加、最近访问、重复文件视图和搜索历史。
- 层级标签：名称大小写不敏感，`finance/contract` 形式表示层级，多标签按 AND 过滤。

### 预览、放映与查找

- 进程内渲染，不调用外部程序：PDF、Word、PowerPoint、Excel、Markdown/文本、图片均可预览，扫描时生成缩略图。
- 大图预览弹窗支持缩放、适应窗口、滚轮缩放、拖拽平移、翻页、跳页。
- Word / PowerPoint 页面可选中并复制文字，也可选中图片复制为图像。
- PowerPoint 支持完整放映模式（F5）：转场效果、逐步构建动画、演讲者备注、隐藏幻灯片跳过、键盘/鼠标翻页。
- **文本查找**：所有预览弹窗都支持 `⌕ 查找` 或 `Ctrl/⌘ + F`；显示匹配序号/总数，支持上一个/下一个、区分大小写、Esc 关闭查找。PDF / Word / PPT 在页面上高亮匹配位置；文本/Markdown 高亮正文；Excel 跨工作表定位并选中匹配单元格。
- 提取的文本可以在详情面板展开查看；PDF 支持密码解锁（密码只用于本次运行，不写盘）。

### 编辑与导出

- **PDF 编辑**：旋转、插入空白页或从其他 PDF 插入页面、删除、提取、重排；添加文字、图片、页眉页脚、水印、背景、Bates 编号；点选已有的文字/图片进行移动、改字或替换；设置打开密码和权限密码；撤销/重做。
- **Word（.docx）编辑**：页面内直接编辑文字和光标；字体、字号、粗体/斜体、下划线、颜色、对齐、高亮；表格增删行列与底纹；图片和形状的移动、缩放、旋转、裁剪、替换、环绕方式和层级、复制、删除。
- **PowerPoint（.pptx）编辑**：幻灯片内文字与格式编辑；表格单元格编辑、增删行列、填充；图片/形状的移动、缩放、旋转、填充、边框、裁剪、替换、层级；幻灯片复制、删除、移动、隐藏；撤销/重做。
- **导出**：Word、PowerPoint、Excel 可导出为 PDF；Excel 可导出 PDF；所有编辑都作用于内存工作副本，**原文件不会被修改**，一律另存为新文件。
- **对话式编辑**：用一句话描述修改（例如加水印、旋转页面），模型转换为经过检查的操作，由你确认后由编辑器执行；模型不会接触文件内容。

### OCR（离线）

- 内置 **PaddleOCR PP-OCRv4**（ONNX Runtime），模型放在 `models/paddle/`，随桌面安装包发布，无需 Python。
- 支持图片 OCR，以及扫描版 PDF：先渲染页面再识别（默认最多识别前 30 页，可用 `XMS_OCR_MAX_PAGES` 调整）。
- OCR 不可用或结果为空时，可回退到本机的 **Tesseract**（需自行安装，设置 `XMS_TESSERACT` 或加入 PATH）。

### 本地问答与语义检索

- 内置 **llama.cpp**，直接在本机运行 GGUF 模型，不需要联网。
- 设置 → 模型 中可以一键下载 Qwen2.5 1.5B / 3B / 7B Instruct（Q4_K_M）或手动放入 GGUF 文件；下载源默认 Hugging Face，可选 hf-mirror.com 镜像。
- 也可以配置任何兼容 OpenAI 接口的在线模型服务（OpenAI、DeepSeek、Moonshot、通义、Ollama 等）。这是可选功能：使用在线模型问答时，问题和检索到的文档片段会发送到对应 API 以生成回答；机密文档请使用本地模型，确保全部数据不出本机。
- 问答流程：先从文档全文索引（可选再加向量检索）找出相关片段，再交给模型回答；回答中的 `[1]` 引用可点击跳到原文页；保存问答历史。
- 可下载 `bge-m3` 嵌入模型，为文档片段生成向量，让检索可以按意思匹配而不只是字面匹配。

### 水印与泄露追溯

- **可见水印**：PDF 页面文字或图片水印。
- **隐形水印 / 数字指纹**：给每一位收件人生成一份看不出区别的 PDF 副本，把发放编号用密钥生成的淡纹理藏进页面像素；缩放、JPEG 压缩、局部裁剪、轻微亮度变化后仍可读取。
- **发放记录与泄漏追溯**：记录每份副本发给谁、文件、时间、算法版本和强度；从泄露的截图或 PDF 里读出编号，查出对应收件人；侧栏的“追查泄漏”入口可直接拖入图片/PDF 检测。
- **密钥管理**：设置 → 水印密钥 可查看标识、导出和导入 32 字节密钥。注意：密钥文件和数据库中的密钥均为明文保存，请妥善保管；更换密钥后旧水印无法再识别。

### 可调设置

- **设置 → 文件夹**：添加/移除资料文件夹；为每个文件夹选择要收集的扩展名；重新扫描；查看各文件夹按格式/状态的统计和失败原因。
- **设置 → 索引**：调整大文件阈值（默认 64 MB）、大文件索引页数（默认 30 页）、超大 Word/Excel 读取正文大小（默认 8 MB）；保存后会自动重新扫描受影响的文档。超过大文件阈值的文档只索引前几页（Word/Excel 为正文开头），更大的文件仅保留文件名和元数据。
- **设置 → 字体**：添加额外字体文件夹，解决文档字体缺失时的预览渲染。
- **设置 → 模型**：本地模型下载/选择（完全离线）；也可以选择配置并测试在线接口（使用在线模型问答时会把问题和检索到的片段上传到该服务）；以及嵌入模型设置。
- **设置 → 水印密钥**：生成和识别 PDF 隐形水印指纹所用的 32 字节密钥。页面显示密钥标识（区分不同密钥）；可以导出密钥文件备份，或在新电脑/重装后导入。要**追溯泄露来源**必须使用同一把密钥：通过侧栏 **追查泄漏**（或命令行 `xms-app trace <截图|PDF>`）读取泄露截图/PDF 中隐藏的发放编号，再在发放记录里查出对应收件人、文件和发放时间。密钥文件和数据库中的密钥均为明文保存；更换成其他密钥后，旧密钥制作的水印将无法识别，需要重新导入旧密钥才能追溯。
- **设置 → 语言**：在中文和 English 之间切换界面语言。

---

## 支持的格式

| 格式 | 扩展名 | 能做什么 | 备注 |
|---|---|---|---|
| **PDF** | `.pdf` | 文本层 + OCR · 预览 + 查找 · 编辑 + 加密 | 另存为新 PDF |
| **Word** | `.docx` | 元数据 + 正文 · 预览 + 查找 · 就地编辑 | 导出 PDF；`.doc` 仅元数据 |
| **PowerPoint** | `.pptx` | 元数据 + 正文 · 预览 + 放映 + 查找 · 就地编辑 | 导出 PDF；`.ppt` 仅元数据 |
| **Excel** | `.xlsx`、`.xlsm` | 元数据 + 正文 · 表格网格 · 跨工作表查找定位 | 只读预览；导出 PDF；`.xls` 仅元数据 |
| **OpenDocument** | `.odt`、`.ods`、`.odp` | 元数据 + 正文 · 搜索 | 暂不支持页面预览与编辑 |
| **文本 / Markdown** | `.txt`、`.md`、`.csv`、`.log`、`.json` | 全文索引 · 文本 / Markdown 预览 + 查找 | 自动识别编码 |
| **图片** | `.png`、`.jpg`、`.jpeg`、`.bmp`、`.webp`、`.tif`、`.tiff` | OCR 识别文字（可用时） · 图片预览 | — |
| **旧版 Office** | `.doc`、`.xls`、`.ppt` | 仅记录元数据 | 不支持正文提取 |

> 说明：加密 PDF 需要输入密码后在内存中解锁；扫描版 PDF 和图片在 OCR 可用时才能识别文字。

---

## 怎么使用

### 1. 添加文件夹并扫描

1. 点击左下角 **设置 → 文件夹 → 添加文件夹…**，选择本机目录。
2. 在弹出的窗口中选择要扫描的文件类型（默认只选中 `.pdf`、`.docx`、`.pptx`、`.xlsx`，其它类型可按需手动勾选），点 **开始扫描**。
3. 扫描完成后可在侧栏按类型/状态/标签筛选，或在左上搜索框搜索文件名、标题和正文。
4. 大文件限制可在 **设置 → 索引** 中修改，保存后会自动重扫受影响文档。

### 2. 预览、放映与查找

- 点击右侧预览区或详情中的图片打开大图预览弹窗。
- 工具栏中 **⌕ 查找** 或 `Ctrl/⌘ + F` 打开查找栏；`Enter` / `↓` 下一个，`Shift+Enter` / `↑` 上一个，`Aa` 切换大小写，`Esc` 关闭查找栏。
- PDF 预览可拖动平移、滚轮缩放（Ctrl/⌘ + 滚轮）、方向键翻页、`+`/`-` 缩放、`0` 适应窗口。
- PowerPoint 预览点击 **▶ 放映** 或按 `F5` 放映；`←/→/空格/Enter` 翻页或播放下一步，`S` 显示演讲者备注，`B` 黑屏，`Esc` 退出。
- Word / PPT 页面上的文字可直接拖选并复制；选中图片后可复制图片。

### 3. 标签

- 选中文档后，在右侧详情面板的“标签”输入框输入名称回车；`/` 表示层级（如 `finance/contract`）。
- 点击侧栏标签可按标签过滤，多标签为 AND 关系。

### 4. PDF / Word / PPT 编辑

- **PDF**：打开预览后左侧出现 PDF 工具面板：修改页面、添加内容（文字/图片/页眉页脚/水印/背景/Bates/隐形水印/加密）、整理页面；点击顶部 **保存为新文件…** 保存。
- **Word**：打开 `.docx` 预览，点击顶部 **✎ 编辑**，用功能区工具栏修改文字、段落、表格、图片和形状；**保存为新文件…** 另存。
- **PPT**：打开 `.pptx` 预览，点击 **✎ 编辑** 修改当前幻灯片内容；点击 **▦ 幻灯片** 用缩略图复制/删除/移动/隐藏/排序；**保存为新文件…** 或 **导出 PDF**。
- 所有编辑均支持撤销/重做，原文件始终不变。

### 5. OCR

- 桌面版已内置 PaddleOCR 模型；扫描版 PDF 和图片会自动 OCR。
- 如果 PaddleOCR 不可用或结果为空，可安装 Tesseract（含 `chi_sim` 语言包）并确保 `tesseract` 在 PATH 中，或用 `XMS_TESSERACT` 指定可执行文件。

### 6. 问答与模型

1. **设置 → 模型**：选择本地模型并下载（完全离线；或把 `.gguf` 放入应用数据目录的 `models/`），也可以填入在线接口地址、模型名和 API Key。只有选择在线模型进行问答时，问题文本和检索到的片段才会发送给该 API。
2. 在顶部搜索框输入问题，点击 **✦ 问答** 或回车；回答会列出引用 `[1]`，点击可跳到对应文档页。
3. **设置 → 模型 → 语义检索**：可下载 `bge-m3` 嵌入模型并启用向量补全，提高按意思检索的能力。

### 7. 水印、发放与追溯

- PDF 预览 → 左侧 **添加内容 → 水印** 可加可见水印；**隐形水印** 可针对一个或多个收件人生成带数字指纹的副本，并写入发放记录。
- 侧栏底部 **追查泄漏**：拖入/选择泄露的截图或 PDF，工具读出隐形水印并显示对应收件人和发放信息。
- **设置 → 水印密钥**：导出/导入密钥；换电脑或重装前先导出备份。

### 8. 命令行（CLI）

`xms-cli` 可直接用于脚本化和验证核心功能（默认数据库 `./xms.db`，可用 `--db` 或 `XMS_DB` 指定）：

```sh
cargo run -p xms-cli -- source add ~/Documents --ext pdf,docx,txt
cargo run -p xms-cli -- scan
cargo run -p xms-cli -- search 合同
cargo run -p xms-cli -- tag add 1 finance/contract
cargo run -p xms-cli -- search 合同 --tag finance/contract
cargo run -p xms-cli -- preview 1 out.png
cargo run -p xms-cli -- deliver 报价.pdf --to 张三 --to 李四   # 生成带隐形水印的发放副本
cargo run -p xms-cli -- trace 截图.png                          # 从泄露截图追溯收件人
```

---

## 下载安装

预编译安装包发布在项目的 [GitHub Releases](https://github.com/lumpchen/xms-app/releases) 页面：

| 平台 | 下载 |
|---|---|
| macOS 13.4+（Apple Silicon / arm64，内置 PaddleOCR） | [xms-app_0.1.0_aarch64.dmg](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_aarch64.dmg) |
| macOS 13.4+（Intel / x86_64，使用 Tesseract 后备 OCR） | [xms-app_0.1.0_x64.dmg](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64.dmg) |
| Windows x64（NSIS 安装包，内置 PaddleOCR） | [xms-app_0.1.0_x64-setup.exe](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64-setup.exe) |
| Windows x64（MSI 安装包，内置 PaddleOCR） | [xms-app_0.1.0_x64_en-US.msi](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64_en-US.msi) |
| 全部发布版本 / Release 说明 | [GitHub Releases](https://github.com/lumpchen/xms-app/releases) |

### 安装说明：未签名程序与系统安全提示

xms-app 是一个**完全可以运行的离线开源程序**。下面的提示仅因为我们没有购买 Apple Developer ID 公证和 Windows 代码签名证书，并不是程序损坏或不可用。

**macOS**

![macOS 安装步骤](install-macos.png)

1. 打开 `.dmg`，把 **xms-app** 拖入 **Applications（应用程序）**，然后在应用程序中打开。
2. 如果 macOS 提示“无法验证开发者”或“Apple 无法检查是否包含恶意软件”，打开 **系统设置 → 隐私与安全性**，滚动到“安全性”区域，点击 xms-app 旁边的 **仍要打开**，输入密码确认后再点 **打开**。较旧的 macOS 版本也可以右键应用选择 **打开**。
3. 如果旧下载版本提示 “xms-app is damaged and can’t be opened（已损坏，无法打开）”，请删除旧文件并从 Release 页面重新下载最新 DMG（当前版本已做 ad-hoc 签名）。如果仍然提示，可以清除隔离属性后再打开：
   ```sh
   xattr -dr com.apple.quarantine /Applications/xms-app.app
   ```
4. macOS 版本要求 macOS 13.4 或更高版本。

**Windows**

![Windows 安装步骤](install-windows.png)

1. 运行 `xms-app_0.1.0_x64-setup.exe`（NSIS）或 `xms-app_0.1.0_x64_en-US.msi`。
2. 如果 Windows SmartScreen 提示 **“Windows 已保护你的电脑”**，点击 **更多信息 → 仍要运行**。如果用户账户控制（UAC）提示发布者未知，选择 **是** 继续安装。
3. 如果下载的安装包被阻止，右键文件 → **属性** → 勾选 **解除锁定** → **确定**，或在 PowerShell 中执行：
   ```powershell
   Unblock-File .\xms-app_0.1.0_x64-setup.exe
   ```
4. Windows 版本面向 Windows 10/11 x64。

安装完成后，建索引、搜索、预览、OCR、编辑、水印以及本地模型问答**都不需要联网**——xms-app 可以完全离线运行，文档数据始终留在本机。

- Linux 安装包暂未发布，可按下面步骤从源码编译。
- 数据位置：
  - Windows：`%APPDATA%\com.xms.app\library.db`
  - macOS：`~/Library/Application Support/com.xms.app/library.db`
  - 应用数据目录下的 `models/` 放本地 GGUF 模型；CLI 默认使用当前目录的 `xms.db`。

首次运行后，在 **设置 → 文件夹** 添加文件夹即可开始使用，全部处理都在本机完成。

---

## 自己编译

### 环境要求

- **Rust 1.95+**（rustup 安装 stable 即可）
- **Node.js 22+** 与 npm
- **CMake** 和 C/C++ 编译工具链（编译 llama.cpp 需要）
- **Git**，以及首次构建时的网络连接（拉取固定提交的第三方 Rust 依赖和 PaddleOCR 的 ONNX Runtime 二进制）

按平台补充：

**Windows**

- 安装 Visual Studio Build Tools（勾选 C++ 桌面开发）。
- 如果 bindgen 找不到 libclang：设置环境变量 `LIBCLANG_PATH` 指向包含 `libclang.dll` 的目录，或把路径写入 `.cargo/config.toml`。
- CMake 找不到 Visual Studio 生成器时，设置 `CMAKE_GENERATOR` 指定版本。

**macOS**

```sh
xcode-select --install          # clang、libclang、macOS SDK
brew install cmake node
curl https://sh.rustup.rs -sSf | sh
```

- Apple Silicon 上编译 `llm` feature 时 llama.cpp 会启用 Metal，需要 `xcrun metal` 编译器：仅安装 Command Line Tools 时可能缺少它，请安装完整 Xcode（或新版 Xcode 的 Metal Toolchain）并设置 `xcode-select -s /Applications/Xcode.app`。
- 详细说明见 [BUILD-MACOS.md](BUILD-MACOS.md)。

### 桌面应用

```sh
cd app
npm install

npx tauri dev        # 开发运行
npx tauri build      # 打包：产物在 target/release/bundle/
```

- Windows 打包产物：`target/release/bundle/msi/` 和 `nsis/`。
- macOS 打包产物：`target/release/bundle/dmg/` 和 `.app`。
- 仓库中的 `craft/` 目录包含 Cargo.toml 通过 path 引用的本地补丁依赖（DeckCraft 等），**不要删除**。
- 当前未配置代码签名和公证。

### 命令行工具

```sh
# 最小构建（默认启用 pdf-edit）
cargo build -p xms-cli

# 或启用全部纯 Rust 预览能力
cargo build -p xms-cli --features "pdf-preview pdf-edit pptx-preview word-preview excel-preview image-preview"
```

共享核心库在独立仓库 [lumpchen/xms-core](https://github.com/lumpchen/xms-core) 中维护，构建时作为固定提交的 git 依赖自动拉取。`xms-core` 的 feature：

| feature | 作用 |
|---|---|
| `pdf-preview` | PDF 页面渲染（hayro） |
| `pdf-edit` | PDF 编辑（含 pdf-preview） |
| `word-preview` | Word 渲染与编辑 |
| `pptx-preview` | PowerPoint 渲染、编辑与放映 |
| `excel-preview` | Excel 网格与 PDF 导出 |
| `image-preview` | 图片解码缩放 |
| `paddle-ocr` | PaddleOCR（ONNX Runtime） |
| `llm` | llama.cpp 本地问答与嵌入 |

### 测试

```sh
cargo test
cd app && npx tsc --noEmit
```

---

## 环境变量

| 变量 | 作用 |
|---|---|
| `XMS_DB` | CLI 数据库路径 |
| `XMS_PADDLE_DIR` | PaddleOCR 模型目录（默认找程序旁 `paddle/`、`models/paddle/` 等） |
| `XMS_TESSERACT` | Tesseract 可执行文件路径 |
| `XMS_OCR_LANGS` | Tesseract 语言（默认 `chi_sim+eng`） |
| `XMS_OCR_MAX_PAGES` | 扫描版 PDF 的 OCR 最大页数（默认 30） |
| `XMS_OCR_DEBUG` | 输出 OCR 调试信息 |
| `XMS_LLM_MODEL` | 指定本地聊天模型 `.gguf` |
| `XMS_LLM_THREADS` | 本地模型推理线程数 |
| `XMS_LLM_DEBUG` | 输出本地模型调试信息 |
| `XMS_LARGE_PAGES` | 未保存索引设置时，大文件索引页数默认值（默认 30） |
| `XMS_CJK_FONT` | 指定 CJK 字体文件 |
| `CMAKE_GENERATOR` | Windows 下编译 llama.cpp 时指定 CMake 生成器 |

---

## 已知限制

- 旧版 `.doc` / `.xls` / `.ppt` 只记录元数据，不提取正文；OpenDocument 格式可索引但暂不支持页面预览和编辑。
- Excel 预览为只读表格视图（支持查找、导出 PDF），暂不支持直接修改单元格。
- 隐形水印不抗拍屏幕照片；大幅裁剪或拿多份副本互相比对也不保证可读。
- 全文搜索基于 trigram 子串匹配，没有词形还原和同义词理解。
- 水印密钥、在线模型 API 密钥以明文保存在本地数据库中；导出的水印密钥文件未加密。
- Word/PPT 编辑器目前没有自动化界面测试，复杂文档的排版渲染可能与 Office 有差异。

---

## 技术文档与依赖

- 架构、模块、数据库和 Tauri 命令说明：[docs/technical-overview.md](technical-overview.md)
- 文档渲染/编辑基于 storytold 的开源 Rust 项目：`craft-libs`、`pdfcraft`、`wordcraft`、`deckcraft`、`gridcraft`（固定提交引入，见根 `Cargo.toml`）；`craft/` 中保存了本地补丁副本。
- 许可证：[MIT](Cargo.toml)
