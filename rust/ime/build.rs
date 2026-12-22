fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_language(0x0411)
            .set("ProductName", "YY IME (Rust)")
            .set("FileDescription", "YY IME (Rust) 日本語入力")
            .set("OriginalFilename", "yy_ime_rust.dll")
            .set("LegalCopyright", "GPL-3.0-or-later")
            .compile()
            .expect("failed to embed the version resource");
    }
}
