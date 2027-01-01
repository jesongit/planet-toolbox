use super::*;
use std::{fs, path::Path};
fn service(root: &Path) -> Service {
    Service::new(Some(root.to_owned()), Arc::default())
}
pub(super) fn read(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

#[test]
fn runtime_retries_and_recovery_are_visible_without_debug_or_private_data() {
    let dir = tempfile::tempdir().unwrap();
    let m = Metrics::default();
    let log = m.runtime.get_or_init(|| runtime::Log::start(Some(dir.path().to_owned())));
    let path = dir.path().join("logs/runtime-0.jsonl");
    m.record_journal(1, "enhanced_master_pending", 1);
    for id in 32..=43 {
        m.record_journal(id, "enhanced_poll", 0);
        m.record_journal(id, "enhanced_read_retry", 0);
        m.record_journal(id, "enhanced_access", 31);
        m.record_journal(id, "enhanced_notice_unchanged", 34);
    }
    m.record_journal(44, "enhanced_ready", 45);
    m.record_journal(45, "enhanced_access", 28);
    m.record_journal(46, "settings_personal", 0);
    m.record_journal(46, "enhanced_private_input", 1);
    m.record_journal(46, "badge_max", 2);
    m.record_journal_detail(46, "enhanced_preview", 3, Some(SyncCoverage {
        verified: 123, missing: 2, outside: 0, unresolved: 0,
    }));
    assert_eq!(m.drain(), json!({}));
    log.stop();
    assert!(!log.failed());
    assert!(!storage::marked(dir.path()).unwrap());
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    let rows = read(&path);
    let reasons = rows.iter().map(|r| r["reason"].as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(reasons, [
        "startup", "enhanced_master_pending", "enhanced_read_retry", "enhanced_access",
        "enhanced_read_retry", "enhanced_access", "enhanced_ready", "enhanced_access", "shutdown",
    ]);
    assert_eq!(rows[3]["run_id"], 32);
    assert_eq!(rows[3]["elapsed_ms"], 31);
    assert_eq!(rows[3]["count"], 1);
    assert_eq!(rows[5]["run_id"], 43);
    assert_eq!(rows[5]["count"], 11);
    assert_eq!(rows[7]["count"], 1);
    for row in rows {
        assert_eq!(row["version"], env!("CARGO_PKG_VERSION"));
        assert!(row["unix_ms"].as_u64().unwrap() > 0);
        if row["reason"] == "startup" {
            assert!(row["environment"]["windows"].is_array());
            assert!(row["environment"]["elevated"].is_boolean());
        } else {
            assert_eq!(row.as_object().unwrap().len(), 8);
        }
    }
}

#[test]
fn runtime_keeps_only_fixed_game_query_stages_and_separates_windows_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut svc = service(dir.path());
    let m = svc.metrics.clone();
    let log = m.runtime.get_or_init(|| runtime::Log::start(Some(dir.path().to_owned())));
    let query = || GameQuery::with_metrics(&m, "game_folder");
    query().failed("open_query", Some(5));
    query().failed("open_query", Some(87));
    m.record_capture(7, 0, Duration::from_millis(80), "complete", "save_failed");
    m.record_capture(8, 0, Duration::ZERO, "complete", "saved");
    assert_eq!(m.drain(), json!({}));
    assert!(svc.set(true).enabled);
    let path_check = query();
    path_check.failed("query_path", Some(122));
    query().failed("private path", Some(1));
    query().failed("image_mismatch", Some(5));
    query().failed("query_path", None);
    GameQuery::with_metrics(&m, "private path").failed("open_query", Some(5));
    m.record_journal(1, "enhanced_access", 27);
    assert!(!svc.set(false).enabled);
    log.stop();
    let rows = read(&dir.path().join("logs/runtime-0.jsonl"));
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[1]["win32"], 5);
    assert_eq!(rows[2]["win32"], 87);
    assert_eq!(rows[3]["reason"], "save_failed");
    assert_eq!(rows[4]["reason"], "query_path");
    assert_eq!(rows[4]["stage"], "game_folder");
    assert_eq!(rows[4]["run_id"], path_check.id);
    assert_eq!(rows[4]["win32"], 122);
    assert_eq!(rows[5]["reason"], "enhanced_access");
    assert!(rows[5].get("win32").is_none());
    let debug = read(&dir.path().join("logs/toolbox-0.jsonl"));
    let events = debug.iter().find_map(|r| r["actions"]["journal"]["events"].as_array()).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["win32"], 122);
    assert_eq!(events[0]["run_id"], path_check.id);
    assert_eq!(events[1]["reason"], "enhanced_access");
}

// Replay with the production writer, without touching the global service or its settings.
pub(crate) fn query_log(replay: impl FnOnce(GameQuery<'_>)) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let m = Metrics::default();
    let log = m.runtime.get_or_init(|| runtime::Log::start(Some(dir.path().to_owned())));
    replay(GameQuery::with_metrics(&m, "game_access"));
    log.stop();
    assert!(!log.failed());
    assert_eq!(m.drain(), json!({}));
    read(&dir.path().join("logs/runtime-0.jsonl"))
        .into_iter()
        .filter(|r| r["stage"] != "app")
        .collect()
}

#[test]
fn query_failure_survives_debug_progress_bursts_and_keeps_its_run_id() {
    let events = event_log("journal", |m| {
        let query = GameQuery::with_metrics(m, "game_access");
        query.failed("open_process", Some(5));
        for id in 1..=180 {
            m.record_journal(id, "enhanced_poll", 0);
        }
        query.failed("missing_parent", None);
    });
    assert_eq!(events[0]["reason"], "open_process");
    assert_eq!(events[0]["win32"], 5);
    let last = events.last().unwrap();
    assert_eq!(last["reason"], "missing_parent");
    assert!(last.get("win32").is_none());
    assert_eq!(events[0]["run_id"], last["run_id"]);
}

#[test]
fn game_access_preserves_the_first_error_and_counts_only_matching_retries() {
    let rows = query_log(|query| {
        let attempt = || GameQuery::with_metrics(query.metrics, "game_access");
        for _ in 0..12 {
            attempt().failed("open_process", Some(5));
        }
        attempt().failed("open_process", Some(87));
        attempt().failed("module_snapshot", Some(5));
        attempt().failed("image_mismatch", None);
    });
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0]["reason"], "open_process");
    assert_eq!(rows[0]["count"], 1);
    assert_eq!(rows[1]["win32"], 87);
    assert_eq!(rows[2]["reason"], "module_snapshot");
    assert_eq!(rows[3]["reason"], "image_mismatch");
    assert!(rows[3].get("win32").is_none());
    assert_eq!(rows[4]["count"], 11);
    assert_eq!(rows[4]["reason"], "open_process");
    assert_eq!(rows[4]["win32"], 5);
    assert_eq!(rows[4]["consecutive"], 12);
    assert_eq!(rows[4]["cause"], "access_denied");
    assert!(rows.iter().all(|r| r["stage"] == "game_access"
        && r["event"] == "failed" && r["run_id"].as_u64().unwrap() > 0));
}

#[test]
fn environment_reports_the_current_run_without_debug_and_does_not_capture_paths() {
    let root = tempfile::tempdir().unwrap();
    let m = Metrics::default();
    let log = m.runtime.get_or_init(|| runtime::Log::start(Some(root.path().into())));
    let report = || json!(diagnosis::inspect(&m));
    let image = std::env::current_exe().unwrap();
    let info = report();
    assert_eq!(info["state"], "no_sample");
    assert!(info["failure"].is_null() && info["gameVersion"].is_null());
    assert_eq!(info["windows"], json!(environment::windows_version()));
    assert_eq!(info["elevated"], json!(environment::elevated()));
    use sha2::{Digest, Sha256};
    let expected = format!("{:X}", Sha256::digest(fs::read(&image).unwrap()));
    assert_eq!(info["build"], &expected[..12]);

    // Only the fixture's version-resource numbers may reach the logs.
    let path = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
    let version = environment::file_version(&path).unwrap();
    for _ in 0..9 {
        let query = GameQuery::with_metrics(&m, "game_access");
        query.verified_image(123456789, &path);
        query.failed("module_snapshot", Some(5));
        m.record_journal(10, "enhanced_access", 22);
    }
    let denied = report();
    assert_eq!(denied["gameVersion"], json!(version));
    assert_eq!(denied["state"], "failed");
    assert_eq!(denied["failure"]["cause"], "access_denied");
    assert_eq!(denied["failure"]["step"], "module_snapshot");
    assert_eq!(denied["failure"]["win32"], 5);
    assert_eq!(denied["failure"]["consecutive"], 9);
    assert!(denied["failure"]["unixMs"].is_u64());
    assert_eq!(report(), denied);

    let next = GameQuery::with_metrics(&m, "game_access");
    next.verified_image(987654321, &root.path().join("private-path.exe"));
    next.failed("module_snapshot", Some(5));
    let unknown = report();
    assert!(unknown["gameVersion"].is_null());
    assert_eq!(unknown["failure"]["consecutive"], 1);
    m.record_journal(11, "enhanced_ready", 99);
    assert_eq!(report()["state"], "recovered");
    assert!(report()["failure"].is_null());
    m.record_journal(12, "enhanced_disabled", 1);
    assert_eq!(report()["state"], "disabled");
    assert_eq!(m.drain(), json!({}));
    log.stop();
    let rows = read(&root.path().join("logs/runtime-0.jsonl"));
    assert_eq!(rows.iter().filter(|r| r["reason"] == "game_version").count(), 1);
    assert!(rows.iter().any(|r| r["report"] == denied));
    assert!(rows.iter().any(|r| r["reason"] == "access_recovered"));
    assert!(rows.iter().any(|r| r["consecutive"] == 9 && r["count"] == 8
        && r["cause"] == "access_denied" && r["environment"]["gameVersion"] == json!(version)));
    for row in rows {
        let data = row.to_string();
        assert!(!data.contains("private-path") && !data.contains("cmd.exe") && !data.contains("System32"));
        assert!(row.get("path").is_none() && row.get("pid").is_none());
    }
}

#[test]
fn environment_debug_records_the_result_and_resets_on_new_evidence() {
    let events = event_log("journal", |m| {
        let attempt = || GameQuery::with_metrics(m, "game_access");
        let report = || json!(diagnosis::inspect(m));
        attempt().failed("open_process", Some(5));
        m.record_journal(1, "enhanced_qq_verified", 1);
        assert_eq!(report()["failure"]["consecutive"], 1);
        attempt().failed("open_process", Some(5));
        assert_eq!(report()["failure"]["consecutive"], 2);
        attempt().failed("open_process", Some(87));
        assert_eq!(report()["failure"]["cause"], "invalid_parameter");
        assert_eq!(report()["failure"]["consecutive"], 1);
        let _other = attempt();
        m.record_journal(2, "enhanced_missing", 1);
        assert_eq!(report()["failure"]["cause"], "game_missing");
        assert!(report()["failure"]["win32"].is_null());
        m.record_journal(3, "enhanced_master_pending", 1);
        assert_eq!(report()["state"], "no_sample");
        attempt().failed("module_snapshot", Some(24));
        assert_eq!(report()["failure"]["cause"], "snapshot_length");
        m.record_journal(4, "enhanced_watch_stable", 2);
        assert_eq!(report()["state"], "recovered");
        attempt().failed("query_path", Some(122));
        assert_eq!(report()["failure"]["cause"], "path_too_long");
        attempt().failed("process_times", Some(12345));
        assert_eq!(report()["failure"]["cause"], "system_error");
    });
    let checks: Vec<_> = events.iter().filter(|r| r["stage"] == "environment").collect();
    assert!(!checks.is_empty());
    for pair in checks.chunks_exact(2) {
        assert_eq!(pair[0]["event"], "start");
        assert_eq!(pair[1]["event"], "complete");
        assert_eq!(pair[0]["run_id"], pair[1]["run_id"]);
        assert!(pair[1]["report"]["build"].is_string());
    }
}

