use super::*;
use std::fs;

const ENABLED: Experience = Experience {
    reel: true,
    catching: true,
    shell: true,
    vault: true,
    feeding: true,
    feed_interval_ms: None,
    unlock: true,
    dialogue: true,
    skip: true,
    gather: true,
};

#[test]
fn whitelist_upgrades_preserve_other_preferences_and_reject_malformed_lists() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("settings").join(FILE);
    update(root, |s| s.experience = ENABLED).unwrap();
    let mut legacy: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("whitelist");
    fs::write(&path, legacy.to_string()).unwrap();
    let old = read(root).unwrap().unwrap();
    assert!(old.experience.gather);
    assert_eq!(old.whitelist, GatherWhitelist::default());
    let list = GatherWhitelist {
        enabled: true,
        names: (0..256).map(|i| format!("访客名单测试{i}")).collect(),
    };
    update(root, |s| s.whitelist = list.clone()).unwrap();
    update(root, |s| s.cooking.rounds = 55).unwrap();
    update(root, |s| s.experience.gather = false).unwrap();
    let saved = read(root).unwrap().unwrap();
    assert_eq!(saved.whitelist, list);
    assert_eq!(saved.cooking.rounds, 55);
    assert!(!saved.experience.gather);
    for bad in [
        serde_json::json!([false, []]),
        serde_json::json!({"enabled":true,"names":["重复","重复"]}),
        serde_json::json!({"enabled":true,"names":[""]}),
    ] {
        legacy["whitelist"] = bad;
        fs::write(&path, legacy.to_string()).unwrap();
        assert!(read(root).is_err());
        assert!(update(root, |s| s.experience = ENABLED).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), legacy.to_string());
    }
}

#[test]
fn absent_settings_do_not_create_files_and_other_group_defaults_are_safe() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("roaming");
    assert_eq!(read(&root).unwrap(), None);
    assert!(!root.exists());
    update(&root, |s| s.experience = ENABLED).unwrap();
    let saved = read(&root).unwrap().unwrap();
    assert_eq!(saved.experience, ENABLED);
    assert_eq!(saved.cooking.rounds, 1);
    assert!(!saved.cooking.confirm_quality);
    assert!(!saved.cooking.continue_on_ingredient_change);
    assert!(!root.join("records").exists());
    assert_eq!(read(&temp.path().join("other")).unwrap(), None);
}

#[test]
fn both_groups_survive_concurrent_writes_and_roaming_backup() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("settings").join(FILE);
    for rounds in [0, 1, 2, 3, 4, 5, 6, 256, 999] {
        let cooking = Cooking {
            rounds,
            confirm_quality: rounds & 1 != 0,
            continue_on_ingredient_change: rounds & 2 != 0,
        };
        let experience = Experience {
            skip: rounds % 2 == 0,
            ..ENABLED
        };
        std::thread::scope(|scope| {
            scope.spawn(|| update(root, |s| s.experience = experience).unwrap());
            scope.spawn(|| update(root, |s| s.cooking = cooking).unwrap());
        });
        assert_eq!(
            read(root).unwrap(),
            Some(Settings {
                cooking,
                experience,
                whitelist: GatherWhitelist::default(),
            })
        );
    }
    let restored = root.join("backup/roaming");
    fs::create_dir_all(restored.join("settings")).unwrap();
    fs::copy(&file, restored.join("settings").join(FILE)).unwrap();
    assert_eq!(read(&restored).unwrap(), read(root).unwrap());
    let json: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["cooking"]["confirmQuality"], true);
    assert_eq!(json["cooking"]["continueOnIngredientChange"], true);
    assert_eq!(json["cooking"].as_object().unwrap().len(), 3);
    assert_eq!(json["experience"].as_object().unwrap().len(), 9);
}

