fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    // Cargo launches test binaries directly and cannot display a UAC prompt.
    // Keep development and isolated update drills runnable without elevation.
    let manifest = include_str!("app.manifest");
    let manifest =
        if std::env::var("PROFILE").as_deref() == Ok("debug") || cfg!(feature = "update-test") {
            manifest.replace("requireAdministrator", "asInvoker")
        } else {
            manifest.to_owned()
        };
    let windows = tauri_build::WindowsAttributes::new().app_manifest(manifest);
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("Windows 应用资源构建失败");
}