#[test]
fn open_logs_flushes_pending_errors_and_records_only_the_request_outcome() {
    // Hashing the unstripped test binary can exceed the bounded log flush timeout.
    // Exercise the directory request after startup diagnostics are ready.
    diagnosis::system();
    let dir = tempfile::tempdir().unwrap();
    let mut svc = service(dir.path());
    let m = svc.metrics.clone();
    let log = m.runtime.get_or_init(|| runtime::Log::start(Some(dir.path().to_owned())));
    let path = dir.path().join("logs/runtime-0.jsonl");
    m.record_journal(1, "enhanced_world", 10);
    m.record_journal(2, "enhanced_identity_fallback", 11);
    m.record_journal(3, "enhanced_world", 12);
    assert!(open_logs(&m, || {
        let rows = read(&path);
        assert_eq!(rows.last().unwrap()["reason"], "logs_open");
        assert_eq!(rows[3]["run_id"], 3);
        Err("private path")
    }).is_err());
    assert!(svc.set(true).enabled);
    assert!(open_logs(&m, || Ok(())).is_ok());
    assert!(open_logs(&m, || Err("private path")).is_err());
    assert!(!svc.set(false).enabled);
    m.record_journal(12, "account_read_failed", 100);
    log.stop();
    let rows = read(&path);
    assert_eq!(rows[5]["reason"], "logs_open_failed");
    assert_eq!(rows[7]["reason"], "logs_requested");
    assert_eq!(rows[10]["reason"], "account_read_failed");
    assert!(!fs::read_to_string(&path).unwrap().contains("private"));
    let debug = read(&dir.path().join("logs/toolbox-0.jsonl"));
    let events = debug.iter().find_map(|r| r["actions"]["journal"]["events"].as_array()).unwrap();
    assert_eq!(events.len(), 4);
    assert_eq!(events[0]["run_id"], events[1]["run_id"]);
    assert_eq!(events[1]["reason"], "logs_requested");
    assert_eq!(events[3]["reason"], "logs_open_failed");
    assert!(!format!("{debug:?}").contains("private"));
}

#[test]
fn unavailable_runtime_storage_does_not_block_debug_or_directory_requests() {
    diagnosis::system();
    let dir = tempfile::tempdir().unwrap();
    let mut svc = service(dir.path());
    let bad_path = dir.path().join("not-a-directory");
    fs::write(&bad_path, "keep").unwrap();
    let m = svc.metrics.clone();
    let log = m.runtime.get_or_init(|| runtime::Log::start(Some(bad_path.clone())));
    log.flush();
    assert!(log.failed());
    assert!(svc.set(true).enabled);
    assert!(open_logs(&svc.metrics, || Ok(())).is_ok());
    assert!(!svc.set(false).enabled);
    log.stop();
    assert_eq!(fs::read_to_string(&bad_path).unwrap(), "keep");
}

