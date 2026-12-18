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
    let images = br#"{"files":{"test":{"hd":"test.webp"}}}"#;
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
fn zip_progress_is_throttled_resets_on_retry_and_always_finishes() {
    let events = Mutex::new(Vec::new());
    let send = |p: Progress| {
        events
            .lock()
            .unwrap()
            .push((p.phase, p.downloaded, p.total))
    };
    let mut first = Transfer::start(Some(&send), 1024);
    let start = first.last.unwrap().0;
    first.received(128, start + Duration::from_millis(30));
    first.received(256, start + Duration::from_millis(101));
    let mut retry = Transfer::start(Some(&send), 1024);
    let now = retry.last.unwrap().0;
    retry.received(1024, now);
    retry.received(1024, now);
    phase(Some(&send), "verifying", 1024);
    assert_eq!(
        *events.lock().unwrap(),
        vec![
            ("downloading", 0, 1024),
            ("downloading", 256, 1024),
            ("downloading", 0, 1024),
            ("downloading", 1024, 1024),
            ("verifying", 1024, 1024),
        ]
    );
}

#[test]
fn cached_zip_reports_index_stage_then_verification_without_download() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (stamp, raw) = fixture(dir, 6, "assets/images.json", "");
        let size = fs::metadata(stamp.path(dir, "zip")).unwrap().len();
        let events = Mutex::new(Vec::new());
        let send = |p| events.lock().unwrap().push(p);
        Session::default()
            .stage(dir, &raw, &key(), Some(&send), None)
            .await
            .unwrap();
        assert_eq!(
            *events.lock().unwrap(),
            vec![
                Progress {
                    phase: "indexing",
                    downloaded: 0,
                    total: 0,
                },
                Progress {
                    phase: "verifying",
                    downloaded: size,
                    total: size
                }
            ]
        );
    });
}

#[test]
fn first_load_only_retries_direct_after_short_timeout_and_failed_proxy() {
    use Attempt::*;
    let run = |first_load, outcomes: Vec<Result<Attempt>>| {
        let mut calls = Vec::new();
        let mut outcomes = outcomes.into_iter();
        let result =
            tauri::async_runtime::block_on(via_data_sources(RELEASES, first_load, |url, short| {
                calls.push((url, short));
                std::future::ready(outcomes.next().expect("unexpected retry"))
            }));
        assert!(outcomes.next().is_none());
        (calls, result)
    };
    let direct = (RELEASES.to_owned(), false);
    let short = (RELEASES.to_owned(), true);
    let proxy = (format!("https://gh.pid.im/{RELEASES}"), false);
    let (calls, result) = run(
        true,
        vec![
            Ok(HeaderTimeout),
            Ok(TransportFailure),
            Ok(Received(vec![1])),
        ],
    );
    assert_eq!(calls, [short.clone(), proxy.clone(), direct.clone()]);
    assert_eq!(result.unwrap(), [1]);
    let (calls, result) = run(false, vec![Ok(TransportFailure), Ok(TransportFailure)]);
    assert_eq!(calls, [direct, proxy.clone()]);
    assert!(result.is_err());
    let (calls, result) = run(true, vec![Ok(TransportFailure), Ok(TransportFailure)]);
    assert_eq!(calls, [short.clone(), proxy.clone()]);
    assert!(result.is_err());
    let (calls, result) = run(
        true,
        vec![Ok(HeaderTimeout), Err("资料下载超出大小限制".into())],
    );
    assert_eq!(calls, [short.clone(), proxy.clone()]);
    assert_eq!(result.unwrap_err(), "资料下载超出大小限制");
    // 收到完整响应后才做签名、格式与摘要校验，校验失败不触发新请求。
    let (calls, result) = run(
        true,
        vec![Ok(HeaderTimeout), Ok(Received(b"invalid".to_vec()))],
    );
    assert_eq!(calls, [short.clone(), proxy]);
    assert!(verify(&result.unwrap(), KEY).is_err());
    let (calls, result) = run(true, vec![Ok(Received(vec![2]))]);
    assert_eq!(calls, [short]);
    assert!(check(&result.unwrap(), 1, &sha(&[3])).is_err());
}

#[test]
fn data_requests_share_one_client() {
    tauri::async_runtime::block_on(async {
        assert!(std::ptr::eq(
            client().await.unwrap(),
            client().await.unwrap()
        ));
    });
}

#[test]
fn light_response_requires_explicit_loaded_active_intact_snapshot() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let s = Session::default();
        let (stamp, raw) = fixture(dir, 6, "assets/images.json", "");
        let key = key();
        let check = |known| s.stage(dir, &raw, &key, None, known);
        assert!(!check(Some(6)).await.unwrap().files.is_empty());
        assert!(!check(Some(6)).await.unwrap().files.is_empty());
        s.accept(dir, 6, &key).unwrap();
        assert!(check(Some(6)).await.unwrap().files.is_empty());
        assert!(!check(None).await.unwrap().files.is_empty());
        assert!(!check(Some(5)).await.unwrap().files.is_empty());
        assert!(!Session::default()
            .stage(dir, &raw, &key, None, Some(6))
            .await
            .unwrap()
            .files
            .is_empty());
        assert!(s.stage(dir, &raw, KEY, None, Some(6)).await.is_err());
        let (_, conflict) = fixture(dir, 6, "assets/images.json", "conflict");
        assert!(s.stage(dir, &conflict, &key, None, Some(6)).await.is_err());
        fs::write(stamp.path(dir, "json"), b"damaged").unwrap();
        assert!(!check(Some(6)).await.unwrap().files.is_empty());
        assert!(check(Some(6)).await.unwrap().files.is_empty());
        assert_eq!(fs::read(stamp.path(dir, "json")).unwrap(), raw);
    });
}