#[test]
fn gathering_requires_explicit_opt_in_even_after_upgrade() {
    assert!(!Settings::default().experience.gather);
    let mut old = serde_json::to_value(ENABLED).unwrap();
    old.as_object_mut().unwrap().remove("gather");
    assert_eq!(
        serde_json::from_value::<Experience>(old).unwrap(),
        Experience {
            gather: false,
            ..ENABLED
        }
    );
}

#[test]
fn invalid_data_is_never_replaced_by_a_later_save() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    update(root, |s| s.experience = ENABLED).unwrap();
    let file = root.join("settings").join(FILE);
    let valid = fs::read_to_string(&file).unwrap();
    for invalid in [
        String::new(),
        "{".into(),
        "{}".into(),
        "x".repeat(LIMIT as usize + 1),
        valid.replace("\"version\":1", "\"version\":2"),
        valid.replace("\"rounds\":1", "\"rounds\":1000"),
        valid.replace("\"skip\":true", "\"skip\":1"),
        valid.replace("\"skip\":true", "\"skip\":true,\"skip\":false"),
        valid.replace("\"skip\":true", "\"skip\":true,\"newField\":true"),
        valid.replace("\"reel\":true,", ""),
        "[1,[true,true,true,true,true,true,true,true],[0,true,true]]".into(),
    ] {
        assert_ne!(valid, invalid);
        fs::write(&file, &invalid).unwrap();
        assert!(read(root).is_err());
        assert!(update(root, |s| s.cooking.rounds = 2).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
    }
}

#[test]
fn failed_atomic_replace_and_invalid_input_leave_previous_bytes_intact() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("settings").join(FILE);
    update(root, |s| s.cooking.rounds = 0).unwrap();
    assert_eq!(
        read(root).unwrap().unwrap().experience,
        Settings::default().experience
    );
    let previous = fs::read(&file).unwrap();
    assert!(update(root, |s| s.cooking.rounds = 1000).is_err());
    // FILE_SHARE_READ permits validation but denies replacing the live file.
    let lock = leaf(&file, FILE_GENERIC_READ, false).unwrap();
    assert!(read(root).is_ok());
    assert!(update(root, |s| s.experience = ENABLED).is_err());
    drop(lock);
    assert_eq!(fs::read(&file).unwrap(), previous);
    assert_eq!(fs::read_dir(root.join("settings")).unwrap().count(), 1);
    update(root, |s| s.experience = ENABLED).unwrap();
    assert_eq!(read(root).unwrap().unwrap().cooking.rounds, 0);
}

#[test]
fn reject_hard_links_and_directory_junctions() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    update(root, |s| s.experience = ENABLED).unwrap();
    let file = root.join("settings").join(FILE);
    let original = fs::read(&file).unwrap();
    let linked = root.join("linked");
    fs::create_dir_all(linked.join("settings")).unwrap();
    fs::hard_link(&file, linked.join("settings").join(FILE)).unwrap();
    assert!(read(&linked).is_err());
    assert!(update(&linked, |s| s.cooking.rounds = 3).is_err());
    let junction = root.join("junction");
    fs::create_dir(&junction).unwrap();
    assert!(std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", "settings", r"..\settings"])
        .current_dir(&junction)
        .output()
        .unwrap()
        .status
        .success());
    assert!(read(&junction).is_err());
    assert!(update(&junction, |s| s.cooking.rounds = 3).is_err());
    assert_eq!(fs::read(&file).unwrap(), original);
}

#[test]
fn legacy_feeding_interval_and_custom_value_round_trip() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    update(root, |s| s.experience = ENABLED).unwrap();
    assert_eq!(
        read(root).unwrap().unwrap().experience.feed_interval_ms,
        None
    );
    update(root, |s| s.experience.feed_interval_ms = Some(1450)).unwrap();
    update(root, |s| s.cooking.rounds = 2).unwrap();
    assert_eq!(
        read(root).unwrap().unwrap().experience,
        Experience {
            feed_interval_ms: Some(1450),
            ..ENABLED
        }
    );
}
