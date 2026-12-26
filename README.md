<p align="center">
  <img src="app/src-tauri/icons/icon.png" alt="xms-app icon" width="112" />
</p>

# xms-app

**Offline desktop document assistant · local document RAG and document toolkit**

I work on document RAG. My work computer holds more than 20 GB of documents — PDFs, PPTX, DOCX, XLSX, Markdown and more — and many file names have nothing to do with their contents. Finding “that PPTX about RAG technology trends I made last month” is painful. File-name tools like Everything can't help, while online RAG services are easy to use but I neither want to nor can upload all my documents to the cloud, and I don't want to pay for SaaS subscriptions.

So I built **xms-app** with Claude: it never moves or uploads your files. It indexes documents in the folders where they already live, and **runs fully offline by default** — your data stays on your computer. Indexing, search, preview, OCR (built-in PaddleOCR), editing, watermarking and Q&A with local GGUF models all run on-device without a network connection. An online LLM API is strictly optional: only when you explicitly choose an online model for Q&A are your question and retrieved document passages sent to that API.

**Download:** [macOS Apple Silicon](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_aarch64.dmg) · [macOS Intel](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64.dmg) · [Windows x64 (.exe)](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64-setup.exe) · [Windows x64 (.msi)](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64_en-US.msi) · [All releases](https://github.com/lumpchen/xms-app/releases)

[简体中文](docs/README.zh-CN.md) | English

![xms-app screenshot](docs/xms_en.png)

---

## What xms-app does for you

1. **Index in place, stay up to date**
   - Point xms-app at folders on your computer — no moving or uploading files
   - Choose which document formats to index for each folder
   - Incremental indexing with automatic file-change detection; removing a folder also removes its index entries (files on disk stay untouched)
2. **Broad document format support**
   - Office (DOCX / PPTX / XLSX), PDF, Markdown, plain text, images and more
   - Scanned PDFs are automatically OCR'd and indexed
3. **Keyword search, semantic search, tags and OCR**
   - Filter by document tags and run fast keyword/full-text search across file names, titles and body text (Chinese substrings supported)
   - Optional embedding model for semantic search, so you can find content by meaning rather than exact words
   - Offline OCR with bundled PaddleOCR (Tesseract fallback) for scanned PDFs and images
4. **Preview and powerful PDF tools**
   - In-process preview for PDF, Word, PowerPoint, Excel, Markdown/text and images, with text find and highlighting
   - Extensive PDF operations: page rotation, insertion, deletion, extraction and reordering; text and image editing; headers/footers; encryption
   - Visible and invisible watermarks, delivery records and leak tracing from screenshots or PDFs
5. **Office editing and PowerPoint presentations**
   - Simple text, formatting, table, image and shape editing for DOCX and PPTX
   - PPTX slide operations (copy, delete, reorder, hide) and presentation mode with transitions and build animations
6. **Local AI Q&A and AI editing (depends on your computer's performance)**
   - When your machine is capable, download lightweight GGUF models for document Q&A, semantic retrieval and conversational AI editing
   - Optional OpenAI-compatible online APIs are also supported

---

## Feature details

### Collect, index and search

- Add multiple local folders as sources and choose which file types to collect; incremental scans (by size + modified time), automatic cleanup of deleted files, background folder watching with automatic rescan.
- Extract file name, title, author, dates, page count and body text; text encodings UTF-8 / UTF-16 / GBK are detected automatically.
- Local full-text search powered by SQLite FTS5 trigram: searches file names, titles and body text together, with substring matching that works for Chinese without segmentation; results include highlighted snippets and hit page numbers.
- Filter by type, status and tags; sort by relevance, name, size, type, modified time or added time; list, compact and gallery views; recently added, recently opened, duplicate files views and search history.
- Hierarchical tags: case-insensitive names, `/` creates hierarchy (e.g. `finance/contract`), multiple tags are combined with AND.

### Preview, slideshow and find

- In-process rendering without external programs: preview PDF, Word, PowerPoint, Excel, Markdown/text and images; thumbnails are generated during scanning.
- Full-size preview popup supports zoom, fit to window, Ctrl/⌘ + wheel zoom, drag to pan, page navigation and page jump.
- Word / PowerPoint pages allow selecting and copying text, and selecting pictures to copy as images.
- PowerPoint slideshow mode (F5): transitions, build animations, speaker notes, hidden-slide skipping, keyboard/mouse navigation.
- **Find**: every preview popup supports `⌕ Find` or `Ctrl/⌘ + F`, with match position/total count, previous/next, match case and Esc to close the find bar. PDF / Word / PPT highlight matches on the page; text/Markdown highlights the rendered content; Excel jumps across sheets and selects matching cells.
- Extracted text can be expanded in the details pane; password-protected PDFs can be unlocked in memory (the password is used only for this run and never written to disk).

### Editing and export

- **PDF editing**: rotate, insert blank pages or pages from another PDF, delete, extract and reorder; add text, images, headers/footers, watermarks, backgrounds and Bates numbers; click existing text/images to move, retype or replace them; set open and permission passwords; undo/redo.
- **Word (.docx) editing**: edit text and cursor directly on the page; fonts, sizes, bold/italic, underline, color, alignment, highlight; table row/column insert/delete and shading; move, resize, rotate, crop, replace pictures and shapes, text wrapping, z-order, duplicate and delete.
- **PowerPoint (.pptx) editing**: edit text and formatting inside slides; edit table cells, insert/delete rows/columns, fill; move, resize, rotate, fill, border, crop, replace and reorder pictures/shapes; duplicate, delete, move and hide slides; undo/redo.
- **Export**: Word, PowerPoint and Excel documents can be exported to PDF; Excel can also be exported to PDF. Every edit works on an in-memory working copy — **the original file is never modified** and edits are always saved as a new file.
- **Conversational editing**: describe an edit in one sentence (e.g. add a watermark, rotate pages); the model turns it into checked operations that run in the editor only after your confirmation. The model never touches the file itself.

### OCR (offline)

- Built-in **PaddleOCR PP-OCRv4** via ONNX Runtime; models live in `models/paddle/` and ship with the desktop installer. No Python required.
- OCR for images and scanned PDFs: pages are rendered and then recognised (first 30 pages by default, adjustable with `XMS_OCR_MAX_PAGES`).
- If OCR is unavailable or returns nothing, it can fall back to a local **Tesseract** install (`XMS_TESSERACT` or available on PATH).

### Local Q&A and semantic search

- Built-in **llama.cpp** runs GGUF models directly on your machine with no network connection.
- In **Settings → Models** you can download Qwen2.5 1.5B / 3B / 7B Instruct (Q4_K_M) with one click, or place a `.gguf` file in the models folder yourself; downloads use Hugging Face by default and support the hf-mirror.com mirror.
- You can also configure any OpenAI-compatible online model service (OpenAI, DeepSeek, Moonshot, Qwen/DashScope, Ollama, etc.). This is optional: when Q&A uses an online model, the question and retrieved document passages are sent to the configured API so the provider can generate the answer — use a local model for confidential documents to keep all data offline.
- Q&A flow: first retrieve relevant passages from the document full-text index (optionally adding vector search), then let the model answer; `[1]` citations in answers jump to the original page; Q&A history is saved.
- An optional `bge-m3` embedding model creates vectors for document chunks so retrieval can match by meaning rather than only by words.

### Watermarks and leak tracing

- **Visible watermarks**: text or image watermarks on PDF pages.
- **Invisible watermark / fingerprint**: generate one visually identical PDF copy per recipient with a delivery ID stored in the page pixels using a key-derived faint texture; remains readable after scaling, JPEG compression, local cropping and slight brightness changes.
- **Delivery records and leak tracing**: record who received each copy, file, time, algorithm version and strength; read the ID from a leaked screenshot or PDF and identify the recipient. The sidebar **Trace leak** entry accepts images/PDFs directly.
- **Key management**: **Settings → Watermark key** shows the key ID and exports/imports the 32-byte key. Note: the key file and the copy in the database are stored in plain text — keep them safe. After changing the key, old watermarks can no longer be recognised.

### Configurable settings

- **Settings → Folders**: add/remove source folders; choose extensions per folder; rescan; view per-folder statistics by format/status and failure reasons.
- **Settings → Indexing**: large file threshold (default 64 MB), pages indexed for large files (default 30), Word/Excel body size (default 8 MB); saving automatically rescans affected documents. Files above the threshold only have their first pages indexed (the start of the body for Word/Excel); even larger files keep only name and metadata.
- **Settings → Fonts**: add extra font folders so previews render fonts missing on the system.
- **Settings → Models**: download/choose local models (fully offline), or optionally configure and test online APIs (Q&A with an online model uploads questions and retrieved passages to that service), plus embedding model settings.
- **Settings → Watermark key**: the 32-byte key used to embed and read the invisible fingerprint in watermarked PDF copies. It shows the key ID (used to tell two keys apart) and lets you export/import the key for backup or moving to another computer. The same key is required to **trace leaks**: use **Trace leak** in the sidebar (or `xms-app trace <image|pdf>`) on a leaked screenshot or PDF to read the hidden delivery ID and look up the recipient in the delivery records. Key files and database entries are stored in plain text, and swapping to a different key means watermarks made with the old key can no longer be recognised until that key is imported again.
- **Settings → Language**: switch the interface between 中文 and English.

---

## Supported formats

| Format | Extensions | What you can do | Notes |
|---|---|---|---|
| **PDF** | `.pdf` | Text layer + OCR · preview + find · edit + encrypt | Save as new PDF |
| **Word** | `.docx` | Metadata + text · preview + find · direct editing | Export PDF; `.doc` metadata only |
| **PowerPoint** | `.pptx` | Metadata + text · preview + slideshow + find · direct editing | Export PDF; `.ppt` metadata only |
| **Excel** | `.xlsx`, `.xlsm` | Metadata + text · grid preview · cross-sheet find | Read-only; export PDF; `.xls` metadata only |
| **OpenDocument** | `.odt`, `.ods`, `.odp` | Metadata + text · search | No page preview or editing yet |
| **Text / Markdown** | `.txt`, `.md`, `.csv`, `.log`, `.json` | Full-text index · text / Markdown preview + find | Encoding auto-detected |
| **Images** | `.png`, `.jpg`, `.jpeg`, `.bmp`, `.webp`, `.tif`, `.tiff` | OCR text (when available) · image preview | — |
| **Legacy Office** | `.doc`, `.xls`, `.ppt` | Metadata only | Body extraction unsupported |

> Password-protected PDFs are unlocked in memory after entering the password; scanned PDFs and images are searchable only when OCR is available.

---

## How to use

### 1. Add a folder and scan

1. Click **Settings → Folders → Add folder…** at the bottom left and choose a local folder.
2. In the dialog choose the file types to scan (`.pdf`, `.docx`, `.pptx`, `.xlsx` are selected by default; other types can be ticked manually) and click **Start scanning**.
3. After scanning, filter by type/status/tags in the sidebar, or search file names, titles and body text in the search box at the top.
4. Large-file limits can be changed in **Settings → Indexing**; saving automatically rescans affected documents.

### 2. Preview, slideshow and find

- Click the preview area or an image in the details pane to open the large preview popup.
- Click **⌕ Find** in the toolbar or press `Ctrl/⌘ + F`; `Enter` / `↓` next, `Shift+Enter` / `↑` previous, `Aa` toggles match case, `Esc` closes the find bar.
- PDF preview: drag to pan, Ctrl/⌘ + wheel to zoom, arrow keys to turn pages, `+`/`-` zoom, `0` fit to window.
- PowerPoint preview: click **▶ Present** or press `F5`; `←/→/Space/Enter` advance or play the next build step, `S` toggles speaker notes, `B` blanks the screen, `Esc` exits.
- On Word / PPT pages you can drag-select and copy text; selecting a picture lets you copy it as an image.

### 3. Tags

- With a document selected, type a name in the **Tags** box in the right details pane and press Enter; `/` creates hierarchy (e.g. `finance/contract`).
- Click tags in the sidebar to filter; multiple tags are combined with AND.

### 4. Editing PDF / Word / PPT

- **PDF**: open the preview to show the PDF tools panel on the left: modify pages, add content (text/image/header-footer/watermark/background/Bates/invisible watermark/encrypt), arrange pages; click **Save as new file…** at the top to save.
- **Word**: open a `.docx` preview, click **✎ Edit** at the top and use the ribbon toolbar for text, paragraphs, tables, pictures and shapes; **Save as new file…** saves a copy.
- **PPT**: open a `.pptx` preview, click **✎ Edit** to edit the current slide; click **▦ Slides** to duplicate/delete/move/hide/reorder slides with thumbnails; use **Save as new file…** or **Export PDF**.
- All editing supports undo/redo; the original file always stays unchanged.

### 5. OCR

- The desktop app bundles PaddleOCR models; scanned PDFs and images are OCR'd automatically.
- If PaddleOCR is unavailable or returns nothing, install Tesseract (with the `chi_sim` language pack) and make sure `tesseract` is on PATH, or point `XMS_TESSERACT` to the executable.

### 6. Q&A and models

1. **Settings → Models**: choose and download a local model (fully offline; or place a `.gguf` file into the `models/` folder in the app data directory), or fill in the online API address, model name and API key. Only when an online model is selected does Q&A send the question and retrieved passages to that API.
2. Type a question in the top search box and click **✦ Ask** or press Enter; answers cite `[1]` references that jump to the corresponding document page.
3. **Settings → Models → Semantic search**: download the `bge-m3` embedding model and enable vector backfill to improve meaning-based retrieval.

### 7. Watermarks, delivery and tracing

- PDF preview → left **Add content → Watermark** adds visible watermarks; **Invisible watermark** generates fingerprinted copies for one or more recipients and records each delivery.
- Sidebar **Trace leak**: drag or choose a leaked screenshot or PDF; the tool reads the invisible watermark and shows the recipient and delivery details.
- **Settings → Watermark key**: export/import the key; export a backup before changing computers or reinstalling.

### 8. Command line (CLI)

`xms-cli` can be used for scripting and verifying the core functionality (default database `./xms.db`, override with `--db` or `XMS_DB`):

```sh
cargo run -p xms-cli -- source add ~/Documents --ext pdf,docx,txt
cargo run -p xms-cli -- scan
cargo run -p xms-cli -- search contract
cargo run -p xms-cli -- tag add 1 finance/contract
cargo run -p xms-cli -- search contract --tag finance/contract
cargo run -p xms-cli -- preview 1 out.png
cargo run -p xms-cli -- deliver quote.pdf --to "Alice" --to "Bob"   # watermarked delivery copies
cargo run -p xms-cli -- trace screenshot.png                         # trace a leaked screenshot
```

---

## Download and install

Prebuilt installers are published on the project's Releases page:

| Platform | Download |
|---|---|
| macOS 13.4+ (Apple Silicon / arm64, includes PaddleOCR) | [xms-app_0.1.0_aarch64.dmg](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_aarch64.dmg) |
| macOS 13.4+ (Intel / x86_64, Tesseract OCR fallback) | [xms-app_0.1.0_x64.dmg](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64.dmg) |
| Windows x64 (NSIS installer, includes PaddleOCR) | [xms-app_0.1.0_x64-setup.exe](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64-setup.exe) |
| Windows x64 (MSI installer, includes PaddleOCR) | [xms-app_0.1.0_x64_en-US.msi](https://github.com/lumpchen/xms-app/releases/download/v0.1.0/xms-app_0.1.0_x64_en-US.msi) |
| All releases / release notes | [GitHub Releases](https://github.com/lumpchen/xms-app/releases) |

### Installation notes: unsigned builds and security prompts

xms-app is a **fully runnable, open-source offline program** — the warnings below are only because we do not pay for Apple Developer ID notarisation or a Windows code-signing certificate, not because the app is broken or unsafe.

**macOS**

![macOS installation steps](docs/install-macos.png)

1. Open the `.dmg`, drag **xms-app** into **Applications**, and open it from Applications.
2. If macOS says xms-app is from an unidentified developer (or “Apple could not verify…”), open **System Settings → Privacy & Security**, scroll to the Security section, click **Open Anyway** for xms-app, authenticate, then click **Open**. On older macOS versions you can also right-click the app and choose **Open**.
3. If an older download reports “xms-app is damaged and can’t be opened”, delete it and download the latest DMG from the Release page (the current builds are ad-hoc signed). If the warning persists, clear the quarantine attribute and open again:
   ```sh
   xattr -dr com.apple.quarantine /Applications/xms-app.app
   ```
4. The macOS builds run on macOS 13.4 or newer.

**Windows**

![Windows installation steps](docs/install-windows.png)

1. Run `xms-app_0.1.0_x64-setup.exe` (NSIS) or `xms-app_0.1.0_x64_en-US.msi`.
2. If Windows SmartScreen says **“Windows protected your PC”**, click **More info → Run anyway**. If User Account Control asks about an unknown publisher, choose **Yes** to continue installing.
3. If the downloaded installer is blocked, right-click the file → **Properties** → check **Unblock** → **OK**, or run in PowerShell:
   ```powershell
   Unblock-File .\xms-app_0.1.0_x64-setup.exe
   ```
4. The Windows build targets x64 Windows 10/11.

After installation, **no network connection is required** for indexing, search, preview, OCR, editing, watermarks or local-model Q&A — xms-app runs offline and keeps your documents on your computer.

- Linux installers are not published yet; build from source using the steps below.
- Data locations:
  - Windows: `%APPDATA%\com.xms.app\library.db`
  - macOS: `~/Library/Application Support/com.xms.app/library.db`
  - Local GGUF models live in `models/` under the app data directory; the CLI uses `xms.db` in the current directory by default.

After first launch, open **Settings → Folders**, add a folder and you're ready to go. All processing happens locally.

---

## Build from source

### Requirements

- **Rust 1.95+** (stable via rustup is fine)
- **Node.js 22+** and npm
- **CMake** and a C/C++ toolchain (needed to build llama.cpp)
- **Git**, plus network access for the first build (pinned third-party Rust git dependencies and ONNX Runtime binaries for PaddleOCR)

Platform notes:

**Windows**

- Install Visual Studio Build Tools with the C++ desktop workload.
- If bindgen cannot find libclang, set `LIBCLANG_PATH` to the directory containing `libclang.dll`, or put the path in `.cargo/config.toml`.
- If CMake cannot find a Visual Studio generator, set `CMAKE_GENERATOR`.

**macOS**

```sh
xcode-select --install          # clang, libclang, macOS SDK
brew install cmake node
curl https://sh.rustup.rs -sSf | sh
```

- On Apple Silicon the `llm` feature makes llama.cpp enable Metal, which needs the `xcrun metal` compiler. Command Line Tools alone may lack it; install full Xcode (or the Metal Toolchain for newer Xcode) and run `xcode-select -s /Applications/Xcode.app`.
- See [BUILD-MACOS.md](docs/BUILD-MACOS.md) for more details.

### Desktop app

```sh
cd app
npm install

npx tauri dev        # development run
npx tauri build      # package: output under target/release/bundle/
```

- Windows packages: `target/release/bundle/msi/` and `nsis/`.
- macOS packages: `target/release/bundle/dmg/` and `.app`.
- The `craft/` folder contains locally patched dependencies referenced by path from Cargo.toml (DeckCraft etc.) — **do not delete it**.
- Code signing and notarisation are not configured yet.

### Command-line tool

```sh
# minimal build (enables pdf-edit by default)
cargo build -p xms-cli

# or include all pure-Rust preview features
cargo build -p xms-cli --features "pdf-preview pdf-edit pptx-preview word-preview excel-preview image-preview"
```

The shared core lives in its own repository ([lumpchen/xms-core](https://github.com/lumpchen/xms-core)) and is fetched automatically as a pinned git dependency. xms-core features:

| feature | purpose |
|---|---|
| `pdf-preview` | PDF page rendering (hayro) |
| `pdf-edit` | PDF editing (includes pdf-preview) |
| `word-preview` | Word rendering and editing |
| `pptx-preview` | PowerPoint rendering, editing and slideshow |
| `excel-preview` | Excel grid and PDF export |
| `image-preview` | Image decoding and resizing |
| `paddle-ocr` | PaddleOCR via ONNX Runtime |
| `llm` | Local llama.cpp Q&A and embeddings |

### Tests

```sh
cargo test
cd app && npx tsc --noEmit
```

---

## Environment variables

| Variable | Purpose |
|---|---|
| `XMS_DB` | CLI database path |
| `XMS_PADDLE_DIR` | PaddleOCR model directory (defaults to `paddle/`, `models/paddle/` near the executable, etc.) |
| `XMS_TESSERACT` | Path to the Tesseract executable |
| `XMS_OCR_LANGS` | Tesseract languages (default `chi_sim+eng`) |
| `XMS_OCR_MAX_PAGES` | Maximum pages OCR'd in a scanned PDF (default 30) |
| `XMS_OCR_DEBUG` | Print OCR debug information |
| `XMS_LLM_MODEL` | Path to a local chat model `.gguf` |
| `XMS_LLM_THREADS` | Thread count for local model inference |
| `XMS_LLM_DEBUG` | Print local model debug information |
| `XMS_LARGE_PAGES` | Default page count for large files when no indexing setting is saved (default 30) |
| `XMS_CJK_FONT` | Path to a CJK font file |
| `CMAKE_GENERATOR` | CMake generator for building llama.cpp on Windows |

---

## Known limitations

- Legacy `.doc` / `.xls` / `.ppt` only store metadata and do not extract body text; OpenDocument files are indexed but have no page preview or editing yet.
- Excel preview is a read-only grid view (with find and PDF export); editing cells directly is not supported yet.
- Invisible watermarks do not survive camera photos of screens; heavy cropping or comparing multiple copies may also break detection.
- Full-text search is trigram substring matching without stemming or synonym understanding.
- Watermark keys and online model API keys are stored in plain text in the local database; exported watermark key files are not encrypted.
- Word/PPT editors currently have no automated UI tests, and layout rendering of complex documents may differ slightly from Microsoft Office.

---

## Technical docs and dependencies

- Architecture, modules, database and Tauri command reference: [docs/technical-overview.md](docs/technical-overview.md)
- Document rendering/editing is built on storytold's open-source Rust projects: `craft-libs`, `pdfcraft`, `wordcraft`, `deckcraft`, `gridcraft` (pinned commits in the root `Cargo.toml`); locally patched copies live under `craft/`.
- License: [MIT](Cargo.toml)
