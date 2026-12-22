# Bundled Tesseract (optional)

Everything in this folder is shipped with the installer (see `bundle.resources` in `tauri.conf.json`)
and found by `xms-core` at runtime (`crates/xms-core/src/extract/ocr.rs`).

Put these here to ship OCR with the app:

- `tesseract.exe` (or `tesseract` on macOS/Linux) and the DLLs it needs
- `tessdata/eng.traineddata`, `tessdata/chi_sim.traineddata` (use the `tessdata_fast` files)
- the Apache-2.0 license text and the notices of the bundled libraries

Without them the app still builds and runs; scanned PDFs are then marked "needs OCR".
The binaries are not committed (see `.gitignore`).
