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
fn fallback_only_on_transport_failure() {
    tauri::async_runtime::block_on(async {
        for url in [LATEST, &format!("{RELEASES}v1.2.0/toolbox.exe")] {
            let mut calls = Vec::new();
            let data = via_sources(url, |target| {
                calls.push(target.to_owned());
                std::future::ready(Ok((calls.len() == 2).then_some("ok")))
            })
            .await;
            assert_eq!(data.unwrap(), "ok");
            assert_eq!(calls, [url.to_owned(), format!("https://gh.pid.im/{url}")]);
            for result in [Ok(Some(1)), Err("校验失败".to_string())] {
                let mut count = 0;
                let actual = via_sources(url, |_| {
                    count += 1;
                    std::future::ready(result.clone())
                })
                .await;
                assert_eq!(count, 1);
                assert_eq!(actual, result.map(Option::unwrap));
            }
            assert!(via_sources(url, async |_| Ok(None::<()>)).await.is_err());
        }
    });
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