pub(crate) fn reel_log(replay: impl FnOnce(ReelRun<'_>)) -> Vec<Value> {
    event_log("reel", |m| replay(ReelRun::with_metrics(m)))
}

pub(crate) fn shop_log(replay: impl FnOnce(ShopRun<'_>)) -> Vec<Value> {
    event_log("shop_buy", |m| replay(ShopRun::with_metrics(m)))
}

fn event_log(feature: &str, replay: impl FnOnce(&Metrics)) -> Vec<Value> {
    let temp = tempfile::tempdir().unwrap();
    let mut service = service(temp.path());
    assert!(service.set(true).enabled);
    replay(&service.metrics);
    assert!(!service.set(false).enabled);
    let mut events = Vec::new();
    for record in read(&temp.path().join("logs/toolbox-0.jsonl")) {
        if let Some(rows) = record["actions"][feature]["events"].as_array() {
            events.extend_from_slice(rows);
        }
    }
    events
}

#[test]
fn alt_w_log_keeps_outcomes_and_stop_reasons_without_recognized_text() {
    let disabled = Metrics::default();
    disabled.record_capture(1, 1, Duration::ZERO, "start", "double_press");
    assert_eq!(disabled.drain(), json!({}));
    let events = event_log("alt_w", |m| {
        let mut step = 0;
        let mut record = |id, event, reason| {
            step += 1;
            m.record_capture(
                id,
                step,
                Duration::from_millis(step as u64 * 100),
                event,
                reason,
            )
        };
        record(1, "route", "single_press");
        record(1, "start", "double_press");
        record(1, "result", crate::codex::outcome_code("saved"));
        record(1, "blocked", "alt_s");
        record(1, "result", crate::codex::outcome_code("private-field"));
        record(1, "stop", "manual_stop");
        record(2, "rejected", "automation_busy");
        record(3, "stop", "focus_lost");
        record(4, "stop", "result_timeout");
        for outcome in ["mixed", "cleared", "proficiency_mixed", "shop_common"] {
            record(5, "result", crate::codex::outcome_code(outcome));
        }
    });
    assert_eq!(events.len(), 13);
    assert_eq!(events[2]["reason"], "saved");
    assert_eq!(events[4]["reason"], "unknown");
    assert_eq!(events[5]["run_id"], events[0]["run_id"]);
    assert_eq!(events[5]["elapsed_ms"], 600);
    assert_eq!(events[5]["reason"], "manual_stop");
    assert_eq!(events[6]["reason"], "automation_busy");
    assert_eq!(events[7]["reason"], "focus_lost");
    assert_eq!(events[8]["reason"], "result_timeout");
    assert_eq!(events[9]["reason"], "mixed");
    assert_eq!(events[10]["reason"], "cleared");
    assert_eq!(events[11]["reason"], "proficiency_mixed");
    assert_eq!(events[12]["reason"], "shop_common");
    assert!(!json!(events).to_string().contains("private-field"));
}

#[test]
fn capture_flow_reports_stalls_and_recovery_without_debug() {
    let dir = tempfile::tempdir().unwrap();
    let m = Metrics::default();
    let log = m.runtime.get_or_init(|| runtime::Log::start(Some(dir.path().to_owned())));
    let record = |id, event, reason| {
        m.record_capture_step("alt_w", id, 1, event, reason, Duration::from_millis(1250))
    };
    record(1, "start", "capture");
    record(1, "complete", "frame_ready");
    record(2, "rejected", "busy");
    for id in 3..=5 {
        record(id, "timeout", "wgc_init");
    }
    record(5, "recovered", "wgc_init");
    record(6, "timeout", "wgc_init");
    record(7, "failed", "readback");
    m.record_capture_step("wgc", 8, 0, "stalled", "session_close", Duration::from_secs(5));
    assert_eq!(m.drain(), json!({}));
    log.stop();
    let rows = read(&dir.path().join("logs/runtime-0.jsonl"));
    let records: Vec<_> = rows.iter().filter(|row| row["stage"] != "app").collect();
    assert_eq!(records.len(), 6);
    assert_eq!(records[0]["stage"], "alt_w");
    assert_eq!(records[0]["event"], "timeout");
    assert_eq!(records[0]["run_id"], 3);
    assert_eq!(records[0]["elapsed_ms"], 1250);
    assert_eq!(records[1]["run_id"], 5);
    assert_eq!(records[1]["count"], 2);
    assert_eq!(records[2]["event"], "recovered");
    assert_eq!(records[3]["run_id"], 6);
    assert_eq!(records[4]["event"], "failed");
    assert_eq!(records[5]["stage"], "wgc");
    assert_eq!(records[5]["event"], "stalled");
    assert_eq!(records[5]["reason"], "session_close");
    assert!(!dir.path().join("logs/toolbox-0.jsonl").exists());
}

#[test]
fn capture_flow_preserves_failures_without_crowding_out_alt_w() {
    let dir = tempfile::tempdir().unwrap();
    let mut svc = service(dir.path());
    assert!(svc.set(true).enabled);
    let m = &svc.metrics;
    m.record_capture(11, 2, Duration::ZERO, "route", "single_press");
    m.record_capture_step("alt_w", 11, 2, "timeout", "wgc_init", Duration::from_secs(2));
    for id in 1..=140 {
        m.record_capture_step("tray", id, 0, "complete", "show", Duration::ZERO);
    }
    m.record_capture_step("wgc", 23, 0, "stalled", "session_close", Duration::from_secs(5));
    assert!(!svc.set(false).enabled);
    let rows = read(&dir.path().join("logs/toolbox-0.jsonl"));
    let actions = &rows.last().unwrap()["actions"];
    assert_eq!(actions["alt_w"]["events"].as_array().unwrap().len(), 1);
    let flow = &actions["capture_flow"]["events"];
    assert_eq!(flow.as_array().unwrap().len(), 128);
    assert_eq!(flow[0]["source"], "alt_w");
    assert_eq!(flow[0]["run_id"], 11);
    assert_eq!(flow[0]["round"], 2);
    assert_eq!(flow[0]["elapsed_ms"], 2000);
    assert_eq!(flow[0]["event"], "timeout");
    assert_eq!(flow[0]["reason"], "wgc_init");
    assert!(flow[0]["unix_ms"].as_u64().unwrap() > 0);
    assert_eq!(flow[0].as_object().unwrap().len(), 7);
    assert_eq!(flow[127]["event"], "stalled");
    let incidents = read(&dir.path().join("logs/incidents-0.jsonl"));
    assert_eq!(&incidents[0]["actions"]["capture_flow"]["events"], flow);
    assert!(incidents[0]["actions"].get("alt_w").is_none());
    assert_eq!(svc.metrics.drain(), json!({}));
}

#[test]
fn enhanced_preview_records_only_aggregate_coverage() {
    let replay = |m: &Metrics| {
        for action in ["enhanced_preview", "enhanced_saved"] {
            let coverage = SyncCoverage { verified: 12, outside: 4, missing: 2, unresolved: 1 };
            m.record_journal_detail(3, action, 24, Some(coverage));
        }
    };
    let disabled = Metrics::default();
    replay(&disabled);
    assert_eq!(disabled.drain(), json!({}));
    let events = event_log("journal", replay);
    assert_eq!(events[0]["coverage"],json!({"verified":12,"outside":4,"missing":2,"unresolved":1}));
    assert!(events[1].get("coverage").is_none());
}

#[test]
fn journal_site_needs_and_help_record_outcomes_without_payloads() {
    let replay = |m: &Metrics| {
        for stage in [
            "site_start", "site_open", "site_requested", "site_stale", "site_browser",
            "need_gold", "need_preview", "need_cancelled", "need_purple", "need_post",
            "need_saved", "need_unbound", "need_timeout", "help_post", "help_sent",
            "help_unmatched", "help_suppressed", "help_failed", "help_stale",
            "need_binding", "need_all", "need_subset", "need_existing", "need_sent",
            "need_failed", "need_unknown_delivery", "site_zSECRET", "need_001234567", "help_三色锦鲤",
        ] {
            m.record_journal(88, &format!("enhanced_{stage}"), 50);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 26);
    assert!(rows.iter().all(|r| r["run_id"] == 88 && r["elapsed_ms"] == 50));
    assert_eq!(rows[2]["stage"], "journal_site");
    assert_eq!(rows[3]["event"], "stop");
    assert_eq!(rows[4]["event"], "failed");
    assert_eq!(rows[7]["event"], "stop");
    assert_eq!(rows[10]["stage"], "creature_need");
    assert_eq!(rows[12]["event"], "failed");
    assert_eq!(rows[14]["stage"], "creature_help");
    assert_eq!(rows[14]["event"], "complete");
    assert_eq!(rows[17]["event"], "failed");
    assert_eq!(rows[19]["event"], "applied");
    assert_eq!(rows[22]["event"], "complete");
    assert_eq!(rows[23]["stage"], "creature_need_group");
    assert_eq!(rows[23]["event"], "complete");
    assert_eq!(rows[24]["event"], "failed");
    assert_eq!(rows[25]["reason"], "enhanced_need_unknown_delivery");
}

#[test]
fn creature_help_scan_and_rejections_are_separate_from_tracking() {
    let cases = [
        ("enhanced_help_scan", "start"),
        ("enhanced_help_prepare", "start"),
        ("enhanced_help_post", "applied"),
        ("enhanced_help_skip_self_on", "complete"),
        ("enhanced_help_skip_self_off", "complete"),
        ("enhanced_help_self_skipped", "complete"),
        ("enhanced_help_disabled", "stop"),
        ("enhanced_help_owner_missing", "stop"),
        ("enhanced_help_scan_failed", "failed"),
        ("enhanced_help_cancelled", "stop"),
        ("enhanced_help_storage", "failed"),
        ("enhanced_help_server_denied", "failed"),
    ];
    let replay = |m: &Metrics| {
        for (action, _) in cases {
            m.record_journal(45, action, 35);
        }
        m.record_journal(45, "enhanced_help_scan_001234567", 36);
        m.record_journal(45, "enhanced_help_owner_房主昵称", 37);
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), cases.len());
    for (row, (action, event)) in rows.iter().zip(cases) {
        assert_eq!(row["stage"], "creature_help");
        assert_eq!(row["reason"], action);
        assert_eq!(row["event"], event);
        assert_eq!(row["run_id"], 45);
        assert_eq!(row["elapsed_ms"], 35);
        assert!(row["unix_ms"].as_u64().unwrap() > 0);
        assert_eq!(row.as_object().unwrap().len(), 6);
    }
}

#[test]
fn enhanced_trace_only_includes_known_stages() {
    let replay = |m: &Metrics| {
        for stage in ["prompt","cancelled","sync","preview","confirm","saved","poll","shop","timeout","private",
            "notice_progress","notice_result","notice_failed","notice_unchanged","notice_world","notice_deferred","notice_private",
            "world_post","crops","received","consignments","invalid","sold","unavailable",
            "read_start","watch_stable","read_switch","read_timer","read_retry","read_manual"] {
            m.record_journal(12, &format!("enhanced_{stage}"), 20);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(),json!({}));
    let events = event_log("journal",replay);
    assert_eq!(events.len(),28);
    assert_eq!(events[23]["reason"], "enhanced_watch_stable");
    assert_eq!(events[24]["reason"], "enhanced_read_switch");
    assert_eq!(events[25]["reason"], "enhanced_read_timer");
    assert_eq!(events[15]["reason"], "enhanced_world_post");
    assert_eq!(events[17]["reason"], "enhanced_received");
    assert_eq!(events[21]["reason"], "enhanced_unavailable");
    assert_eq!(events[21]["event"], "stop");
    assert_eq!(events[9]["stage"], "enhanced_notice");
    assert_eq!(events[11]["reason"], "enhanced_notice_failed");
    assert_eq!(events[14]["reason"], "enhanced_notice_deferred");
    assert!(!json!(events).to_string().contains("private"));
    assert_eq!(events[8]["reason"],"enhanced_timeout");
    assert_eq!(events[8]["run_id"],12);
    assert_eq!(events[8]["event"],"stop");
}

#[test]
fn shop_filter_logs_only_fixed_outcomes() {
    let rows = event_log("journal", |m| {
        for action in ["enhanced_shop_filtered", "enhanced_shop_common", "enhanced_shop_肉"] {
            m.record_journal(8, action, 20);
        }
    });
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["reason"], "enhanced_shop_filtered");
    assert_eq!(rows[1]["reason"], "enhanced_shop_common");
}

#[test]
fn unlock_reports_evidence_without_item_identity() {
    let replay = |m: &Metrics| {
        for tag in ["unresolved", "wait_pair", "saved", "existing", "failed", "expired", "物品名"] {
            m.record_journal(41, &format!("unlock_{tag}"), 9);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["reason"], "unlock_unresolved");
    assert_eq!(rows[1]["reason"], "unlock_wait_pair");
    assert_eq!(rows[2]["event"], "complete");
    assert_eq!(rows[4]["event"], "failed");
    assert_eq!(rows[5]["event"], "stop");
    assert!(rows.iter().all(|row| row["stage"] == "unlock" && row["run_id"] == 41));
}

#[test]
fn fruit_trace_limits_output_to_operation_and_fixed_reasons() {
    let replay = |m: &Metrics| {
        for action in ["refresh","wait","field","loaded","sync","bag","synced","journal",
            "select","saved","cancelled","wait_timeout","failed","storage","plan","rules","field_stock","rotation","dye","hold","empty","level","planting",
            "tree","visit","tree_read","tree_missing","level_read","level_missing","shop_seeds","field_count","bag_missing","plots_missing","level_page","need_levels","cached","background","skipped","levels_saved","harvest",
            "auto_on","auto_sync","unchanged","auto_off","123456789","果王名"] {
            m.record_journal(37, &format!("enhanced_fruit_{action}"), 45);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 44);
    assert_eq!(rows[40]["event"], "applied");
    assert_eq!(rows[41]["reason"], "enhanced_fruit_auto_sync");
    assert_eq!(rows[41]["event"], "start");
    assert_eq!(rows[42]["event"], "complete");
    assert_eq!(rows[43]["event"], "applied");
    assert_eq!(rows[39]["reason"], "enhanced_fruit_harvest");
    assert_eq!(rows[39]["event"], "applied");
    assert_eq!(rows[38]["reason"], "enhanced_fruit_levels_saved");
    assert_eq!(rows[35]["event"], "start");
    assert_eq!(rows[36]["event"], "complete");
    assert_eq!(rows[37]["event"], "stop");
    assert_eq!(rows[33]["reason"], "enhanced_fruit_level_page");
    assert_eq!(rows[34]["reason"], "enhanced_fruit_need_levels");
    assert_eq!(rows[34]["event"], "stop");
    assert_eq!(rows[16]["reason"], "enhanced_fruit_field_stock");
    assert_eq!(rows[29]["reason"], "enhanced_fruit_shop_seeds");
    assert!(rows[22..34].iter().all(|row| row["event"]=="applied"));
    assert_eq!(rows[22]["reason"], "enhanced_fruit_planting");
    assert_eq!(rows[14]["event"], "start");
    assert_eq!(rows[18]["event"], "applied");
    assert_eq!(rows[20]["event"], "stop");
    assert!(rows.iter().all(|r| r["stage"] == "fruit" && r["run_id"] == 37 && r["elapsed_ms"] == 45));
    assert_eq!(rows[3]["event"], "complete");
    assert_eq!(rows[10]["event"], "stop");
    assert_eq!(rows[12]["event"], "failed");
    assert!(!json!(rows).to_string().contains("果王名"));
}

#[test]
fn inventory_trace_is_opt_in_and_only_keeps_fixed_steps() {
    let replay = |m: &Metrics| {
        for action in ["open", "wait", "resumed", "read", "unlabeled", "loaded", "refresh",
            "cancelled", "wait_timeout", "failed", "123456789", "物品名"] {
            m.record_journal(36, &format!("enhanced_inventory_{action}"), 72);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 10);
    assert!(rows.iter().all(|r| r["stage"] == "inventory" && r["run_id"] == 36 && r["elapsed_ms"] == 72));
    assert_eq!(rows[5]["event"], "complete");
    assert_eq!(rows[7]["event"], "stop");
    assert_eq!(rows[9]["event"], "failed");
    assert!(!json!(rows).to_string().contains("物品名"));
}

#[test]
fn upload_history_and_sync_wait_are_opt_in_and_exclude_details() {
    let replay = |m: &Metrics| {
        for action in [
            "history_open", "history_empty", "history_saved", "history_loaded",
            "history_read_failed", "history_write_failed", "history_001234567", "history_水稻",
            "sync_wait", "sync_resumed", "sync_wait_timeout", "sync_wait_private",
            "market_wait", "market_resumed", "market_wait_timeout",
            "history_owner_uid", "history_owner_code", "history_owner_missing",
            "history_owner_123456789", "history_owner_ABCD1234", "history_owner_昵称",
        ] {
            m.record_journal(35, &format!("enhanced_{action}"), 60);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 15);
    assert!(rows.iter().all(|r| r["run_id"] == 35 && r["elapsed_ms"] == 60));
    assert!(rows[12..].iter().all(|r| r["stage"] == "upload_history" && r["event"] == "applied"));
    assert_eq!(rows[12]["reason"], "enhanced_history_owner_uid");
    assert_eq!(rows[13]["reason"], "enhanced_history_owner_code");
    assert_eq!(rows[14]["reason"], "enhanced_history_owner_missing");
    assert!(rows[..6].iter().all(|r| r["stage"] == "upload_history"));
    assert_eq!(rows[0]["event"], "start");
    assert_eq!(rows[1]["event"], "complete");
    assert_eq!(rows[2]["reason"], "enhanced_history_saved");
    assert_eq!(rows[3]["reason"], "enhanced_history_loaded");
    assert_eq!(rows[4]["event"], "failed");
    assert_eq!(rows[5]["event"], "failed");
    assert_eq!(rows[6]["reason"], "enhanced_sync_wait");
    assert_eq!(rows[7]["reason"], "enhanced_sync_resumed");
    assert_eq!(rows[8]["event"], "stop");
    assert_eq!(rows[9]["reason"], "enhanced_market_wait");
    assert_eq!(rows[10]["reason"], "enhanced_market_resumed");
    assert_eq!(rows[11]["event"], "stop");
    let data = json!(rows).to_string();
    for detail in ["001234567", "水稻", "private", "123456789", "ABCD1234", "昵称"] {
        assert!(!data.contains(detail));
    }
}

#[test]
fn account_switch_logs_are_opt_in_and_exclude_identifiers() {
    let replay = |m: &Metrics| {
        for action in ["account_load", "account_migrated", "account_saved_uid", "account_player",
            "account_loaded", "account_unbound", "account_pending", "account_stale", "account_blocked",
            "account_daily", "account_reminder", "account_saved", "account_read_failed",
            "account_write_failed", "account_schedule_failed", "account_game_missing", "account_001234567", "account_user_secret"] {
            m.record_journal(99, action, 14);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 16);
    assert_eq!(rows[15]["reason"], "account_game_missing");
    assert!(rows.iter().all(|r| r["stage"] == "account" && r["run_id"] == 99));
    assert_eq!(rows[4]["event"], "complete");
    assert_eq!(rows[7]["event"], "stop");
    assert_eq!(rows[13]["event"], "failed");
    assert!(!json!(rows).to_string().contains("001234567"));
}

#[test]
fn master_preference_log_never_includes_account_or_storage_values() {
    let replay = |m: &Metrics| {
        for reason in [
            "load", "off", "enable", "saved", "disable", "read_failed", "write_failed",
            "restore", "restored", "pending", "switch", "player",
            "001234567", "key_xingjian.toolbox",
        ] {
            m.record_journal(91, &format!("enhanced_master_{reason}"), 12);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 12);
    assert!(rows.iter().all(|r| r["stage"] == "enhanced_master" && r["run_id"] == 91));
    assert_eq!(rows[3]["event"], "applied");
    assert_eq!(rows[5]["event"], "failed");
    assert_eq!(rows[6]["event"], "failed");
    assert_eq!(rows[8]["event"], "complete");
    assert_eq!(rows[10]["event"], "start");
    assert_eq!(rows[11]["reason"], "enhanced_master_player");
    assert_eq!(rows[11]["event"], "applied");
    let stops = event_log("journal", |m| {
        m.record_journal(92, "enhanced_account_changed", 1);
        m.record_journal(93, "enhanced_journal_mismatch", 2);
    });
    assert_eq!(stops.len(), 2);
    assert!(stops.iter().all(|r| r["event"] == "stop"));
    let fallback = event_log("journal", |m| {
        m.record_journal(94, "enhanced_qq_fallback", 1);
        m.record_journal(95, "enhanced_grant_recheck", 2);
        m.record_journal(95, "enhanced_grant_fallback", 3);
        m.record_journal(95, "enhanced_grant_fallback_001234567", 4);
    });
    assert_eq!(fallback.len(), 3);
    assert_eq!(fallback[0]["stage"], "qq");
    assert_eq!(fallback[1]["event"], "start");
    assert_eq!(fallback[2]["event"], "applied");
}

#[test]
fn tracking_access_only_records_fixed_decisions() {
    let replay = |m: &Metrics| {
        for (i, result) in ["allowed", "denied", "expired", "unbound", "boundary", "timeout", "network", "failed"]
            .into_iter().enumerate()
        {
            let event = ["start", "enable", "daily", "retry"][i % 4];
            for reason in [event, result, "uid_001234567", "device_SECRET", "until_1234"] {
                m.record_journal(100 + i as u64, &format!("enhanced_grant_{reason}"), 15);
            }
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 16);
    assert_eq!(rows[2]["reason"], "enhanced_grant_enable");
    for (i, pair) in rows.chunks_exact(2).enumerate() {
        assert!(pair.iter().all(|r| r["stage"] == "tracking_access" && r["run_id"] == 100 + i as u64));
        assert_eq!(pair[0]["event"], "start");
        assert_eq!(pair[1]["event"], if i == 0 { "complete" } else { "stop" });
    }
}

#[test]
fn panel_recovery_records_only_status_and_retry_timing() {
    let replay = |m: &Metrics| {
        for (i, action) in ["panel_hold", "track_deferred", "panel_recovered",
            "track_resumed", "panel_hold", "panel_stale", "panel_hold_001234567",
            "track_resumed_PRIVATE"].iter().enumerate() {
            m.record_journal(86, &format!("enhanced_{action}"), (i*500) as u64);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 6);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["run_id"], 86);
        assert_eq!(row["elapsed_ms"], i*500);
        assert_eq!(row["stage"], if i == 1 || i == 3 { "tracking" } else { "local_panel" });
        assert_eq!(row["event"], if i == 5 { "stop" } else { "applied" });
    }
}

#[test]
fn panel_key_keeps_only_fixed_outcomes() {
    let replay = |m: &Metrics| {
        for reason in ["ready", "pressed", "released", "conflict", "failed", "ignored", "busy",
            "background", "blocked", "rejected", "session_PRIVATE"] {
            m.record_journal(87, &format!("enhanced_panel_hotkey_{reason}"), 12);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 10);
    assert!(rows.iter().all(|r| r["stage"] == "local_panel" && r["run_id"] == 87));
    assert_eq!(rows[0]["event"], "complete");
    assert_eq!(rows[1]["event"], "start");
    assert_eq!(rows[2]["event"], "complete");
    assert!(rows[3..].iter().all(|r| r["event"] == "stop"));
}

#[test]
fn local_panel_only_records_fixed_decisions() {
    let replay = |m: &Metrics| {
        for reason in ["opening", "opened", "waiting", "ready", "lookup", "unavailable",
            "resolved", "copy", "copy_failed", "closed", "creature_copy", "timeout", "rejected", "failed",
            "creature_invalid", "creature_copy_failed", "creature_copy_PRIVATE",
            "uid_001234567", "name_PRIVATE", "code_TEST0001", "copy_SECRET"] {
            m.record_journal(85, &format!("enhanced_panel_{reason}"), 8);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 16);
    assert!(rows.iter().all(|r| r["stage"] == "local_panel" && r["run_id"] == 85));
    assert_eq!(rows[0]["event"], "start");
    assert_eq!(rows[3]["event"], "applied");
    assert_eq!(rows[9]["event"], "complete");
    assert_eq!(rows[10]["event"], "complete");
    assert!(rows[11..].iter().all(|r| r["event"] == "stop"));
}

#[test]
fn visit_sync_and_tracking_record_only_fixed_event_names() {
    let replay = |m: &Metrics| {
        for reason in ["sync_home", "sync_visit", "track_gold_on", "track_gold_hit",
            "track_skip_self_on", "track_owner_uid", "track_gold_off", "track_owner_missing",
            "track_owner_code", "world_relay", "track_owner_001234567", "track_owner_Nickname", "sync_visit_PRIVATE1",
            "track_banner_set", "track_self_skipped", "track_banner_clear", "track_banner_failed",
            "track_skip_self_off", "track_banner_PRIVATE", "track_owner_named", "track_skipped"] {
            m.record_journal(84, &format!("enhanced_{reason}"), 6);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let events = event_log("journal", replay);
    assert_eq!(events.len(), 16);
    assert_eq!(events[1]["stage"], "enhanced");
    assert_eq!(events[3]["reason"], "enhanced_track_gold_hit");
    assert_eq!(events[4]["stage"], "tracking");
    assert_eq!(events[7]["event"], "stop");
    assert_eq!(events[8]["reason"], "enhanced_track_owner_code");
    assert_eq!(events[9]["reason"], "enhanced_world_relay");
    assert_eq!(events[10]["event"], "applied");
    assert_eq!(events[11]["event"], "complete");
    assert_eq!(events[12]["reason"], "enhanced_track_banner_clear");
    assert_eq!(events[13]["event"], "stop");
    assert_eq!(events[14]["reason"], "enhanced_track_skip_self_off");
    assert_eq!(events[15]["reason"], "enhanced_track_skipped");
    assert_eq!(events[15]["event"], "complete");
    assert!(events.iter().all(|event| event["run_id"] == 84));
}

#[test]
fn hybrid_search_records_only_fixed_outcomes() {
    let replay = |m: &Metrics| {
        m.record_journal(88, "hybrids_search", 16);
        m.record_journal(88, "hybrids_search_PRIVATE", 17);
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 1);
    assert!(rows[0]["unix_ms"].is_u64());
    assert_eq!(rows[0], json!({"run_id":88, "stage":"browse", "event":"complete",
        "reason":"hybrids_search", "elapsed_ms":16, "unix_ms":rows[0]["unix_ms"]}));
}

#[test]
fn collection_feedback_has_no_ids_or_scores() {
    let replay = |m: &Metrics| {
        for stage in ["score_verified", "score_missing", "groups_verified", "groups_missing",
            "qq_extras", "qq_marks_only", "qq_outdated_bot", "score_12345", "qq_titles_12345",
            "scope_verified", "scope_missing"] {
            m.record_journal(68, &format!("enhanced_{stage}"), 12);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[0]["stage"], "enhanced");
    assert_eq!(rows[4]["stage"], "qq");
    assert_eq!(rows[6]["event"], "stop");
    assert_eq!(rows[8]["reason"], "enhanced_scope_missing");
    assert!(!json!(rows).to_string().contains("12345"));
}

#[test]
fn tracking_and_binding_log_only_fixed_outcomes() {
    let replay = |m: &Metrics| {
        for stage in ["qq_verify","qq_offline","qq_sync_post","qq_conflict","qq_invalid_binding",
            "track_scan","track_alert","track_sent","track_off","track_map_changed","track_individual_seen",
            "track_individual_seen_41001","track_001234567","qq_device"] {
            m.record_journal(52, &format!("enhanced_{stage}"), 5);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 11);
    assert_eq!(rows[3]["event"], "stop");
    assert_eq!(rows[4]["reason"], "enhanced_qq_invalid_binding");
    assert_eq!(rows[5]["stage"], "tracking");
    assert_eq!(rows[7]["event"], "complete");
    assert_eq!(rows[9]["reason"], "enhanced_track_map_changed");
    assert_eq!(rows[10]["reason"], "enhanced_track_individual_seen");
    assert_eq!(rows[10]["event"], "complete");
    assert!(!json!(rows).to_string().contains("41001"));
}

#[test]
fn qq_journal_separates_issuance_confirmation_and_notification_without_private_fields() {
    let replay = |m: &Metrics| {
        for (run, steps) in [
            (31, "prompt encode bind_post issued copied user_confirmed"),
            (32, "toggle on"),
            (33, "due notify_post sent"),
            (34, "due notify_post send_timeout"),
            (35, "prompt cancelled"),
            (36, "prompt uid"),
            (37, "prompt encode bind_post rate_limited"),
            (38, "due notify_post recipient_unavailable"),
            (39, "prompt encode bind_post issued expired"),
        ] {
            for (index, step) in steps.split_whitespace().enumerate() {
                m.record_journal(run, &format!("enhanced_qq_{step}"), index as u64 * 5);
            }
        }
        for extra in ["001234567", "0042", "/xgbd", "token", "sent_private"] {
            m.record_journal(40, &format!("enhanced_qq_{extra}"), 10);
        }
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("journal", replay);
    assert_eq!(rows.len(), 30);
    assert!(rows.iter().all(|r| r["stage"] == "qq" && r["run_id"] != 40
        && r.as_object().unwrap().len() == 6));
    assert_eq!(rows[3]["event"], "applied");
    assert_eq!(rows[5]["event"], "complete");
    assert_eq!(rows[5]["elapsed_ms"], 25);
    assert_eq!(rows[10]["reason"], "enhanced_qq_sent");
    assert_eq!(rows[13]["event"], "stop");
    assert_eq!(rows[13]["reason"], "enhanced_qq_send_timeout");
    assert_eq!(rows[15]["reason"], "enhanced_qq_cancelled");
    assert_eq!(rows[24]["reason"], "enhanced_qq_recipient_unavailable");
    assert_eq!(rows.last().unwrap()["reason"], "enhanced_qq_expired");
}

#[test]
fn journal_logs_only_known_actions_when_enabled() {
    let events = event_log("journal", |m| {
        m.record_journal(1, "radiant_filter", 0);
        for action in [
            "preview", "all", "daily", "reminder", "schedule", "journal", "saved",
        ] {
            m.record_journal(2, action, 17);
        }
        m.record_journal(3, "cancelled", 1);
        m.record_journal(4, "journal_failed", 23);
        m.record_journal(4, "restored", 35);
        m.record_journal(5, "unknown-private-field", 0);
        m.record_journal(6, "hybrids_open", 0);
        m.record_journal(6, "hybrids_filter", 10);
        m.record_journal(7, "hybrids_empty", 0);
    });
    assert_eq!(events.len(), 14);
    assert_eq!(events[11]["reason"], "hybrids_open");
    assert_eq!(events[12]["reason"], "hybrids_filter");
    assert_eq!(events[13]["event"], "stop");
    assert_eq!(events[0]["stage"], "browse");
    assert_eq!(events[7]["event"], "complete");
    assert_eq!(events[8]["reason"], "cancelled");
    assert_eq!(events[9]["reason"], "journal_failed");
    assert_eq!(events[10]["stage"], "rollback");
    assert_eq!(events[10]["elapsed_ms"], 35);
    assert_eq!(events[9]["run_id"], events[10]["run_id"]);
    let m = Metrics::default();
    m.record_journal(1, "saved", 1);
    assert_eq!(m.drain(), json!({}));
}

#[test]
fn atlas_sort_and_quality_log_only_fixed_codes_when_enabled() {
    let actions = [
        "atlas_sort_default",
        "atlas_sort_quality_desc",
        "atlas_sort_quality_asc",
        "atlas_sort_name_asc",
        "atlas_sort_region",
        "atlas_sort_name_desc",
        "atlas_sort_progress_desc",
        "atlas_sort_progress_asc",
        "atlas_sort_stamina_desc",
        "atlas_sort_stamina_asc",
        "atlas_quality_full",
        "atlas_quality_partial",
        "atlas_quality_missing",
    ];
    let replay = |m: &Metrics| {
        for (i, action) in actions.iter().enumerate() {
            m.record_journal(i as u64 + 1, action, 5);
        }
        m.record_journal(99, "atlas_sort_name_asc_private", 0);
        m.record_journal(99, "atlas_quality_private", 0);
    };
    let disabled = Metrics::default();
    replay(&disabled);
    assert_eq!(disabled.drain(), json!({}));

    let events = event_log("journal", replay);
    assert_eq!(events.len(), actions.len());
    for (i, event) in events.iter().enumerate() {
        assert_eq!(event["stage"], "browse");
        assert_eq!(event["event"], "complete");
        assert_eq!(event["reason"], actions[i]);
        assert_eq!(event["run_id"], i as u64 + 1);
        assert_eq!(event["elapsed_ms"], 5);
    }
}

#[test]
fn settings_pages_are_opt_in_and_never_log_input_values() {
    let pages = ["settings_personal", "settings_general", "settings_shortcuts", "settings_about"];
    let replay = |m: &Metrics| {
        for (i, page) in pages.iter().enumerate() {
            m.record_journal(i as u64, page, 0);
        }
        m.record_journal(4, "settings_personal_private", 1);
    };
    let disabled = Metrics::default();
    replay(&disabled);
    assert_eq!(disabled.drain(), json!({}));
    let events = event_log("journal", replay);
    assert_eq!(events.len(), pages.len());
    for (row, page) in events.iter().zip(pages) {
        assert_eq!(row["stage"], "settings");
        assert_eq!(row["event"], "complete");
        assert_eq!(row["reason"], page);
    }
}

#[test]
fn important_log_merges_waits_and_keeps_confirmation_or_stop() {
    let replay = |m: &Metrics| {
        let mut run = ImportantRun::new();
        run.record(m, "start", "scheduled");
        for _ in 0..200 {
            run.record(m, "waiting", "game_not_visible");
        }
        run.record(m, "waiting", "task_active");
        run.record(m, "shown", "due");
        run.record(m, "retry", "delivery_failed");
        run.record(m, "complete", "confirmation_sent");
        ImportantRun::new().record(m, "stop", "cleared");
    };
    let disabled = Metrics::default();
    replay(&disabled);
    assert_eq!(disabled.drain(), json!({}));
    let events = event_log("important", replay);
    assert_eq!(events.len(), 7);
    for row in &events[..6] {
        assert_eq!(row["run_id"], events[0]["run_id"]);
        assert_eq!(row["stage"], "fertilizer");
        assert!(row["elapsed_ms"].is_number());
        assert_eq!(row.as_object().unwrap().len(), 6);
    }
    assert_eq!(events[1]["reason"], "game_not_visible");
    assert_eq!(events[2]["reason"], "task_active");
    assert_eq!(events[3]["event"], "shown");
    assert_eq!(events[4]["reason"], "delivery_failed");
    assert_eq!(events[5]["event"], "complete");
    assert_ne!(events[6]["run_id"], events[0]["run_id"]);
    assert_eq!(events[6]["reason"], "cleared");
}

#[test]
fn badge_logs_link_clicks_to_save_outcomes_only_when_enabled() {
    let steps = [
        (1, "badge_max", "start", 0),
        (1, "badge_saved", "complete", 12),
        (2, "badge_perfect", "start", 0),
        (2, "badge_unsaved", "stop", 20),
        (3, "badge_max", "start", 0),
        (3, "badge_stale", "stop", 1),
    ];
    let replay = |m: &Metrics| {
        for (id, reason, _, elapsed) in steps {
            m.record_journal(id, reason, elapsed);
        }
        m.record_journal(4, "badge_max_private", 0);
        m.record_journal(4, "badge_unknown", 1);
    };
    let disabled = Metrics::default();
    replay(&disabled);
    assert_eq!(disabled.drain(), json!({}));

    let events = event_log("journal", replay);
    assert_eq!(events.len(), steps.len());
    for (row, (id, reason, event, elapsed)) in events.iter().zip(steps) {
        assert_eq!(row["stage"], "badge");
        assert_eq!(row["run_id"], id);
        assert_eq!(row["reason"], reason);
        assert_eq!(row["event"], event);
        assert_eq!(row["elapsed_ms"], elapsed);
    }
}

#[test]
fn shop_logging_is_opt_in_and_preserves_stop_events() {
    let metrics = Metrics::default();
    let run = ShopRun::with_metrics(&metrics);
    run.reject("disabled");
    assert_eq!(metrics.drain(), json!({}));
    metrics.active.store(true, Release);
    run.reject("not_configured");
    for _ in 0..200 {
        run.log(ShopStep::default(), "wait", "store");
    }
    let sample = metrics.drain();
    let events = sample["shop_buy"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 128);
    assert_eq!(events[0]["reason"], "not_configured");
    metrics.active.store(false, Release);
    run.reject("disabled");
    assert_eq!(metrics.drain(), json!({}));
}

#[test]
fn reel_timings_are_opt_in_bounded_and_keep_the_stop_reason() {
    let m = Metrics::default();
    let run = ReelRun::with_metrics(&m);
    let ms = Duration::from_millis;
    let log = || run.slow_frame(ms(188), ms(69), ms(54), ms(3));
    log();
    assert_eq!(m.drain(), json!({}));
    m.active.store(true, Release);
    for _ in 0..600 {
        log();
    }
    run.log("end", "frame_timeout", ms(400), ms(368));
    let sample = m.drain();
    let events = sample["reel"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 512);
    assert_eq!(events[0]["read_us"], 69000);
    assert_eq!(events[0]["scale_us"], 54000);
    assert_eq!(events[0]["detect_us"], 3000);
    assert_eq!(events[511]["reason"], "frame_timeout");
    assert_eq!(events[511]["frame_age_ms"], 368);
    assert_eq!(events[0]["run_id"], events[511]["run_id"]);
    m.active.store(false, Release);
    log();
    assert_eq!(m.drain(), json!({}));
}
#[test]
fn website_logs_only_count_system_acceptance_by_destination() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    s.metrics.record_website(Feature::QqGroup, true);
    assert_eq!(s.metrics.drain(), json!({}));
    assert!(s.set(true).enabled);
    for feature in [
        Feature::ToolboxSite,
        Feature::XingjianSite,
        Feature::QqGroup,
    ] {
        s.metrics.record_website(feature, true);
        s.metrics.record_website(feature, false);
    }
    assert!(!s.set(false).enabled);
    let records = read(&temp.path().join("logs/toolbox-0.jsonl"));
    let actions = &records.last().unwrap()["actions"];
    for key in ["toolbox_site", "xingjian_site", "qq_group"] {
        assert_eq!(
            actions[key],
            json!({
                "hit": 2, "sent": 1, "blocked": {"failed": 1}, "samples": 0, "mean_us": null
            })
        );
    }
    assert!(!actions.to_string().contains("https://"));
    s.metrics.record_website(Feature::ToolboxSite, false);
    assert_eq!(s.metrics.drain(), json!({}));
}

#[test]
fn nvidia_checks_are_opt_in_and_aggregate_without_window_details() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    s.metrics.record_nvidia_overlay(Ok(()));
    assert_eq!(s.metrics.drain(), json!({}));
    assert!(s.set(true).enabled);
    for _ in 0..100 {
        s.metrics.record_nvidia_overlay(Ok(()));
    }
    for reason in [
        Reason::OverlayStyle,
        Reason::OverlayBounds,
        Reason::OverlayAffinity,
        Reason::Focus,
    ] {
        s.metrics.record_nvidia_overlay(Err(reason));
    }
    assert!(!s.set(false).enabled);
    let records = read(&temp.path().join("logs/toolbox-0.jsonl"));
    assert_eq!(
        records.last().unwrap()["actions"]["nvidia_overlay"],
        json!({
            "hit":100, "sent":0, "samples":0, "mean_us":null,
            "blocked":{"overlay_style":1,"overlay_bounds":1,"overlay_affinity":1,"focus":1}
        })
    );
    s.metrics.record_nvidia_overlay(Err(Reason::OverlayStyle));
    assert_eq!(s.metrics.drain(), json!({}));
}

#[test]
fn repeated_item_clicks_and_dialog_timeouts_retain_slot_and_run() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    assert!(s.set(true).enabled);
    for outcome in [
        "timeout_dialog_missing",
        "timeout_drop_missing",
        "cancelled",
        "visible_rows_complete",
    ] {
        let run = AltF::new();
        s.metrics
            .record_alt_f(run, 6, "item", "retry", "dialog_absent");
        s.metrics
            .record_alt_f(run, 6, "item", "sent", "input_accepted");
        s.metrics.record_alt_f(run, 6, "item", "stop", outcome);
    }
    assert!(!s.set(false).enabled);
    let records = read(&temp.path().join("logs/toolbox-0.jsonl"));
    let events = records.last().unwrap()["actions"]["backpack"]["events"]
        .as_array()
        .unwrap();
    assert_eq!(events.len(), 12);
    for group in events.chunks_exact(3) {
        assert_eq!(group[0]["reason"], "dialog_absent");
        assert_eq!(group[1]["event"], "sent");
        assert!(group
            .iter()
            .all(|e| e["slot"] == 6 && e["run_id"] == group[0]["run_id"]));
    }
    assert_eq!(events[2]["reason"], "timeout_dialog_missing");
    assert_eq!(events[5]["reason"], "timeout_drop_missing");
    assert_eq!(events[8]["reason"], "cancelled");
    assert_eq!(events[11]["reason"], "visible_rows_complete");
}

#[test]
fn backpack_label_failures_preserve_stage_and_timeout() {
    let run = AltF::new();
    let events = event_log("backpack", |m| {
        m.record_alt_f(run, 3, "item", "menu", "drop_1_label_unclear");
        m.record_alt_f(run, 3, "drop_1", "menu", "drop_2");
        m.record_alt_f(run, 3, "drop_2", "menu", "drop_2_label_unclear");
        m.record_alt_f(run, 3, "drop_2", "menu", "drop_label_conflict");
        m.record_alt_f(run, 3, "drop_2", "stop", "timeout_button_unclear");
    });
    assert_eq!(events.len(), 5);
    assert!(events
        .iter()
        .all(|e| e["slot"] == 3 && e["run_id"] == events[0]["run_id"]));
    assert_eq!(events[0]["reason"], "drop_1_label_unclear");
    assert_eq!(events[2]["stage"], "drop_2");
    assert_eq!(events[2]["reason"], "drop_2_label_unclear");
    assert_eq!(events[3]["reason"], "drop_label_conflict");
    assert_eq!(events[4]["reason"], "timeout_button_unclear");
}

#[test]
fn alt_f_records_are_opt_in_bounded_and_flushed_with_the_stop_reason() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    let run = AltF::new();
    let log = |m: &Metrics, event, reason| {
        m.record_alt_f(run, 6, "drop_2", event, reason);
    };
    log(&s.metrics, "planned", "spare_confirmed");
    assert!(s.metrics.drain()["backpack"].is_null());
    assert!(s.set(true).enabled);
    s.metrics
        .record_alt_f(run, 0, "route", "selected", "backpack");
    for stage in ["drop_1", "drop_2"] {
        s.metrics
            .record_alt_f(run, 6, stage, "retry", "button_still_visible");
    }
    log(&s.metrics, "planned", "spare_confirmed");
    log(&s.metrics, "sent", "input_accepted");
    log(&s.metrics, "stop", "no_space");
    assert!(!s.set(false).enabled);
    let records = read(&temp.path().join("logs/toolbox-0.jsonl"));
    let end = &records.last().unwrap()["actions"];
    let route = &end["alt_f"]["events"][0];
    let events = end["backpack"]["events"].as_array().unwrap();
    for (e, stage) in events.iter().zip(["drop_1", "drop_2"]) {
        assert_eq!(e["stage"], stage);
        assert_eq!(e["reason"], "button_still_visible");
        assert_eq!(e["event"], "retry");
        assert_eq!(e["slot"], 6);
        assert_eq!(e["run_id"], route["run_id"]);
    }
    let bag = &events[2..];
    assert_eq!(route["reason"], "backpack");
    assert_eq!(bag.len(), 3);
    assert_eq!(bag[0]["run_id"], route["run_id"]);
    assert_eq!(bag[1]["slot"], 6);
    assert_eq!(bag[1]["stage"], "drop_2");
    assert_eq!(bag[1]["event"], "sent");
    assert_eq!(bag[2]["reason"], "no_space");
    assert!(bag[2]["elapsed_ms"].is_number());
    assert!(bag[2]["unix_ms"].is_number());
    log(&s.metrics, "stop", "cancelled");
    assert!(s.metrics.drain()["backpack"].is_null());

    let m = Metrics::default();
    m.active.store(true, Release);
    log(&m, "stop", "timeout_second_visible");
    for _ in 0..300 {
        log(&m, "menu", "unclear");
    }
    let drain = m.drain();
    let bag = drain["backpack"]["events"].as_array().unwrap();
    assert_eq!(bag.len(), 256);
    assert_eq!(bag[0]["reason"], "timeout_second_visible");
}

#[test]
fn opt_in_persistence_final_record_and_isolation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("app");
    let drill = temp.path().join("drill");
    let file = root.join("logs/toolbox-0.jsonl");
    let mut s = service(&root);
    assert!(!s.status().enabled && s.status().error.is_empty() && s.worker.is_none());
    assert!(!root.exists());
    assert!(s.set(true).enabled);
    assert!(s.status().memory.unwrap() > 0.0);
    assert!(s.status().cpu.is_none());
    assert!(!service(&drill).status().enabled);
    assert!(!drill.exists());
    s.stop();
    drop(s);
    let mut s = service(&root);
    assert!(s.status().enabled);
    let features = &s.metrics.counts[Feature::Catch as usize];
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..2000 {
                    features.hit.fetch_add(1, Relaxed);
                    features.elapsed.fetch_add(ONE + 7, Relaxed);
                }
            });
        }
    });
    features.blocked[Reason::Pointer as usize].fetch_add(2, Relaxed);
    s.metrics
        .switches
        .store(1 << Feature::Shell as usize, Relaxed);
    let shell = &s.metrics.counts[Feature::Shell as usize];
    shell.hit.store(3, Relaxed);
    shell.sent.store(2, Relaxed);
    shell.blocked[Reason::Conflict as usize].store(1, Relaxed);
    s.metrics.size.store(2560u64 << 32 | 1440, Relaxed);
    assert!(!s.set(false).enabled);
    assert!(s.status().error.is_empty());
    assert!(s.worker.is_none());
    assert!(!s.metrics.active.load(Acquire));
    assert!(!service(&root).status().enabled);
    let records = read(&file);
    let end = records.last().unwrap();
    assert_eq!(end["enabled"], json!(["shell"]));
    assert_eq!(
        end["actions"]["shell"],
        json!({"hit":3,"sent":2,"samples":0,"mean_us":null,"blocked":{"conflict":1}})
    );
    assert_eq!(end["event"], "stop");
    assert_eq!(end["resolution"], json!([2560, 1440]));
    assert_eq!(
        end["actions"]["catch"],
        json!({"hit":8000,"sent":0,"samples":8000,"mean_us":7,"blocked":{"pointer":2}})
    );
    assert!(!end.to_string().contains("toolbox-0"));
    assert!(s.metrics.drain().as_object().unwrap().is_empty());
}
#[test]
fn feed_press_log_is_opt_in_and_preserves_pairs_across_samples() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("app");
    let mut s = service(&root);
    let press = |down| FeedPress {
        down_unix_ms: Some(down),
        up_unix_ms: Some(down + 50),
        hold_ms: 50,
        interval_ms: crate::timing::assist::FEED_INTERVAL.as_millis() as u64,
        actual_hold_ms: Some(50),
        up_attempts: 1,
        interrupted: false,
    };
    s.metrics.record_feed(press(1));
    assert_eq!(s.metrics.drain(), json!({}));
    assert!(s.set(true).enabled);
    s.metrics.record_feed(press(100));
    s.metrics.counts[Feature::Feed as usize].blocked[Reason::ZHeld as usize].fetch_add(2, Relaxed);
    s.metrics.counts[Feature::Feed as usize].blocked[Reason::Cooldown as usize]
        .fetch_add(1, Relaxed);
    s.metrics.record_feed(press(300));
    s.stop();
    let records = read(&root.join("logs/toolbox-0.jsonl"));
    assert_eq!(
        records.last().unwrap()["actions"]["feed"]["blocked"],
        json!({"z_held":2,"cooldown":1})
    );
    assert_eq!(
        records.last().unwrap()["actions"]["feed"]["presses"],
        json!([press(100), press(300)])
    );
    assert_eq!(
        records.last().unwrap()["actions"]["feed"]["presses"][0]["interval_ms"],
        200
    );
    assert_eq!(s.metrics.drain(), json!({}));
}
#[test]
fn marker_lock_stops_sampling_and_can_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("toolbox-debug.enabled");
    fs::write(&path, b"broken").unwrap();
    let mut s = service(t.path());
    assert!(!s.status().enabled);
    assert!(s.set(true).enabled);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .unwrap();
    let held = s.set(false);
    assert!(held.enabled);
    assert!(!held.error.is_empty());
    assert!(s.worker.is_none());
    assert!(!s.metrics.active.load(Acquire));
    drop(lock);
    assert!(!s.set(false).enabled);
    assert!(!storage::marked(t.path()).unwrap());
}
#[test]
fn damaged_log_on_restart_clears_marker() {
    let t = tempfile::tempdir().unwrap();
    let mut s = service(t.path());
    assert!(s.set(true).enabled);
    s.stop();
    fs::hard_link(
        t.path().join("logs/toolbox-0.jsonl"),
        t.path().join("alias"),
    )
    .unwrap();
    let s = service(t.path());
    assert!(!s.status().enabled);
    assert_eq!(s.status().error, DISK);
    assert!(!storage::marked(t.path()).unwrap());
}
#[test]
fn periodic_sample_reports_cpu_and_memory() {
    let t = tempfile::tempdir().unwrap();
    let mut s = service(t.path());
    assert!(s.set(true).enabled);
    let start = Instant::now();
    while s.status().cpu.is_none() && start.elapsed() < INTERVAL + Duration::from_secs(4) {
        thread::sleep(Duration::from_millis(50));
    }
    assert!(s.status().cpu.is_some());
    s.set(false);
    let records = read(&t.path().join("logs/toolbox-0.jsonl"));
    assert_eq!(records[1]["event"], "sample");
    assert!(records[1]["elapsed_ms"].as_u64().unwrap() >= 4900);
    assert!(records[1]["working_set_mib"].as_f64().unwrap() > 0.);
}
#[test]
fn process_cpu_and_working_set_are_real() {
    let mut sampler = Sampler::default();
    let (cpu, memory) = sampler.sample();
    assert_eq!(cpu, None);
    assert!(memory.unwrap() > 0.0);
    thread::sleep(Duration::from_millis(20));
    let (cpu, memory) = sampler.sample();
    assert!((0.0..=100.0).contains(&cpu.unwrap()));
    assert!(memory.unwrap() > 0.);
}
#[test]
fn directory_or_hard_link_errors_do_not_modify_target() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("parent");
    fs::create_dir(&root).unwrap();
    let logs = root.join("logs");
    fs::create_dir(&logs).unwrap();
    let victim = t.path().join("target");
    fs::write(&victim, b"untouched").unwrap();
    fs::hard_link(&victim, logs.join("toolbox-0.jsonl")).unwrap();
    let mut s = service(&root);
    let rejected = s.set(true);
    assert!(!rejected.enabled);
    assert_eq!(rejected.error, DISK);
    assert_eq!(fs::read(victim).unwrap(), b"untouched");
    assert!(s.worker.is_none());
    let root = t.path().join("second");
    fs::write(&root, b"file").unwrap();
    assert_eq!(service(&root).status().error, PREF);
}
#[test]
fn failure_during_stop_remains_visible_and_flag_stays_off() {
    let t = tempfile::tempdir().unwrap();
    let mut s = service(t.path());
    assert!(s.set(true).enabled);
    let file = t.path().join("logs/toolbox-0.jsonl");
    use std::os::windows::fs::OpenOptionsExt;
    // Directory handles block creating new links while active. Deny the final write directly.
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(file)
        .unwrap();
    let after = s.set(false);
    assert!(!after.enabled);
    assert_eq!(after.error, DISK);
    assert!(!storage::marked(t.path()).unwrap());
}

#[test]
fn wgc_traces_are_opt_in_bounded_and_isolated() {
    let m = Metrics::default();
    let record = |feature, result, retry| {
        m.record_wgc(
            feature,
            result,
            retry,
            Duration::from_millis(121),
            WgcTrace {
                gpu_busy: 3,
                ..Default::default()
            },
        )
    };
    record(Feature::Wgc, Some(Reason::Timeout), false);
    m.active.store(true, Release);
    record(Feature::Wgc, None, false);
    record(Feature::WgcCooking, Some(Reason::Timeout), false);
    record(Feature::WgcCooking, None, true);
    for _ in 0..40 {
        record(Feature::WgcUnlock, Some(Reason::Stale), false);
    }
    let out = m.drain();
    assert!(out["wgc"].is_null());
    let events = &out["wgc_cooking"]["events"];
    assert_eq!(events[0]["result"], "timeout");
    assert_eq!(events[0]["trace"]["gpu_busy"], 3);
    assert!(events[0]["trace"].get("geometry").is_none());
    assert_eq!(events[1]["result"], "recovered");
    assert_eq!(out["wgc_unlock"]["events"].as_array().unwrap().len(), 30);
    assert_eq!(m.drain(), json!({}));
}

#[test]
fn wgc_dwm_samples_count_only_accepted_frames_per_feature() {
    let m = Metrics::default();
    let record = |feature, geometry, result, retry| {
        m.record_wgc(
            feature,
            result,
            retry,
            Duration::from_millis(10),
            WgcTrace {
                geometry: Some(geometry),
                ..Default::default()
            },
        )
    };
    record(Feature::WgcManual, "dwm_content", None, false);
    assert_eq!(m.drain(), json!({}));
    m.active.store(true, Release);
    for _ in 0..40 {
        record(Feature::WgcManual, "dwm_content", None, false);
    }
    record(Feature::WgcUnlock, "dwm_content", None, true);
    record(
        Feature::WgcManual,
        "dwm_content",
        Some(Reason::Black),
        false,
    );
    record(
        Feature::Wgc,
        "content_size_mismatch",
        Some(Reason::Readback),
        false,
    );
    let out = m.drain();
    assert_eq!(out["wgc_manual"]["dwm_samples"], 40);
    let events = out["wgc_manual"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["result"], "black");
    assert_eq!(out["wgc_unlock"]["dwm_samples"], 1);
    assert_eq!(out["wgc_unlock"]["events"][0]["result"], "recovered");
    assert!(out["wgc"].get("dwm_samples").is_none());
    assert_eq!(
        out["wgc"]["events"][0]["trace"]["geometry"],
        "content_size_mismatch"
    );
    assert_eq!(m.drain(), json!({}));
}

#[test]
fn gather_whitelist_trace_is_local_and_contains_only_decisions() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    let trace = |m: &Metrics| {
        for (event, row, reason) in [
            ("whitelist_on", 0, None),
            ("skip", 1, Some("name_text_mismatch")),
            ("skip", 2, Some("name_obscured")),
            ("listed", 3, None),
            ("switch", 3, None),
            ("clicked", 3, None),
            ("confirm_clicked", 3, None),
            ("skip", 4, Some("name_length_mismatch")),
            ("skip", 3, Some("daily_limit")),
            ("capacity", 3, Some("full")),
            ("complete", 3, None),
            ("templates_ready", 0, Some("unsupported_glyph")),
            ("retry_icon", 0, Some("pointer_moved")),
            ("skip", 1, Some("name_ambiguous")),
            ("stop", 0, Some("font_missing")),
        ] {
            m.record_gather(12, "list", event, row, Duration::from_millis(100), reason);
        }
    };
    trace(&s.metrics);
    assert_eq!(s.metrics.drain(), json!({}));
    assert!(s.set(true).enabled);
    trace(&s.metrics);
    assert!(!s.set(false).enabled);
    let output = read(&temp.path().join("logs/toolbox-0.jsonl"));
    let rows = output.last().unwrap()["actions"]["gather"]["events"]
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), 15);
    assert_eq!(rows[11]["reason"], "unsupported_glyph");
    assert_eq!(rows[12]["reason"], "pointer_moved");
    assert_eq!(rows[13]["reason"], "name_ambiguous");
    assert_eq!(rows[14]["reason"], "font_missing");
    assert_eq!(rows[8]["reason"], "daily_limit");
    assert_eq!(rows[9]["reason"], "full");
    assert_eq!(rows[7]["reason"], "name_length_mismatch");
    assert_eq!(rows[1]["reason"], "name_text_mismatch");
    assert_eq!(rows[2]["reason"], "name_obscured");
    assert_eq!(rows[3]["event"], "listed");
    assert!(rows
        .iter()
        .all(|r| r["run_id"] == 12 && r.as_object().unwrap().len() == 7));
}

