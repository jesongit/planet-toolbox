use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;

#[test]
fn missing_or_failed_frontend_and_settings_checks_keep_backups() {
    assert!(!cleanup_allowed(true, true, None));
    assert!(!cleanup_allowed(true, true, Some(false)));
    assert!(!cleanup_allowed(false, true, Some(true)));
    assert!(!cleanup_allowed(true, false, Some(true)));
    assert!(cleanup_allowed(true, true, Some(true)));
}

fn sample() -> serde_json::Value {
    json!({"version":"1.2.0", "url":format!("{RELEASES}v1.2.0/toolbox.exe"), "sha256":format!("{:x}",Sha256::digest(b"data")), "size":4})
}
fn signed(value: serde_json::Value) -> (Vec<u8>, String) {
    let key = SigningKey::from_bytes(&[0x36; 32]);
    let raw = serde_json::to_vec(&value).unwrap();
    let envelope = json!({"payload":STANDARD.encode(&raw),"signature":STANDARD.encode(key.sign(&raw).to_bytes())});
    (
        serde_json::to_vec(&envelope).unwrap(),
        STANDARD.encode(key.verifying_key().to_bytes()),
    )
}
#[test]
fn authentic_manifest_required() {
    let (raw, key) = signed(sample());
    assert!(verify(&raw, &key).is_ok());
    let mut tampered: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    tampered["payload"] = json!(STANDARD.encode(b"{\"version\":\"9\"}"));
    assert!(verify(&serde_json::to_vec(&tampered).unwrap(), &key)
        .unwrap_err()
        .contains("签名"));
    assert!(verify(&raw, &STANDARD.encode([0; 32])).is_err());
    assert!(verify(&vec![0; MANIFEST_LIMIT + 1], &key).is_err());
}
#[test]
fn signed_payload_cannot_redirect_or_escape() {
    for url in [
        "http://github.com/jesongit/planet-toolbox/releases/download/v1.2.0/test.exe",
        "https://example.com/toolbox.exe",
        &format!("https://gh.pid.im/{RELEASES}v1.2.0/toolbox.exe"),
        &format!("{RELEASES}v1.2.0/../toolbox.exe"),
        &format!("{RELEASES}v1.2.0/%2e%2e%2ffile.exe"),
        &format!("{RELEASES}v1.2.1/file.exe"),
        &format!("{RELEASES}v1.2.0/dll.dll"),
    ] {
        let mut value = sample();
        value["url"] = json!(url);
        let (raw, key) = signed(value);
        assert!(verify(&raw, &key).is_err());
    }
    for (field, bad) in [
        ("size", json!(0)),
        ("size", json!(ASSET_LIMIT + 1)),
        ("sha256", json!("xyz")),
        ("path", json!("C:\\file.exe")),
    ] {
        let mut value = sample();
        value[field] = bad;
        let (raw, key) = signed(value);
        assert!(verify(&raw, &key).is_err());
    }
}
#[test]
fn no_replay_or_downgrade() {
    let next = Version::parse("1.10.0").unwrap();
    assert!(newer(&next, "1.9.9").unwrap());
    assert!(newer(&next, "1.10.0-rc.1").unwrap());
    assert!(!newer(&next, "1.10.0").unwrap());
    assert!(!newer(&next, "1.10.0+build.1").unwrap());
    assert!(!newer(&next, "2.0.0").unwrap());
    assert!(newer(&next, "invalid").is_err());
}
#[test]
fn size_and_digest_must_both_match() {
    let (raw, key) = signed(sample());
    let release = verify(&raw, &key).unwrap();
    assert!(check_hash(&release, 4, Sha256::new().chain_update(b"data")).is_ok());
    assert!(check_hash(&release, 3, Sha256::new().chain_update(b"data")).is_err());
    assert!(check_hash(&release, 4, Sha256::new().chain_update(b"fake")).is_err());
}

#[cfg(not(feature = "update-test"))]
#[test]
#[ignore = "真实分发软件包，只下载和校验，不执行"]
fn signed_release_toolbox_round_trip() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let log = Distribution::new("toolbox_test");
        let plan = Plan::latest(dir.path(), "toolbox", log).await.unwrap();
        let raw = plan
            .metadata("update.json", MANIFEST_LIMIT as u64, log)
            .await
            .unwrap();
        let mut release = verify(&raw, KEY).unwrap();
        let nodes = executable_sources(&plan, &release).unwrap();
        assert!(!nodes[0].urls[0].starts_with("https://github.com/"));
        for (index, node) in nodes.into_iter().enumerate() {
            assert_eq!(node.github, node.urls[0] == release.url);
            let bytes =
                crate::distributor::download(node.urls, release.size, &release.sha256, log, || {
                    |_| {}
                })
                .await
                .unwrap();
            check_hash(
                &release,
                bytes.len() as u64,
                Sha256::new().chain_update(&bytes),
            )
            .unwrap();
            println!(
                "source {index} github={} toolbox {} {} {}",
                node.github,
                release.version,
                bytes.len(),
                release.sha256
            );
        }
        release.size += 1;
        assert!(executable_sources(&plan, &release).is_err());
        release.version = Version::new(0, 0, 0);
        assert!(executable_sources(&plan, &release).is_err());
        let again = Plan::latest(dir.path(), "toolbox", log).await.unwrap();
        assert_eq!(plan.version(), again.version());
    });
}

#[cfg(not(feature = "update-test"))]
#[test]
#[ignore = "仅验证签名分发清单允许的 GitHub 原始附件回退"]
fn github_origin_round_trip() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let log = Distribution::new("origin_test");
        let plan = Plan::latest(dir.path(), "toolbox", log).await.unwrap();
        let raw = plan
            .metadata("update.json", MANIFEST_LIMIT as u64, log)
            .await
            .unwrap();
        let release = verify(&raw, KEY).unwrap();
        let origin = executable_sources(&plan, &release)
            .unwrap()
            .into_iter()
            .flat_map(|node| node.urls)
            .find(|s| *s == release.url)
            .unwrap();
        let bytes =
            crate::distributor::download(vec![origin], release.size, &release.sha256, log, || {
                |_| {}
            })
            .await
            .unwrap();
        check_hash(
            &release,
            bytes.len() as u64,
            Sha256::new().chain_update(&bytes),
        )
        .unwrap();
    });
}
