# Building xms on macOS

xms builds and runs on macOS (Apple Silicon and Intel). The desktop app compiles the `llm` feature
(llama.cpp with Metal on Apple Silicon) and `paddle-ocr` (ONNX Runtime) by default.

## Prerequisites

```sh
xcode-select --install                 # clang, libclang, the macOS SDK
brew install cmake node                # CMake builds llama.cpp; Node runs the frontend build
curl https://sh.rustup.rs -sSf | sh    # Rust 1.95 or newer (rustup update stable)
```

The `llm` feature enables Metal on Apple Silicon, so llama.cpp needs the Metal compiler
(`xcrun metal`). Command Line Tools alone may not provide it — install full Xcode and select it:

```sh
sudo xcode-select -s /Applications/Xcode.app
# On newer Xcode versions you may also need:
xcodebuild -downloadComponent MetalToolchain
```

The first build needs network access: it fetches the pinned git dependencies (`craft-libs`,
`pdfcraft`, `wordcraft`, `deckcraft`, `gridcraft`), crates.io packages, and the prebuilt ONNX Runtime
for PaddleOCR from `cdn.pyke.io`. Running the app is offline.

## Build

```sh
cd app
npm install
npx tauri build          # .app and .dmg under target/release/bundle/
# or: npx tauri dev
```

`craft/deckcraft-xms` and `craft/craft-libs-xms` are local patched copies referenced by
Cargo.toml/build files; keep `craft/` where it is.

## Things to know

- OCR uses the PaddleOCR models in `models/paddle/` (bundled by `tauri.conf.json`). If the bundled
  app cannot find them (Tauri places resources under `Contents/Resources/paddle/`), point
  `XMS_PADDLE_DIR` at the models folder. Tesseract is only a fallback and is not bundled
  (`brew install tesseract tesseract-lang`).
- `.cargo/config.toml` contains macOS build settings; Windows-only libclang and Visual Studio
  generator settings were removed.
- `crates/xms-core/src/extract/ocr.rs` has a Windows-only block (`#[cfg(windows)]`).
- The app icon set includes `icon.icns`. Code signing and notarisation are not configured, so
  Gatekeeper may warn when opening a locally built `.app`/`.dmg` downloaded from elsewhere.
- More about the architecture: [docs/technical-overview.md](docs/technical-overview.md).
