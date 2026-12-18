use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};

fn key() -> String {
    STANDARD.encode(SigningKey::from_bytes(&[42; 32]).verifying_key().to_bytes())
}
fn envelope(payload: Value) -> Vec<u8> {
    let bytes = serde_json::to_vec(&payload).unwrap();
    let signature = SigningKey::from_bytes(&[42; 32]).sign(&bytes);
    serde_json::to_vec(&json!({"payload":STANDARD.encode(bytes), "signature":STANDARD.encode(signature.to_bytes())})).unwrap()
}
fn fixture(dir: &Path, seq: u64, path: &str, field: &str) -> (Stamp, Vec<u8>) {
    let images = br#"{"files":{}}"#;
    let manifest = serde_json::to_vec(&json!({"schemaVersion":"1.2.0", "files":{(path):{"size":images.len(),"sha256":sha(images)}}})).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("manifest.json", manifest.as_slice()),
        (path, images.as_slice()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    let zip = zip.finish().unwrap().into_inner();
    let asset = |name: &str, bytes: &[u8]| json!({"name":name,"tag":format!("data-{seq}"),"size":bytes.len(),"sha256":sha(bytes)});
    let index = serde_json::to_vec(&json!({"files":{"data.zip":asset("data.zip",&zip)}})).unwrap();
    let raw = envelope(
        json!({"sequence":seq,"schemaVersion":"1.2.0","note":field,"branches":{"data":{"index":"manifest.json","sha256":sha(&manifest)}},"packages":asset("index-packages.json",&index)}),
    );
    let (stamp, _) = verify(&raw, &key()).unwrap();
    fs::write(stamp.path(dir, "zip"), zip).unwrap();
    fs::write(stamp.path(dir, "index"), index).unwrap();
    (stamp, raw)
}

#[test]
fn root_is_protected_against_rename_until_handle_closes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("cache");
    let moved = tmp.path().join("moved");
    let pin = cache::pin_root(&dir).unwrap();
    assert!(fs::rename(&dir, &moved).is_err());
    fs::write(dir.join("test"), b"ok").unwrap();
    drop(pin);
    fs::rename(&dir, &moved).unwrap();
}

#[test]
fn authenticated_history_only_selects_matching_stable_release() {
    let history = serde_json::to_vec(&json!({"releases":[
        {"sequence":1,"schemaVersion":null,"tag":"data-1"},
        {"sequence":6,"schemaVersion":"1.2.0","tag":"data-6"},
        {"sequence":7,"schemaVersion":"1.3.0-rc.1","tag":"data-7"},
        {"sequence":8,"schemaVersion":"1.3.0","tag":"../data-8"},
        {"sequence":9,"schemaVersion":"2.0.0","tag":"data-9"}
    ]}))
    .unwrap();
    let header: Header=serde_json::from_value(json!({"sequence":9,"schemaVersion":"2.0.0","history":{"name":"history.json","tag":"data-9","size":history.len(),"sha256":sha(&history)}})).unwrap();
    assert_eq!(choose_history(&header, &history).unwrap().sequence, 6);
    assert!(choose_history(&header, &history[1..]).is_err());
    for bad in [
        "data-0",
        "data-01",
        "data-+1",
        "data-2/../1",
        "https://example.org",
    ] {
        assert!(tag_number(bad).is_none());
    }
}

#[test]
fn damaged_signature_archive_or_staged_files_never_activate() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let s = Session::default();
        let (_, bad) = fixture(dir, 5, "../images.json", "");
        assert!(s.stage(dir, &bad, &key()).await.is_err());
        let (stamp, raw) = fixture(dir, 6, "assets/images.json", "");
        assert!(verify(&raw, KEY).is_err());
        let mut forged: Value = serde_json::from_slice(&raw).unwrap();
        forged["payload"] = Value::String(STANDARD.encode(b"{}"));
        assert!(
            matches!(verify(&serde_json::to_vec(&forged).unwrap(),&key()), Err(e) if e.contains("签名验证失败"))
        );
        assert!(s.accept(dir, 6, &key()).is_err());
        s.stage(dir, &raw, &key()).await.unwrap();
        assert!(s.offline(dir, &key()).unwrap().is_none());
        fs::write(stamp.path(dir, "zip"), b"damaged").unwrap();
        assert!(s.accept(dir, 6, &key()).is_err());
        assert!(!dir.join("active.json").exists());
    });
}

#[test]
fn rollback_uses_only_last_accepted_snapshot_without_lowering_floor() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let s = Session::default();
        let (_, first) = fixture(dir, 6, "assets/images.json", "");
        let (next, second) = fixture(dir, 7, "assets/images.json", "");
        s.stage(dir, &first, &key()).await.unwrap();
        s.accept(dir, 6, &key()).unwrap();
        s.stage(dir, &second, &key()).await.unwrap();
        assert_eq!(s.offline(dir, &key()).unwrap().unwrap().sequence, 6);
        s.accept(dir, 7, &key()).unwrap();
        s.accept(dir, 7, &key()).unwrap();
        assert_eq!(
            Session::default()
                .offline(dir, &key())
                .unwrap()
                .unwrap()
                .sequence,
            7
        );
        assert!(s.stage(dir, &first, &key()).await.is_err());
        let (_, conflict) = fixture(dir, 7, "assets/images.json", "conflict");
        assert!(s.stage(dir, &conflict, &key()).await.is_err());
        fs::write(next.path(dir, "index"), b"{} ").unwrap();
        assert_eq!(s.offline(dir, &key()).unwrap().unwrap().sequence, 6);
        assert!(s.stage(dir, &first, &key()).await.is_err());
        fs::write(dir.join("active.json"), b"{}").unwrap();
        assert!(s.offline(dir, &key()).is_err());
    });
}

#[test]
#[ignore = "需要连接 GitHub 正式资料仓库，所有读写仅在隔离临时目录中"]
fn signed_release_offline_round_trip() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let s = Session::default();
        let snapshot = s.refresh(dir, KEY).await.unwrap();
        assert!(s.offline(dir, KEY).unwrap().is_none());
        assert!(snapshot.files["items/furniture.json"].is_array());
        s.accept(dir, snapshot.sequence, KEY).unwrap();
        let offline = Session::default().offline(dir, KEY).unwrap().unwrap();
        assert_eq!(offline.sequence, snapshot.sequence);
        assert!(offline.files == snapshot.files);
        println!(
            "data-{} schema {} files {}",
            snapshot.sequence,
            snapshot.schema_version,
            snapshot.files.len()
        );
    });
}
