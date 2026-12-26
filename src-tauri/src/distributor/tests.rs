use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};

#[test]
fn envelope_pins_key_and_signs_raw_bytes() {
    let secret = SigningKey::from_bytes(&[21; 32]);
    let key = secret.verifying_key().to_bytes();
    let payload = br#"{ "test" : 7 }"#;
    let mut e = Envelope {
        key_id: sha(&key)[..16].into(),
        payload: STANDARD.encode(payload),
        signature: STANDARD.encode(secret.sign(payload).to_bytes()),
    };
    let (v, d) = e.verify::<Value>(&key).unwrap();
    assert_eq!(v["test"], 7);
    assert_eq!(d, sha(payload));
    assert!(e.decode::<Value>().is_err());
    e.payload = STANDARD.encode(br#"{"test":7}"#);
    assert!(e.verify::<Value>(&key).is_err());
    e.payload = STANDARD.encode(payload);
    e.key_id.clear();
    assert!(e.verify::<Value>(&key).is_err());
}

#[test]
fn prefix_and_path_segments_stay_on_origin() {
    let base = "https://cdn.pid.im/nested/";
    assert_eq!(
        url(base, "projects/data/version #1/a?b/%2f").unwrap(),
        "https://cdn.pid.im/nested/projects/data/version%20%231/a%3Fb/%252f"
    );
    for path in ["", "/a", "a/", "a//b", "./x", "a/../b", "a\\b", "x\nb"] {
        assert!(url(base, path).is_err());
    }
}

fn plan() -> Plan {
    Plan {
        target: Reference {
            project: "data".into(),
            version: "data-8".into(),
            revision: 2,
            sha256: "a".repeat(64),
            path: "projects/data/releases/2.json".into(),
        },
        roots: vec![Mirror {
            root: "https://r2.pid.im/base".into(),
            id: "r2".into(),
            groups: vec!["offline".into()],
        }],
        store: snapshot::Store {
            dir: Default::default(),
            roots: vec![],
        },
        release: serde_json::from_value(json!({
            "protocol":2,"kind":"release","project":"data","version":"data-8","revision":2,
            "groups":[],"sources":[]
        }))
        .unwrap(),
        files: HashMap::from([(
            "data.zip".to_string(),
            File {
                group: "offline",
                size: 4,
                sha256: sha(b"data"),
                archive: None,
                sources: vec![
                    "https://github.com/jesongit/planet-data/releases/download/data-5/data.zip"
                        .into(),
                    "https://other.invalid/file".into(),
                ],
            },
        )]),
    }
}
#[test]
fn node_buttons_group_ready_endpoints_and_bind_the_selection_to_the_file() {
    let mut p = plan();
    p.target.version = "data-5".into();
    let digest = sha(b"data");
    let first = p.checked_nodes("data.zip", 4, &digest).unwrap();
    assert_eq!(first.len(), 2);
    assert!(!first[0].github);
    assert!(first[1].github);
    p.roots.insert(
        0,
        Mirror {
            root: "https://cdn.pid.im".into(),
            id: "main".into(),
            groups: vec!["offline".into()],
        },
    );
    p.roots.insert(
        1,
        Mirror {
            root: "https://cdn4.pid.im".into(),
            ..p.roots[0].clone()
        },
    );
    let nodes = p.checked_nodes("data.zip", 4, &digest).unwrap();
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[0].urls.len(), 2);
    assert_eq!(nodes[1].id, first[0].id);
    assert_eq!(nodes[2].id, first[1].id);
    assert_eq!(nodes[2].urls, first[1].urls);
    assert_eq!(
        nodes
            .iter()
            .flat_map(|n| n.urls.iter().cloned())
            .collect::<Vec<_>>(),
        p.checked_sources("data.zip", p.version(), 4, &digest)
            .unwrap()
    );
    let ipc = serde_json::to_value(&nodes).unwrap();
    for (i, node) in nodes.iter().enumerate() {
        assert_eq!(ipc[i], json!({"id": node.id, "github": i == 2}));
    }
    p.files.get_mut("data.zip").unwrap().sources.clear();
    assert_eq!(p.checked_nodes("data.zip", 4, &digest).unwrap().len(), 2);
    p.files.get_mut("data.zip").unwrap().sha256 = sha(b"more");
    assert!(p.checked_nodes("data.zip", 4, &digest).is_err());
    assert_ne!(
        p.checked_nodes("data.zip", 4, &sha(b"more")).unwrap()[0].id,
        nodes[0].id
    );
}

