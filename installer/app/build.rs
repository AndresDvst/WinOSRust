fn main() {
    println!("cargo:rerun-if-changed=assets");
    slint_build::compile("ui/app.slint").expect("failed to compile ui/app.slint");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/winosrust.ico")
            .set_manifest_file("assets/winosrust.manifest")
            .set("FileDescription", "WinOSRust")
            .set("ProductName", "WinOSRust")
            .compile()
            .expect("failed to embed the Windows resources");
    }
}