#[test]
fn gather_summary_separates_click_from_return_and_omits_disabled_events() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    let record = |m: &Metrics, id, stage, event, reason| {
        m.record_gather(id, stage, event, 0, Duration::from_millis(200), reason);
    };
    record(&s.metrics, 0, "summary", "start", None);
    assert_eq!(s.metrics.drain(), json!({}));
    assert!(s.set(true).enabled);
    for reason in [
        Reason::SummaryConfirm,
        Reason::SummaryButton,
        Reason::SummarySuppressed,
    ] {
        s.metrics.counts[Feature::Gather as usize].blocked[reason as usize].fetch_add(1, Relaxed);
    }
    for (id, reason) in [(1, None), (2, Some("timeout_summary_close"))] {
        for event in ["start", "search", "close_summary", "clicked"] {
            record(&s.metrics, id, "summary", event, None);
        }
        record(&s.metrics, id, "summary_closed", "search", None);
        record(
            &s.metrics,
            id,
            "summary_closed",
            if reason.is_none() { "complete" } else { "stop" },
            reason,
        );
    }
    for (id, reason) in [
        (3, "manual_stop"),
        (4, "summary_uncertain"),
        (5, "input_failed"),
    ] {
        record(&s.metrics, id, "summary", "stop", Some(reason));
    }
    assert!(!s.set(false).enabled);
    let records = read(&temp.path().join("logs/toolbox-0.jsonl"));
    let gather = &records.last().unwrap()["actions"]["gather"];
    assert_eq!(
        gather["blocked"],
        json!({"summary_confirm":1,"summary_button_uncertain":1,"summary_suppressed":1})
    );
    let events = gather["events"].as_array().unwrap();
    assert_eq!(events.len(), 15);
    assert!(events
        .iter()
        .all(|e| e["row"] == 0 && e.as_object().unwrap().len() == 7));
    for (i, group) in events[..12].chunks_exact(6).enumerate() {
        assert!(group.iter().all(|e| e["run_id"] == i + 1));
        assert_eq!(group[2]["event"], "close_summary");
        assert_eq!(group[3]["event"], "clicked");
        assert_eq!(group[5]["stage"], "summary_closed");
    }
    assert_eq!(events[5]["event"], "complete");
    for (row, reason) in events[11..].iter().zip([
        "timeout_summary_close",
        "manual_stop",
        "summary_uncertain",
        "input_failed",
    ]) {
        assert_eq!(row["event"], "stop");
        assert_eq!(row["reason"], reason);
    }
}

