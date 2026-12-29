use super::*;

#[test]
fn only_the_profile_http_cache_is_counted_as_cache() {
    let root = tempfile::tempdir().unwrap();
    let local = root.path().join("local");
    let roaming = root.path().join("roaming");
    let updates = root.path().join("updates");
    let planet = root.path().join("app.planet-data");
    let pictures = root.path().join("pictures");
    for (name, size) in [
        ("local/EBWebView/Default/Cache/Cache_Data/data_0", 7),
        ("local/EBWebView/Default/Code Cache/js/data_0", 14),
        ("app.planet-data/images/a.webp", 15),
        ("app.planet-data/data-6/data.zip", 23),
        ("app.planet-data/images.json", 2),
        ("local/EBWebView/Default/Local Storage/leveldb/Cache", 13),
        ("local/EBWebView/Default/CacheStorage/entry", 11),
        ("local/logs/toolbox-0.jsonl", 3),
        ("local/logs/incidents-0.jsonl", 5),
        ("local/logs/runtime-0.jsonl", 7),
        ("local/logs/runtime-1.jsonl", 11),
        ("roaming/records/journal.json", 5),
        ("roaming/records/daily.json", 4),
        ("roaming/Cache/unknown", 8),
        ("updates/backup-1/program.exe", 17),
        ("updates/worker.exe", 99),
        ("pictures/星布谷地-20261020-015532-222.png", 21),
        ("pictures/my.png", 50),
    ] {
        let path = root.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1; size]).unwrap();
    }
    let usage = measure(&local, &roaming, &updates, &planet, Some(&pictures));
    assert!(!usage.partial);
    assert_eq!((usage.cache, usage.records, usage.logs), (7, 9, 26));
    let json = serde_json::to_value(&usage).unwrap();
    assert_eq!(json["codeCache"], 14);
    assert_eq!(json["planetImages"], 15);
    assert_eq!(json["planetData"], 25);
    assert_eq!(
        (usage.other, usage.backups, usage.screenshots),
        (32, 17, 21)
    );
    assert_eq!(
        fs::read(roaming.join("records/journal.json")).unwrap(),
        [1; 5]
    );
}

#[test]
fn automatic_clear_only_counts_http_cache_and_includes_exact_threshold() {
    let root = tempfile::tempdir().unwrap();
    for dir in [CACHE, CODE_CACHE] {
        fs::create_dir_all(root.path().join(dir)).unwrap();
    }
    let code = root.path().join(CODE_CACHE).join("js");
    fs::File::create(&code)
        .unwrap()
        .set_len(AUTO_CACHE_BYTES)
        .unwrap();
    assert!(!should_clear(root.path(), true).unwrap());
    assert!(should_clear(root.path(), false).unwrap());
    let cache = root.path().join(CACHE);
    fs::File::create(cache.join("first"))
        .unwrap()
        .set_len(AUTO_CACHE_BYTES - 1)
        .unwrap();
    assert!(!should_clear(root.path(), true).unwrap());
    fs::write(cache.join("second"), [0]).unwrap();
    assert!(should_clear(root.path(), true).unwrap());
    assert_eq!(fs::metadata(code).unwrap().len(), AUTO_CACHE_BYTES);
}

#[test]
fn junctions_are_rejected_at_the_root_and_inside_cache() {
    let root = tempfile::tempdir().unwrap();
    let outside = root.path().join("outside");
    let cache = root.path().join(CACHE);
    let link = cache.join("junction");
    fs::create_dir_all(&cache).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"private").unwrap();
    assert!(std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", "junction", r"..\..\..\outside"])
        .current_dir(&cache)
        .output()
        .unwrap()
        .status
        .success());
    assert!(!scan(&cache, |_, _| panic!("followed junction")));
    assert_eq!(should_clear(root.path(), true), Err(UNSAFE_PATH));
    assert_eq!(should_clear(root.path(), false), Err(UNSAFE_PATH));
    assert!(!scan(&link, |_, _| panic!("followed root junction")));
    assert!(pin_chain(&link.join("nested")).is_err());
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"private");
}
