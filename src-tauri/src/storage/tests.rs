use super::*;

#[test]
fn only_the_profile_http_cache_is_counted_as_cache() {
    let root = tempfile::tempdir().unwrap();
    let local = root.path().join("local");
    let roaming = root.path().join("roaming");
    let updates = root.path().join("updates");
    let pictures = root.path().join("pictures");
    for (name, size) in [
        ("local/EBWebView/Default/Cache/Cache_Data/data_0", 7),
        ("local/EBWebView/Default/Local Storage/leveldb/Cache", 13),
        ("local/EBWebView/Default/CacheStorage/entry", 11),
        ("local/logs/toolbox-0.jsonl", 3),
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
    let usage = measure(&local, &roaming, &updates, Some(&pictures));
    assert!(!usage.partial);
    assert_eq!((usage.cache, usage.records, usage.logs), (7, 9, 3));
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
    assert!(!scan(&link, |_, _| panic!("followed root junction")));
    assert!(pin_chain(&link.join("nested")).is_err());
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"private");
}