#[test]
fn gather_records_actions_and_first_stop_without_character_data() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    s.metrics
        .record_gather(0, "arrival", "start", 0, Duration::ZERO, None);
    assert_eq!(s.metrics.drain(), json!({}));
    assert!(s.set(true).enabled);
    for reason in [
        Reason::NoBanner,
        Reason::BannerText,
        Reason::Obscured,
        Reason::Confirm,
        Reason::Suppressed,
    ] {
        s.metrics.counts[Feature::Gather as usize].blocked[reason as usize].fetch_add(1, Relaxed);
    }
    for (id, reason) in [
        (1, None),
        (2, Some("manual_stop")),
        (3, Some("timeout_confirm_or_limit")),
        (4, Some("busy")),
    ] {
        s.metrics
            .record_gather(id, "arrival", "start", 0, Duration::ZERO, None);
        s.metrics.record_gather(
            id,
            if id == 1 { "closed" } else { "confirm" },
            if id == 1 { "complete" } else { "stop" },
            2,
            Duration::from_millis(500),
            reason,
        );
    }
    assert!(!s.set(false).enabled);
    let records = read(&temp.path().join("logs/toolbox-0.jsonl"));
    assert_eq!(
        records.last().unwrap()["actions"]["gather"]["blocked"],
        json!({"no_banner":1,"banner_text":1,"obscured":1,"confirm":1,"suppressed":1})
    );
    let rows = records.last().unwrap()["actions"]["gather"]["events"]
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), 8);
    for pair in rows.chunks_exact(2) {
        assert_eq!(pair[0]["run_id"], pair[1]["run_id"]);
        assert_eq!(pair[1]["row"], 2);
        assert_eq!(pair[1]["elapsed_ms"], 500);
        assert!(pair.iter().all(|r| r.as_object().unwrap().len() == 7));
    }
    assert_eq!(rows[1]["event"], "complete");
    assert_eq!(rows[3]["reason"], "manual_stop");
    assert_eq!(rows[5]["reason"], "timeout_confirm_or_limit");
    assert_eq!(rows[7]["reason"], "busy");
}

