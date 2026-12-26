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

// 从同一份真实、已验签的资料候选里取得图片索引和附件，避免钉住某个旧分片。
pub(crate) async fn signed_images(dir: &Path) -> (Arc<Plan>, Value, Value) {
    let session = Session::default();
    let snapshot = session.refresh(dir, KEY, None, None).await.unwrap();
    let plan = session
        .plan(dir, false, Distribution::new("test"))
        .await
        .unwrap();
    assert_eq!(tag_number(plan.version()), Some(snapshot.sequence));
    let offered = session.offered.lock().unwrap();
    let active = &offered[&snapshot.sequence];
    (plan, active.images.clone(), active.packages.clone())
}

#[test]
fn image_reuse_only_for_older_snapshot_absent_from_signed_history() {
    assert!(allow_image_reuse(
        10,
        "data-11",
        distributor::HISTORY_MISSING
    ));
    assert!(!allow_image_reuse(10, "data-11", "分发清单签名验证失败"));
    assert!(!allow_image_reuse(10, "data-11", "分发请求超时"));
    assert!(!allow_image_reuse(
        11,
        "data-11",
        distributor::HISTORY_MISSING
    ));
    assert!(!allow_image_reuse(
        12,
        "data-11",
        distributor::HISTORY_MISSING
    ));
    assert!(!allow_image_reuse(
        10,
        "data-011",
        distributor::HISTORY_MISSING
    ));
}

#[test]
fn newer_sequence_reuses_only_matching_assets_without_touching_old_snapshot() {
    tauri::async_runtime::block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (old, raw) = fixture(dir, 10, "assets/images.json", "");
        let session = Session::default();
        session.stage(dir, &raw, &key(), None, None).await.unwrap();
        session.accept(dir, 10, &key()).unwrap();
        let mut new_release: Value =
            serde_json::from_slice(&authenticate(&raw, &key()).unwrap()).unwrap();
        new_release["sequence"] = json!(11);
        let newer = envelope(new_release);
        let (next, _) = verify(&newer, &key()).unwrap();
        let cold = Session::default();
        let old_zip = fs::read(old.path(dir, "zip")).unwrap();
        fs::write(old.path(dir, "zip"), vec![0; old_zip.len()]).unwrap();
        // No Plan is available in this test. A mismatched digest must block staging.
        assert!(cold.stage(dir, &newer, &key(), None, None).await.is_err());
        assert!(!next.path(dir, "zip").exists());
        fs::write(old.path(dir, "zip"), &old_zip).unwrap();
        let progress = Mutex::new(Vec::new());
        let send = |p| progress.lock().unwrap().push(p);
        cold.stage(dir, &newer, &key(), Some(&send), None)
            .await
            .unwrap();
        assert!(progress
            .into_inner()
            .unwrap()
            .iter()
            .all(|p| p.phase != "downloading"));
        assert_eq!(cold.offline(dir, &key()).unwrap().unwrap().sequence, 10);
        cold.accept(dir, 11, &key()).unwrap();
        assert_eq!(cold.offline(dir, &key()).unwrap().unwrap().sequence, 11);
        fs::write(next.path(dir, "zip"), b"bad").unwrap();
        assert_eq!(cold.offline(dir, &key()).unwrap().unwrap().sequence, 10);
        assert!(cold.stage(dir, &raw, &key(), None, None).await.is_err());
    });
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
fn data_requests_share_one_client() {
    tauri::async_runtime::block_on(async {
        assert!(std::ptr::eq(
            distributor::http::client().await.unwrap(),
            distributor::http::client().await.unwrap()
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
#[ignore = "需要连接正式分发节点，所有读写仅在隔离临时目录中"]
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
        let plan = s
            .distribution
            .lock()
            .await
            .as_ref()
            .unwrap()
            .1
            .clone()
            .unwrap();
        assert!(plan.matches_file("planet-data.json", &raw));
        assert!(!plan.matches_file("planet-data.json", &raw[1..]));
        let log = Distribution::new("test");
        let (_, release) = verify(&raw, KEY).unwrap();
        let index_bytes = fs::read(stamp.path(dir, "index")).unwrap();
        let (_, mut zip) = data_asset(&release, &index_bytes).unwrap();
        zip.check_distribution(Some(&plan), log).await.unwrap();
        zip.sha256 = sha(b"wrong package");
        assert!(zip.check_distribution(Some(&plan), log).await.is_err());
        // 模拟旧版程序留下的业务缓存，仅有已验签的资料、索引、ZIP 和激活记录。
        let migrated = tempfile::tempdir().unwrap();
        for path in [
            dir.join("active.json"),
            stamp.path(dir, "json"),
            stamp.path(dir, "index"),
            stamp.path(dir, "zip"),
        ] {
            fs::copy(&path, migrated.path().join(path.file_name().unwrap())).unwrap();
        }
        let cold = Session::default();
        assert_eq!(
            cold.offline(migrated.path(), KEY)
                .unwrap()
                .unwrap()
                .sequence,
            snapshot.sequence
        );
        let events = Mutex::new(Vec::new());
        let report = |p| events.lock().unwrap().push(p);
        *cold.distribution.lock().await = Some((Instant::now(), Ok(plan)));
        let same = cold
            .refresh(migrated.path(), KEY, Some(&report), known)
            .await
            .unwrap();
        assert!(same.files.is_empty());
        let events = events.into_inner().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].phase, "checking");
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
