fn main() {
    tauri_build::build();

    // `tauri_build::build()` embeds the Windows Common Controls v6 manifest only into the
    // main app binary via `embed_resource::compile()`, leaving integration test executables
    // without it. Integration tests that reference `tauri::test` link `comctl32` v6 symbols
    // and fail at startup on Windows with `STATUS_ENTRYPOINT_NOT_FOUND` (0xc0000139) unless
    // test binaries also declare the Common Controls v6 manifest dependency.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-tests=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
}