#[test]
fn mirror_first_only_exact_bound_github_asset_can_follow() {
    let mut p = plan();
    let digest = sha(b"data");
    let get = |p: &Plan, tag: &str| p.checked_sources("data.zip", tag, 4, &digest);
    assert_eq!(
        get(&p, "data-5").unwrap(),
        [
            &format!(
                "https://r2.pid.im/base/v2/objects/data/sha256/{}/{digest}",
                &digest[..2]
            ),
            "https://github.com/jesongit/planet-data/releases/download/data-5/data.zip"
        ]
    );
    assert_eq!(get(&p, "data-8").unwrap().len(), 1);
    assert!(p.checked_sources("data.zip", "data-5", 3, &digest).is_err());
    assert!(p
        .checked_sources("data.zip", "data-5", 4, &sha(b"fake"))
        .is_err());
    assert!(p
        .checked_sources("other/data.zip", "data-5", 4, &digest)
        .is_err());
    p.roots[0].groups = vec!["metadata".into()];
    assert_eq!(
        get(&p, "data-5").unwrap(),
        ["https://github.com/jesongit/planet-data/releases/download/data-5/data.zip"]
    );
    assert!(get(&p, "data-8").is_err());
    p.target.version = "data-5".into();
    assert!(p.checked_nodes("data.zip", 4, &digest).unwrap()[0].github);
    assert!(p.matches_file("data.zip", b"data"));
    assert!(!p.matches_file("data.zip", b"fake"));
    p.files.get_mut("data.zip").unwrap().archive = Some(Archive {
        member: "x".into(),
        sha256: digest.clone(),
        size: 4,
    });
    assert!(get(&p, "data-5").is_err());
    p.roots.clear();
    assert!(p
        .sources("data.zip", &p.files["data.zip"], "data-5")
        .is_err());
}

#[test]
fn reference_needs_matching_project_and_revision_directory() {
    let mut reference = plan().target;
    assert!(reference.valid());
    for bad in [
        "projects/data/releases/3.json",
        "projects/toolbox/releases/2.json",
        "projects/data/version/r2.json",
        "projects/data/version/r3.json",
        "projects/toolbox/x/r2.json",
        "projects/data/../r2.json",
        "projects/data//r2.json",
    ] {
        reference.path = bad.into();
        assert!(!reference.valid());
    }
}

#[test]
fn rejects_inconsistent_archive_members_before_network() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plan();
    p.store.dir = dir.path().into();
    let name = "images-hd/0/a.webp";
    let files = serde_json::to_vec(&json!([{"path":name,"sha256":sha(b"data"),"size":4}])).unwrap();
    let sources = serde_json::to_vec(
        &json!([{"sha256":sha(b"data"),"sources":["https://invalid.test"],
        "archive":{"member":"0/b.webp","size":9,"sha256":sha(b"test")}}]),
    )
    .unwrap();
    let part = |raw: &[u8]| json!({"prefix":"","sha256":sha(raw),"size":raw.len()});
    p.release = serde_json::from_value(json!({
        "protocol":2,"kind":"release","project":"data","version":"data-8","revision":2,
        "groups":[{"id":"online-hd","indexes":[part(&files)]}],"sources":[part(&sources)]
    }))
    .unwrap();
    for (group, raw) in [("online-hd", files), ("sources", sources)] {
        cache::replace(
            &dir.path()
                .join(format!("distribution-v2-data-{group}-.json")),
            &raw,
        )
        .unwrap();
    }
    let result = tauri::async_runtime::block_on(p.image(
        "0/a.webp",
        &sha(b"data"),
        4,
        Distribution::new("test"),
    ));
    assert!(result.unwrap_err().contains("图片分片"));
}

#[test]
fn timed_out_truncated_and_corrupt_sources_never_supply_partial_content() {
    let log = Distribution::new("data_refresh");
    let mut calls = Vec::new();
    let run = |calls: &mut Vec<String>, urls: &[&str]| {
        tauri::async_runtime::block_on(download_with(
            urls.iter().map(|s| s.to_string()).collect(),
            4,
            &sha(b"data"),
            log,
            |url: String| {
                calls.push(url.clone());
                std::future::ready(match url.as_str() {
                    "timeout" => Err("分发请求超时".into()),
                    "short" => Ok(b"da".to_vec()),
                    "corrupt" => Ok(b"fake".to_vec()),
                    "ok" => Ok(b"data".to_vec()),
                    _ => panic!("unexpected extra attempt"),
                })
            },
        ))
    };
    assert_eq!(
        run(&mut calls, &["timeout", "short", "corrupt", "ok", "extra"]).unwrap(),
        b"data"
    );
    assert_eq!(calls, ["timeout", "short", "corrupt", "ok"]);
    assert!(run(&mut calls, &["short", "corrupt"]).is_err());
}
