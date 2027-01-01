use super::*;

fn decode(c: Capture, d: Duration) -> Value {
    let (bytes, trimmed) = c.freeze(d, Some([1, 2, 3, 4])).unwrap();
    assert!(bytes.len() <= 5 * 1024 * 1024);
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["truncated"], trimmed);
    assert_eq!(v.as_object().unwrap().len(), 9);
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["app_version"], v["environment"]["app_version"]);
    let uuid = uuid::Uuid::parse_str(v["request_id"].as_str().unwrap()).unwrap();
    assert_eq!(uuid.get_version_num(), 4);
    assert_eq!(uuid.to_string(), v["request_id"]);
    assert!(!v.to_string().contains("null"));
    v
}
#[test]
fn time_window_ids_and_redaction() {
    let mut c = Capture::new(3).unwrap();
    let e = Event::new(Source::Shop, u64::MAX, "start", "PRIVATE", 100).unwrap();
    c.push(e, c.start - Duration::from_millis(1));
    c.push(e, c.start + Duration::from_millis(1250));
    c.push(
        Event::query(u64::MAX, "module_snapshot", Some(5), Some(2)),
        c.start + Duration::from_secs(2),
    );
    c.push(
        Event::new(Source::Shop, u64::MAX, "stop", "click_timeout", 2000).unwrap(),
        c.start + Duration::from_secs(3),
    );
    c.push(
        Event::performance((Some(f64::NAN), Some(48.0))),
        c.start + Duration::from_secs(4),
    );
    c.push(e, c.start + c.limit);
    c.resolution = Some((0, 300));
    let v = decode(c, Duration::from_secs(200));
    let rows = v["logs"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["run_id"], 1);
    assert_eq!(rows[1]["run_id"], 2);
    assert_eq!(rows[2]["run_id"], 1);
    assert_eq!(rows[0]["elapsed_ms"], 1250);
    assert_eq!(rows[2]["result"], "failure");
    assert_eq!(rows[2]["reason"], "timeout");
    assert_eq!(rows[3]["performance"], json!({"memory_mb":48.0}));
    assert_eq!(v["duration_seconds"], 180);
    assert_eq!(v["environment"]["modules"][0]["win_error"], 5);
    assert!(v["environment"].get("reads").is_none());
    assert!(v["environment"].get("resolution").is_none());
    assert!(!v.to_string().contains("PRIVATE"));
    assert!(!v.to_string().contains(&u64::MAX.to_string()));
    assert!(Event::new(Source::Shop, 1, "private", "", 0).is_none());
}
#[test]
fn debug_independent_and_one_shot() {
    for debug in [false, true] {
        let m = Metrics::default();
        m.active.store(debug, Release);
        let r = &m.recorder;
        m.record_journal(15, "enhanced_incomplete", 50);
        {
            let mut s = r.state.lock().unwrap();
            for invalid in [0, 11] {
                assert!(s.begin(invalid).is_err());
            }
            s.begin(3).unwrap();
            r.live.store(true, Release);
            assert!(s.begin(1).is_err());
            assert!(r.detach(&mut s).is_err());
            assert!(!s.view().can_finish);
            s.capture.as_mut().unwrap().start -= Duration::from_millis(60123);
        }
        m.record_journal(87, "enhanced_ready", 150);
        m.record_journal(91, "secret", 15);
        r.resolution(1920, 1080);
        let mut s = r.state.lock().unwrap();
        assert!(s.view().can_finish);
        let (c, d) = r.detach(&mut s).unwrap();
        assert!(!r.active());
        assert!(r.detach(&mut s).is_err());
        assert!(s.cancel().is_err());
        assert!(s.begin(3).is_err());
        let v = decode(c, d);
        assert_eq!(v["duration_seconds"], 61);
        assert_eq!(v["environment"]["resolution"]["width"], 1920);
        assert_eq!(v["environment"]["reads"][0]["status"], "success");
        assert_eq!(v["logs"].as_array().unwrap().len(), 1);
        assert_eq!(m.active.load(Acquire), debug);
        assert_eq!(
            m.journal_events.lock().unwrap().len(),
            if debug { 2 } else { 0 }
        );
    }
}
#[test]
fn cancellation_and_expiry() {
    let mut s = State::default();
    s.begin(1).unwrap();
    let old = s.id;
    s.cancel().unwrap();
    assert!(s.finish().is_err());
    assert!(s.retry().is_err());
    s.begin(10).unwrap();
    assert_ne!(old, s.id);
    s.capture.as_mut().unwrap().start -= Duration::from_secs(610);
    assert!(s.cancel().is_err());
    let (c, d) = s.finish().unwrap();
    assert_eq!(d, Duration::from_secs(600));
    let v = decode(c, d);
    assert_eq!(v["duration_seconds"], 600);
    assert!(v["logs"].as_array().unwrap().is_empty());
}
#[test]
fn frozen_body_backoff_and_retry_limit() {
    let mut s = State::default();
    let (bytes, _) = Capture::new(1)
        .unwrap()
        .freeze(Duration::from_secs(60), None)
        .unwrap();
    let e = transport::Failure {
        code: "rate_limited",
        message: "限流",
        retry_after: Some(60),
    };
    for _ in 0..2 {
        s.failed(&e, bytes.clone());
        assert!(s.retry().is_err());
        assert!(s.begin(3).is_err());
        assert!(s.view().retry_in.unwrap() >= 60);
        s.retry.as_mut().unwrap().0 = Instant::now();
        assert_eq!(s.retry().unwrap(), bytes);
        assert!(s.retry().is_err());
    }
    s.failed(&e, bytes);
    assert!(s.retry.is_none());
}
#[test]
fn reserve_failures_and_cap_report() {
    let mut c = Capture::new(10).unwrap();
    for id in 1..=20500 {
        c.push(
            Event::new(Source::Shop, id, "start", "", 1).unwrap(),
            c.start + Duration::from_millis(id),
        );
    }
    c.push(
        Event::query(1, "module_snapshot", Some(5), Some(8)),
        c.start + Duration::from_secs(30),
    );
    let v = decode(c, Duration::from_secs(600));
    assert_eq!(v["truncated"], true);
    let logs = v["logs"].as_array().unwrap();
    assert!(logs.len() <= 20000);
    assert_eq!(logs.last().unwrap()["reason"], "access_denied");
}