#[test]
fn visit_trace_keeps_stages_and_stop_reason_only_when_enabled() {
    let m = Metrics::default();
    let event = |label, why| m.record_visit(42, 1, label, 2, 2, Duration::from_millis(400), why);
    event("request", None);
    assert_eq!(m.drain(), json!({}));
    m.active.store(true, Release);
    event("confirmed", None);
    event("stop", Some("pointer"));
    let out = m.drain();
    let rows = out["visit"]["events"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["event"], "confirmed");
    assert_eq!(rows[1]["step"], 1);
    assert_eq!(rows[1]["reason"], "pointer");
    assert_eq!(rows[1]["run_id"], 42);
    assert_eq!(rows[1].as_object().unwrap().len(), 8);
    assert_eq!(m.drain(), json!({}));
}

#[test]
fn visit_log_preserves_panel_entry_and_outcomes_without_clipboard_data() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = service(temp.path());
    assert!(s.set(true).enabled);
    for (id, outcome) in [
        (1, None),
        (2, Some("manual_stop")),
        (3, Some("timeout_visit_button")),
    ] {
        let event = |step, label, why| {
            s.metrics
                .record_visit(id, step, label, 2, 2, Duration::from_millis(120), why)
        };
        event(1, "panel_already_open", None);
        event(2, "search", None);
        event(
            if id == 2 { 2 } else { 5 },
            if outcome.is_some() {
                "stop"
            } else {
                "complete"
            },
            outcome,
        );
    }
    assert!(!s.set(false).enabled);
    let records = read(&temp.path().join("logs/toolbox-0.jsonl"));
    let rows = records.last().unwrap()["actions"]["visit"]["events"]
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), 9);
    for group in rows.chunks_exact(3) {
        assert_eq!(group[0]["event"], "panel_already_open");
        assert_eq!(group[1]["step"], 2);
        assert!(group.iter().all(|row| row["run_id"] == group[0]["run_id"]
            && row.as_object().unwrap().keys().all(|key| matches!(
                key.as_str(),
                "unix_ms"
                    | "run_id"
                    | "step"
                    | "event"
                    | "frames"
                    | "hits"
                    | "elapsed_ms"
                    | "reason"
            ))));
    }
    assert_eq!(rows[2]["event"], "complete");
    assert_eq!(rows[5]["reason"], "manual_stop");
    assert_eq!(rows[8]["reason"], "timeout_visit_button");
    assert_eq!(rows[8]["step"], 5);
}