#[test]
fn image_cleanup_requires_two_verified_versions_and_excludes_pending_updates() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let s = Session::default();
        let (previous, first) = fixture(dir, 6, "assets/images.json", "");
        let (_, second) = fixture(dir, 7, "assets/images.json", "");
        let (_, third) = fixture(dir, 8, "assets/images.json", "");
        let skip =
            |seq| s.with_image_indexes(dir, &key(), seq, |_, _| panic!("unexpected cleanup"));
        s.stage(dir, &first, &key(), None, None).await.unwrap();
        s.accept(dir, 6, &key()).unwrap();
        skip(6);
        s.stage(dir, &second, &key(), None, None).await.unwrap();
        s.accept(dir, 7, &key()).unwrap();
        skip(6);
        let mut ran = false;
        s.with_image_indexes(dir, &key(), 7, |current, old| {
            assert_eq!(current["files"]["test"]["hd"], "test.webp");
            assert_eq!(old["files"]["test"]["hd"], "test.webp");
            assert!(s.gate.try_lock().is_err());
            ran = true;
        });
        assert!(ran);
        let guard = s.gate.lock().await;
        skip(7);
        drop(guard);
        let path = previous.path(dir, "index");
        let index = fs::read(&path).unwrap();
        fs::write(&path, b"invalid").unwrap();
        skip(7);
        fs::write(&path, index).unwrap();
        s.stage(dir, &third, &key(), None, None).await.unwrap();
        skip(7);
    });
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
        assert!(s.stage(dir, &bad, &key(), None, None).await.is_err());
        let (stamp, raw) = fixture(dir, 6, "assets/images.json", "");
        assert!(verify(&raw, KEY).is_err());
        let mut forged: Value = serde_json::from_slice(&raw).unwrap();
        forged["payload"] = Value::String(STANDARD.encode(b"{}"));
        assert!(
            matches!(verify(&serde_json::to_vec(&forged).unwrap(),&key()), Err(e) if e.contains("签名验证失败"))
        );
        assert!(s.accept(dir, 6, &key()).is_err());
        s.stage(dir, &raw, &key(), None, None).await.unwrap();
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
        s.stage(dir, &first, &key(), None, None).await.unwrap();
        s.accept(dir, 6, &key()).unwrap();
        s.stage(dir, &second, &key(), None, None).await.unwrap();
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
        assert!(s.stage(dir, &first, &key(), None, None).await.is_err());
        let (_, conflict) = fixture(dir, 7, "assets/images.json", "conflict");
        assert!(s.stage(dir, &conflict, &key(), None, None).await.is_err());
        fs::write(next.path(dir, "index"), b"{} ").unwrap();
        assert_eq!(s.offline(dir, &key()).unwrap().unwrap().sequence, 6);
        assert!(s.stage(dir, &first, &key(), None, None).await.is_err());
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
        let events = Mutex::new(Vec::new());
        let send = |p| events.lock().unwrap().push(p);
        let snapshot = s.refresh(dir, KEY, Some(&send), None).await.unwrap();
        let events = events.into_inner().unwrap();
        assert_eq!(
            events[0],
            Progress {
                phase: "checking",
                downloaded: 0,
                total: 0
            }
        );
        assert_eq!(
            events[1],
            Progress {
                phase: "indexing",
                downloaded: 0,
                total: 0
            }
        );
        let events = &events[2..];
        let total = events[0].total;
        assert_eq!(
            events[0],
            Progress {
                phase: "downloading",
                downloaded: 0,
                total
            }
        );
        assert_eq!(
            events[events.len() - 2],
            Progress {
                phase: "downloading",
                downloaded: total,
                total
            }
        );
        assert_eq!(
            events[events.len() - 1],
            Progress {
                phase: "verifying",
                downloaded: total,
                total
            }
        );
        assert!(events
            .iter()
            .all(|p| p.total == total && p.downloaded <= total));
        assert!(s.offline(dir, KEY).unwrap().is_none());
        assert!(snapshot.files["items/furniture.json"].is_array());
        s.accept(dir, snapshot.sequence, KEY).unwrap();
        let offline = Session::default().offline(dir, KEY).unwrap().unwrap();
        assert_eq!(offline.sequence, snapshot.sequence);
        assert!(offline.files == snapshot.files);
        // 使用已验签的同一发布，避免测试期间发布新版本影响结果。
        let stamp = s.offered.lock().unwrap()[&snapshot.sequence].stamp.clone();
        let raw = fs::read(stamp.path(dir, "json")).unwrap();
        let known = Some(snapshot.sequence);
        assert!(s
            .stage(dir, &raw, KEY, None, known)
            .await
            .unwrap()
            .files
            .is_empty());
        fs::write(stamp.path(dir, "zip"), b"damaged").unwrap();
        let repaired = s.stage(dir, &raw, KEY, None, known).await.unwrap();
        assert!(snapshot.files == repaired.files);
        assert!(s
            .stage(dir, &raw, KEY, None, known)
            .await
            .unwrap()
            .files
            .is_empty());
        println!(
            "data-{} schema {} files {}",
            snapshot.sequence,
            snapshot.schema_version,
            snapshot.files.len()
        );
    });
}
