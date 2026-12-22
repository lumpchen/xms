fn main() {
    // On macOS the ONNX Runtime (PaddleOCR) and llama.cpp objects are built for macOS 13.4+ and
    // reference the compiler runtime helper `___isPlatformVersionAtLeast`. Rust links with
    // `-nodefaultlibs`, so point the linker at clang's compiler-rt and match the deployment target.
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("clang").arg("--print-resource-dir").output() {
            let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let lib = std::path::Path::new(&dir).join("lib").join("darwin");
            if !dir.is_empty() && lib.is_dir() {
                println!("cargo:rustc-link-search=native={}", lib.display());
                println!("cargo:rustc-link-lib=static=clang_rt.osx");
                println!("cargo:rustc-link-arg=-mmacosx-version-min=13.4");
            }
        }
    }
    tauri_build::build()
}