#[test]
fn manual_download_log_keeps_the_node_index_and_outcome_without_location_data() {
    let tmp = tempfile::tempdir().unwrap();
    let mut service = service(tmp.path());
    let run = Distribution::new("toolbox_download");
    run.record(&service.metrics, "selected", "node", "node_index", 1);
    assert_eq!(service.metrics.drain(), json!({}));
    assert!(service.set(true).enabled);
    let record =
        |event, stage, reason, value| run.record(&service.metrics, event, stage, reason, value);
    record("selected", "node", "node_index", 1);
    record("verified", "executable", "sha256", 1234);
    record("complete", "save", "ok", 0);
    let errors = [
        ("request", "正在下载或安装更新", "busy"),
        (
            "node",
            "所选下载节点或文件已变化，请重新检查更新",
            "node_changed",
        ),
        ("executable", "分发请求超时", "timeout"),
        ("executable", "更新文件大小或 SHA-256 校验失败", "integrity"),
        ("save", "无法写入下载文件夹", "storage"),
    ];
    for (stage, error, _) in errors {
        let failed = Distribution::new("toolbox_download");
        failed.record(
            &service.metrics,
            "stop",
            stage,
            Distribution::reason(error),
            0,
        );
    }
    assert!(!service.set(false).enabled);
    let lines = read(&tmp.path().join("logs/toolbox-0.jsonl"));
    let events = lines.last().unwrap()["actions"]["distribution"]["events"]
        .as_array()
        .unwrap();
    assert_eq!(events.len(), 3 + errors.len());
    assert_eq!(events[0]["value"], 1);
    assert_eq!(events[2]["event"], "complete");
    assert!(events[..3].iter().all(|e| e["run_id"] == run.id));
    assert!(events
        .iter()
        .all(|e| e["operation"] == "toolbox_download" && e.as_object().unwrap().len() == 8));
    for (event, (stage, _, reason)) in events[3..].iter().zip(errors) {
        assert_eq!(event["stage"], stage);
        assert_eq!(event["reason"], reason);
        assert_eq!(event["event"], "stop");
    }
}

