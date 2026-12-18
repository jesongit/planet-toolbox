use super::*;
use std::path::PathBuf;

const OLD: &[u8] = b"isolated old toolbox";
fn digest() -> String {
    format!("{:x}", Sha256::digest(OLD))
}
struct Fixture {
    _temp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    target: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("test.updates");
        let target = temp.path().join("current.exe");
        fs::write(&target, b"new toolbox").unwrap();
        let root = base.join("backup-AbC123");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("previous.exe"), OLD).unwrap();
        fs::create_dir_all(root.join("local/EBWebView/Default/Cache")).unwrap();
        fs::write(
            root.join("local/EBWebView/Local State"),
            br#"{"test":true}"#,
        )
        .unwrap();
        fs::write(
            root.join("local/EBWebView/Default/Preferences"),
            br#"{"test":true}"#,
        )
        .unwrap();
        fs::write(root.join("local/EBWebView/Default/Cache/data_0"), b"cache").unwrap();
        Self {
            _temp: temp,
            base,
            root,
            target,
        }
    }
    fn retain(&self) {
        clear(&self.base, &self.target, &digest()).unwrap();
        assert!(self.root.join("previous.exe").exists());
        assert!(self
            .root
            .join("local/EBWebView/Default/Cache/data_0")
            .exists());
    }
}

#[test]
fn executable_browser_components_are_limited_to_exact_locations() {
    assert!(browser_component("Default/Secure Preferences.bak"));
    assert!(browser_component(
        "Speech Recognition/1.15.0.1/Microsoft.CognitiveServices.Speech.core.dll"
    ));
    assert!(browser_component(
        "Subresource Filter/Unindexed Rules/2026.12.11.3/adblock_snippet.js"
    ));
    for file in [
        "Default/hidden.bak",
        "Default/adblock_snippet.js",
        "Speech Recognition/xyz/Microsoft.CognitiveServices.Speech.core.dll",
        "Speech Recognition/../Microsoft.CognitiveServices.Speech.core.dll",
    ] {
        assert!(!browser_component(file));
    }
}

#[test]
fn only_pinned_pre_receipt_tree_is_removed() {
    let f = Fixture::new();
    fs::create_dir(f.root.join("local/logs")).unwrap();
    fs::write(f.root.join("local/logs/toolbox-0.jsonl"), b"{}\n").unwrap();
    fs::write(
        f.root.join("local/toolbox-debug.enabled"),
        b"toolbox.debug.v1\n",
    )
    .unwrap();
    let sibling = f.base.join("backup-manual");
    fs::create_dir(&sibling).unwrap();
    clear(&f.base, &f.target, &digest()).unwrap();
    assert!(!f.root.exists());
    assert!(sibling.exists());
    assert!(f.target.exists());
}

#[test]
fn unexpected_contents_or_invalid_receipt_never_fall_back() {
    for name in [
        RECEIPT,
        "verified-v2.sha256",
        "notes.txt",
        "local/private.json",
        "local/EBWebView/Default/private.docx",
        "local/toolbox-debug.enabled",
        "roaming",
        "local/EBWebView/Local State",
        "local/EBWebView/Default/Preferences",
        "previous.exe",
    ] {
        let f = Fixture::new();
        fs::write(f.root.join(name), b"invalid").unwrap();
        f.retain();
    }
    let f = Fixture::new();
    fs::create_dir(f.root.join(RECEIPT)).unwrap();
    f.retain();
    let f = Fixture::new();
    fs::write(f.base.join(recovery::PENDING), b"keep").unwrap();
    f.retain();
}

#[test]
fn active_locked_linked_or_later_modified_data_is_kept() {
    let f = Fixture::new();
    clear(&f.base, &f.root.join("previous.exe"), &digest()).unwrap();
    assert!(f.root.join("previous.exe").exists());
    let guard = OpenOptions::new()
        .write(true)
        .open(f.root.join("local/EBWebView/Default/Cache/data_0"))
        .unwrap();
    f.retain();
    drop(guard);
    let link = f._temp.path().join("external");
    fs::hard_link(f.root.join("local/EBWebView/Default/Cache/data_0"), &link).unwrap();
    f.retain();
    assert_eq!(fs::read(link).unwrap(), b"cache");
    let f = Fixture::new();
    let edited = f.root.join("local/EBWebView/Default/Cache/data_0");
    File::options()
        .write(true)
        .open(edited)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(60))
        .unwrap();
    f.retain();
}

#[test]
fn reparse_point_never_traverses_outside_backup() {
    let f = Fixture::new();
    let outside = f._temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"preserve").unwrap();
    assert!(std::process::Command::new("cmd")
        .args([
            "/d",
            "/c",
            "mklink",
            "/J",
            "junction",
            r"..\..\..\..\..\outside"
        ])
        .current_dir(f.root.join("local/EBWebView/Default"))
        .status()
        .unwrap()
        .success());
    f.retain();
    assert!(outside.join("keep").exists());
}

#[test]
#[cfg(not(feature = "update-test"))]
fn official_legacy_version_must_be_strictly_older() {
    assert!(trusted(APP, &Version::new(1, 0, 0)).is_none());
    assert!(trusted(APP, &Version::new(0, 9, 9)).is_none());
    assert!(trusted("im.pid.xbgd.toolbox.test.fake", &Version::new(1, 0, 1)).is_none());
    assert_eq!(
        trusted(APP, &Version::new(1, 0, 1)).as_deref(),
        Some(OFFICIAL)
    );
}

#[test]
#[cfg(feature = "update-test")]
fn drill_rejects_production_identity() {
    assert!(trusted("im.pid.xbgd.toolbox", &Version::new(2, 0, 0)).is_none());
}

#[test]
#[ignore = "仅按显式路径只读检查一个正式备份，不执行清理"]
#[cfg(not(feature = "update-test"))]
fn legacy_official_dry_run() {
    let root =
        PathBuf::from(std::env::var_os("PLANET_LEGACY_DRY_RUN_PATH").expect("未指定检查路径"));
    let base = dirs::data_local_dir()
        .unwrap()
        .join(format!("{APP}.updates"));
    assert_eq!(root.parent(), Some(base.as_path()));
    let _base = pin_directory(&base, false, FILE_SHARE_READ | FILE_SHARE_WRITE).unwrap();
    let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
    let eligible = !recovery::exists(&base.join(recovery::PENDING)).unwrap()
        && trusted(APP, &current)
            .is_some_and(|hash| inspect(&root, &executable, &hash, false).is_ok());
    println!("legacy_eligible={eligible}");
}
