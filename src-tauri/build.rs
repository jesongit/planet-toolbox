fn main() {
    println!("cargo:rustc-check-cfg=cfg(local_module)");
    println!("cargo:rerun-if-changed=engine.local");
    println!("cargo:rerun-if-env-changed=TOOLBOX_PUBLIC_ONLY");
    println!("cargo:rerun-if-env-changed=TOOLBOX_MODULE_DIR");
    let config = std::path::Path::new("engine.local");
    let mut registration = String::new();
    if !cfg!(feature = "update-test")
        && std::env::var_os("TOOLBOX_PUBLIC_ONLY").is_none()
        && (std::env::var_os("TOOLBOX_MODULE_DIR").is_some() || config.exists())
    {
        let root = match std::env::var_os("TOOLBOX_MODULE_DIR") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::PathBuf::from(
                std::fs::read_to_string(config).expect("无法读取本机构建配置").trim(),
            ),
        };
        assert!(
            root.is_absolute() && root.join("mod.rs").is_file(),
            "本机构建配置无效"
        );
        registration = format!("#[path = {:?}] mod enhanced;", root.join("mod.rs"));
        println!("cargo:rustc-cfg=local_module");
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("registration.rs"), registration).unwrap();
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