#[test]
fn distribution_log_is_opt_in_bounded_and_retains_failure_reasons() {
    let tmp = tempfile::tempdir().unwrap();
    let mut service = service(tmp.path());
    let run = Distribution::new("data_refresh");
    let record = |m: &Metrics, event, reason| run.record(m, event, "manifest", reason, 7);
    record(&service.metrics, "stop", "disabled");
    assert_eq!(service.metrics.drain(), json!({}));
    assert!(service.set(true).enabled);
    record(
        &service.metrics,
        "stop",
        Distribution::reason("分发请求超时"),
    );
    for _ in 0..160 {
        record(&service.metrics, "retry", "not_ready");
    }
    record(
        &service.metrics,
        "stop",
        Distribution::reason("分发签名验证失败"),
    );
    record(&service.metrics, "complete", "ok");
    assert!(!service.set(false).enabled);
    let lines = read(&tmp.path().join("logs/toolbox-0.jsonl"));
    let entries = lines.last().unwrap()["actions"]["distribution"]["events"]
        .as_array()
        .unwrap();
    assert_eq!(entries.len(), 128);
    assert_eq!(entries[0]["reason"], "timeout");
    assert_eq!(entries[126]["reason"], "signature");
    assert_eq!(entries[127]["event"], "complete");
    assert!(entries.iter().all(|e| e["run_id"] == run.id
        && e["operation"] == "data_refresh"
        && e["stage"] == "manifest"
        && e.as_object().unwrap().len() == 8));
    record(&service.metrics, "stop", "disabled");
    assert_eq!(service.metrics.drain(), json!({}));
}

#[test]
fn incomplete_visitor_close_logs_the_missing_check_and_timeout() {
    let cases = [
        ("owner_uncertain", "timeout_close_owner"),
        ("close_button_uncertain", "timeout_close_button"),
        ("visitor_list_uncertain", "timeout_close_list"),
    ];
    let replay = |m: &Metrics| {
        for (id, (check, timeout)) in cases.iter().enumerate() {
            for (ms, event, why) in [(152, "close_check", check), (5199, "stop", timeout)] {
                m.record_gather(id as u64, "closed", event, 3, Duration::from_millis(ms), Some(why));
            }
        }
    };
    let disabled = Metrics::default();
    replay(&disabled);
    assert_eq!(disabled.drain(), json!({}));
    let events = event_log("gather", replay);
    assert_eq!(events.len(), 6);
    for (pair, (check, timeout)) in events.chunks_exact(2).zip(cases) {
        assert_eq!(pair[0]["run_id"], pair[1]["run_id"]);
        assert_eq!(pair[0]["reason"], check);
        assert_eq!(pair[1]["event"], "stop");
        assert_eq!(pair[1]["reason"], timeout);
    }
}

#[test]
fn gather_close_evidence_separates_retry_input_from_confirmed_home() {
    let rows = event_log("gather", |m| {
        for (id, reason) in [
            (1, None),
            (2, Some("timeout_close_visible")),
            (3, Some("manual_stop")),
            (4, Some("focus")),
            (5, Some("input_failed")),
        ] {
            let event = |event, why| {
                m.record_gather(id, "closed", event, 2, Duration::from_millis(600), why)
            };
            event("close_check", Some("owner_panel"));
            event("retry_close", None);
            if reason != Some("input_failed") {
                event("retry_close_clicked", None);
            }
            if reason.is_none() {
                event("close_check", Some("home_icon"));
                event("complete", None);
            } else {
                event("stop", reason);
            }
        }
    });
    assert_eq!(rows.len(), 20);
    assert_eq!(rows[0]["reason"], "owner_panel");
    assert_eq!(rows[1]["event"], "retry_close");
    assert_eq!(rows[2]["event"], "retry_close_clicked");
    assert_eq!(rows[3]["reason"], "home_icon");
    assert_eq!(rows[4]["event"], "complete");
    for (i, reason) in [
        (8, "timeout_close_visible"),
        (12, "manual_stop"),
        (16, "focus"),
        (19, "input_failed"),
    ] {
        assert_eq!(rows[i]["event"], "stop");
        assert_eq!(rows[i]["reason"], reason);
    }
    assert!(rows
        .iter()
        .all(|r| r["stage"] == "closed" && r.as_object().unwrap().len() == 7));
}

#[test]
fn window_pin_trace_is_opt_in_and_has_fixed_outcomes() {
    let replay = |m: &Metrics| {
        for (event, reason) in [("start", "pin"), ("complete", "pinned"), ("skipped", "pinned"),
                                ("failed", "set_topmost"), ("complete", "unpinned")] {
            m.record_capture_step("window_pin", 9, 1, event, reason, Duration::ZERO);
        }
        m.record_capture_step("alt_q", 10, 1, "complete", "hide_pinned", Duration::ZERO);
    };
    let off = Metrics::default();
    replay(&off);
    assert_eq!(off.drain(), json!({}));
    let rows = event_log("capture_flow", replay);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[2]["event"], "skipped");
    assert_eq!(rows[3]["reason"], "set_topmost");
    assert_eq!(rows[5]["reason"], "hide_pinned");
}

#[test]
fn snapshot_timing_and_history_survive_aggregation_without_leaking_process_identity() {
    let rows = query_log(|first| {
        let m = first.metrics;
        let image = Path::new("not-a-real-location/private.exe");
        let report = || json!(diagnosis::inspect(m));
        first.verified_image(987654321, image);
        first.begin_call().failed("module_snapshot", Some(5));
        let failed = report();
        assert_eq!(failed["arch"], std::env::consts::ARCH);
        assert_eq!(failed["access"]["snapshotOk"], false);
        assert!(failed["access"]["sinceStartMs"].is_null());
        assert!(failed["access"]["sinceSeenMs"].is_u64());
        assert_eq!(failed["failure"]["callUs"], failed["access"]["snapshotUs"]);
        assert_eq!(failed["access"]["readThisRun"], false);
        let first_at = failed["access"]["firstFailureMs"].as_u64().unwrap();
        let attempt = |pid| {
            let q = GameQuery::with_metrics(m, "game_access");
            q.verified_image(pid, image);
            q
        };
        // The preceding manual inspection flushed the first aggregation window.
        for _ in 0..4 {
            attempt(987654321).begin_call().failed("module_snapshot", Some(5));
        }
        assert_eq!(report()["failure"]["consecutive"], 5);
        let ok = attempt(987654321);
        ok.begin_call().snapshot_ok();
        assert_ne!(report()["state"], "recovered");
        ok.observed_creation(987654321, (first_at - 60000 + 11_644_473_600_000) * 10000);
        m.record_journal(1, "enhanced_ready", 1);
        assert_eq!(report()["access"]["sinceStartMs"], 60000);
        assert_eq!(report()["access"]["readThisImage"], true);
        attempt(987654321).begin_call().snapshot_ok();
        attempt(987654321).begin_call().failed("module_snapshot", Some(5));
        let later = report();
        assert_eq!(later["failure"]["consecutive"], 1);
        assert_eq!(later["access"]["firstFailureMs"], first_at);
        let next = attempt(765432198);
        next.begin_call().failed("module_snapshot", Some(5));
        ok.begin_call().snapshot_ok();
        let current = report();
        assert_eq!(current["access"]["snapshotOk"], false);
        assert_eq!(current["access"]["imageIndex"], 2);
        assert_eq!(current["access"]["readThisImage"], false);
        assert_eq!(current["access"]["readThisRun"], true);
        assert!(current["access"]["sinceStartMs"].is_null());
        assert_eq!(current["failure"]["consecutive"], 1);
    });
    assert_eq!(rows.iter().filter(|r| r["reason"] == "snapshot_ok").count(), 1);
    assert!(rows.iter().any(|r| r["reason"] == "module_snapshot" && r["call_us"].is_u64()
        && r["call_us"] == r["access"]["snapshotUs"] && r["count"] == 3));
    let data = json!(rows).to_string();
    for hidden in ["987654321","765432198","private.exe","not-a-real-location","\"pid\""] {
        assert!(!data.contains(hidden));
    }
}

#[test]
fn snapshot_debug_records_only_transitions_and_fixed_comparison_outcomes() {
    let events = event_log("journal", |m| {
        for n in 0..3 {
            let q = GameQuery::with_metrics(m, "game_access");
            q.verified_image(1234, Path::new("fixture.exe"));
            if n < 2 { q.begin_call().snapshot_ok(); }
            else { q.begin_call().failed("module_snapshot", Some(5)); }
        }
        for outcome in ["start","done","invalid","timeout","cancelled","stale","private"] {
            m.record_journal(12, &format!("enhanced_compare_{outcome}"), 3);
        }
    });
    assert_eq!(events.iter().filter(|v| v["reason"] == "snapshot_ok").count(), 1);
    let failed = events.iter().find(|v| v["reason"] == "module_snapshot").unwrap();
    assert_eq!(failed["access"]["snapshotOk"], false);
    assert!(failed["call_us"].is_u64());
    assert_eq!(events.iter().filter(|v| v["run_id"] == 12).count(), 6);
    assert!(!json!(events).to_string().contains("private"));
}

#[test]
fn repeated_process_identifier_with_new_creation_starts_clean_history() {
    let m = Metrics::default();
    let sample = |created: u64| {
        let q = GameQuery::with_metrics(&m, "game_access");
        q.verified_image(17, Path::new("ignored.exe"));
        q.begin_call().snapshot_ok();
        q.observed_creation(17, (created + 11_644_473_600_000) * 10000);
        q
    };
    let old = sample(1700000000000);
    m.record_journal(1, "enhanced_ready", 2);
    let fault = GameQuery::with_metrics(&m, "game_access");
    fault.verified_image(17, Path::new("ignored.exe"));
    fault.begin_call().failed("module_snapshot", Some(5));
    assert!(json!(diagnosis::inspect(&m))["access"]["sinceStartMs"].is_u64());
    sample(1700000010000);
    old.verified_image(23, Path::new("stale.exe"));
    old.begin_call().failed("module_snapshot", Some(5));
    let report = json!(diagnosis::inspect(&m));
    assert_eq!(report["state"], "no_sample");
    assert_eq!(report["access"]["imageIndex"], 2);
    assert_eq!(report["access"]["readThisRun"], true);
    assert_eq!(report["access"]["readThisImage"], false);
    assert!(report["access"]["firstFailureMs"].is_null());
}
