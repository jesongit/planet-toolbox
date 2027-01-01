//! Projection onto ZBot v1. Never serialize a local log row or a free-form field.
use super::*;
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;

const MAX_EVENTS: usize = 20_000;
const MAX_BYTES: usize = 5 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::diagnostics) enum Source {
    Visit,
    Gather,
    Capture,
    CaptureFlow,
    Journal,
    Game,
    Feed,
    Reel,
    Shop,
    Fertilizer,
    Hotkey,
    Distribution,
    Diagnostics,
    Overlay,
}
impl Source {
    fn feature(self) -> &'static str {
        match self {
            Self::Visit => "world",
            Self::Gather | Self::Fertilizer => "farming",
            Self::Capture | Self::CaptureFlow => "capture",
            Self::Game => "tracking",
            Self::Feed | Self::Shop => "automation",
            Self::Reel => "fishing",
            Self::Journal => "journal",
            Self::Hotkey => "hotkey",
            Self::Distribution => "network",
            Self::Diagnostics => "diagnostics",
            Self::Overlay => "overlay",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Event {
    pub source: Source,
    id: u64,
    feature: &'static str,
    phase: &'static str,
    event: &'static str,
    result: &'static str,
    reason: Option<&'static str>,
    code: Option<u32>,
    duration: Option<u64>,
    cpu: Option<f64>,
    memory: Option<f64>,
    ms: u64,
    count: u32,
}
impl Event {
    pub fn new(source: Source, id: u64, kind: &str, why: &str, ms: u64) -> Option<Self> {
        let (phase, event, result) = match kind {
            "timeout" | "stalled" => ("running", "timeout", "failure"),
            "cancel" | "cancelled" => ("stop", "cancel", "cancelled"),
            "failed" | "error" => ("stop", "error", "failure"),
            "stop" | "end" | "rejected" if why.ends_with("cancelled") || why == "manual_stop" => {
                ("stop", "cancel", "cancelled")
            }
            "stop" | "end" | "rejected" if why.contains("timeout") => {
                ("stop", "timeout", "failure")
            }
            "stop" | "end" | "rejected"
                if why.ends_with("failed")
                    || why.ends_with("_network")
                    || why.ends_with("_rate_limited")
                    || matches!(
                        why,
                        "enhanced_access" | "enhanced_incomplete" | "enhanced_unavailable"
                    )
                    || matches!(
                        why,
                        "network"
                            | "storage"
                            | "integrity"
                            | "signature"
                            | "unavailable"
                            | "rate_limit"
                            | "not_found"
                    ) =>
            {
                ("stop", "error", "failure")
            }
            "stop" | "rejected" | "skip" | "skipped" | "move_skipped" => {
                ("stop", "skip", "skipped")
            }
            "plan" | "search" | "close_check" => ("running", "check", "success"),
            "sent" | "request" => ("running", "request", "success"),
            "start" | "begin" => ("start", "start", "success"),
            "finish" | "complete" | "recovered" => ("stop", "finish", "success"),
            "read" => ("running", "read", "success"),
            "snapshot" => ("running", "snapshot", "success"),
            "retry" | "retry_icon" => ("running", "retry", "success"),
            "applied" | "confirmed" | "check" | "sample" | "progress" | "observed" | "accepted"
            | "transition" | "change" | "listed" => ("running", "sample", "success"),
            _ => return None,
        };
        let reason = match (result, why) {
            ("success", _) => None,
            ("cancelled", _) => Some("cancelled"),
            _ if event == "timeout" || why.ends_with("timeout") => Some("timeout"),
            (_, "network") => Some("network_error"),
            _ if why.ends_with("_network") => Some("network_error"),
            _ if why.ends_with("_rate_limited") => Some("rate_limited"),
            (_, "rate_limit") => Some("rate_limited"),
            (_, "enhanced_incomplete") => Some("read_failed"),
            (_, "not_found") => Some("not_found"),
            (_, "busy") => Some("busy"),
            (_, "unavailable") => Some("unavailable"),
            _ if why.ends_with("read_failed") => Some("read_failed"),
            _ if why.ends_with("write_failed") => Some("write_failed"),
            _ => None,
        };
        let mut feature = source.feature();
        let mut event = event;
        if source == Source::Journal {
            if why.starts_with("enhanced_qq_") {
                feature = "binding";
            } else if why.starts_with("enhanced_track") {
                feature = "tracking";
            } else if why.starts_with("enhanced_fruit_") {
                feature = "farming";
            } else if why.starts_with("logs_") || why.starts_with("enhanced_compare_") {
                feature = "diagnostics";
            } else if why.starts_with("enhanced_") {
                feature = "world";
            }
            if matches!(
                why,
                "enhanced_ready"
                    | "enhanced_watch_stable"
                    | "enhanced_preview"
                    | "enhanced_home"
                    | "enhanced_visit"
                    | "enhanced_done"
                    | "enhanced_incomplete"
            ) {
                event = "read";
                feature = "tracking";
            }
        }
        Some(Self {
            source,
            id,
            feature,
            phase,
            event,
            result,
            reason,
            code: None,
            duration: (ms <= 600000).then_some(ms),
            cpu: None,
            memory: None,
            ms: 0,
            count: 1,
        })
    }
    pub fn query(id: u64, step: &str, code: Option<u32>, duration: Option<u64>) -> Self {
        let mut e = Self::new(Source::Game, id, "failed", "", 0).unwrap();
        e.event = match step {
            "module_snapshot" => "snapshot",
            _ => "check",
        };
        e.phase = "running";
        e.duration = duration.filter(|&n| n <= 600000);
        e.code = code;
        e.reason = match code {
            Some(5) => Some("access_denied"),
            Some(2 | 3) => Some("not_found"),
            Some(8 | 14) => Some("out_of_memory"),
            Some(_) => Some("win32_error"),
            None => None,
        };
        e
    }
    pub fn performance((cpu, memory): (Option<f64>, Option<f64>)) -> Self {
        let mut e = Self::new(Source::Diagnostics, 0, "sample", "", 0).unwrap();
        e.duration = None;
        e.cpu = cpu.filter(|v| (0.0..=100.0).contains(v));
        e.memory = memory.filter(|v| (0.0..=1048576.0).contains(v));
        e
    }
    fn evidence(&self) -> Value {
        let mut v = json!({"status":self.result});
        if let Some(code) = self.code {
            v["win_error"] = json!(code);
        }
        if let Some(reason) = self.reason {
            v["reason"] = json!(reason);
        }
        v
    }
    fn row(&self, start: OffsetDateTime, id: usize) -> Value {
        let mut v = json!({"run_id":id,"timestamp":stamp(start,self.ms),"elapsed_ms":self.ms,"feature":self.feature,"phase":self.phase,"event":self.event,"result":self.result});
        if let Some(code) = self.code {
            v["win_error"] = json!(code);
        }
        if let Some(reason) = self.reason {
            v["reason"] = json!(reason);
        }
        if let Some(d) = self.duration {
            v["duration_ms"] = json!(d);
        }
        if self.count > 1 {
            v["count"] = json!(self.count);
        }
        if let Some(cpu) = self.cpu {
            v["performance"]["cpu_percent"] = json!(cpu);
        }
        if let Some(memory) = self.memory {
            v["performance"]["memory_mb"] = json!(memory);
        }
        v
    }
}
fn stamp(start: OffsetDateTime, ms: u64) -> String {
    let t = start + Duration::from_millis(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}
fn version() -> Option<&'static str> {
    let v = env!("CARGO_PKG_VERSION").split(['-', '+']).next()?;
    ((2..=4).contains(&v.split('.').count())
        && v.split('.')
            .all(|s| (1..=7).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())))
    .then_some(v)
}
fn environment(game: Option<[u16; 4]>) -> Value {
    use windows_sys::Win32::System::SystemInformation::{GetNativeSystemInfo, SYSTEM_INFO};
    let mut env = json!({"app_version":version().unwrap()});
    if let Some(arch) = match std::env::consts::ARCH {
        "x86_64" => Some("x64"),
        "x86" => Some("x86"),
        "aarch64" => Some("arm64"),
        _ => None,
    } {
        env["app_arch"] = json!(arch);
    }
    let mut info = SYSTEM_INFO::default();
    unsafe { GetNativeSystemInfo(&mut info) };
    let arch = match unsafe { info.Anonymous.Anonymous.wProcessorArchitecture } {
        0 => Some("x86"),
        9 => Some("x64"),
        12 => Some("arm64"),
        _ => None,
    };
    if let Some(a) = arch {
        env["system_arch"] = json!(a);
    }
    if let Some([a, b, c]) = environment::windows_version() {
        env["windows_version"] = json!(format!("{a}.{b}.{c}"));
    }
    if let Some(admin) = environment::elevated() {
        env["is_admin"] = json!(admin);
    }
    if let Some([a, b, c, d]) = game {
        env["game_version"] = json!(format!("{a}.{b}.{c}.{d}"));
    }
    env
}

pub(super) struct Capture {
    pub start: Instant,
    pub limit: Duration,
    clock: OffsetDateTime,
    uuid: Uuid,
    events: Vec<Event>,
    pub resolution: Option<(u32, u32)>,
    snapshot: Option<Event>,
    read: Option<Event>,
    pub truncated: bool,
}
impl Capture {
    pub fn new(minutes: u8) -> Result<Self, &'static str> {
        if !(1..=10).contains(&minutes) || version().is_none() {
            return Err("录制时长或版本无效");
        }
        let clock = OffsetDateTime::now_utc();
        if !(1970..=9998).contains(&clock.year()) {
            return Err("请检查系统时间");
        }
        Ok(Self {
            clock,
            uuid: Uuid::new_v4(),
            start: Instant::now(),
            limit: Duration::from_secs(minutes as u64 * 60),
            events: Vec::new(),
            resolution: None,
            snapshot: None,
            read: None,
            truncated: false,
        })
    }
    pub fn push(&mut self, mut e: Event, at: Instant) {
        let Some(elapsed) = at.checked_duration_since(self.start) else {
            return;
        };
        if elapsed >= self.limit {
            return;
        }
        e.ms = elapsed.as_millis() as u64;
        match e.event {
            "snapshot" => self.snapshot = Some(e),
            "read" => self.read = Some(e),
            _ => {}
        }
        if let Some(last) = self.events.last_mut() {
            if e.id == 0
                && e.source != Source::Diagnostics
                && last.source == e.source
                && last.id == 0
                && last.result == e.result
                && last.reason == e.reason
                && last.event == e.event
                && last.ms / 1000 == e.ms / 1000
                && last.count < 999999
            {
                last.count += 1;
                return;
            }
        }
        // Keep space for failures and their context; producers never format JSON or wait for I/O.
        if self.events.len() >= MAX_EVENTS
            || (self.events.len() >= MAX_EVENTS - 2000
                && e.result != "failure"
                && self
                    .events
                    .last()
                    .is_some_and(|last| last.result != "failure"))
        {
            self.truncated = true;
            return;
        }
        self.events.push(e);
    }
    pub fn freeze(self, elapsed: Duration, game: Option<[u16; 4]>) -> Option<(Vec<u8>, bool)> {
        let ms = elapsed.min(self.limit).as_millis() as u64;
        if ms < 60000 {
            return None;
        }
        let mut env = environment(game);
        if let Some((w @ 1..=32768, h @ 1..=32768)) = self.resolution {
            env["resolution"] = json!({"width":w,"height":h});
        }
        if let Some(s) = self.snapshot {
            let mut v = s.evidence();
            v["name"] = json!("game");
            env["modules"] = json!([v]);
        }
        if let Some(s) = self.read {
            let mut v = s.evidence();
            v["module"] = json!("game");
            env["reads"] = json!([v]);
        }
        let mut body = json!({
            "schema_version":1, "request_id":self.uuid.to_string(), "app_version":version()?,
            "started_at":stamp(self.clock,0), "ended_at":stamp(self.clock,ms),
            "duration_seconds":ms.div_ceil(1000), "truncated":self.truncated, "environment":env, "logs":[]
        });
        let mut ids = HashMap::new();
        let mut rows = Vec::with_capacity(self.events.len());
        let mut size = serde_json::to_vec(&body).ok()?.len();
        for e in &self.events {
            let next = ids.len() + 1;
            let id = if e.id == 0 {
                0
            } else {
                *ids.entry((e.source, e.id)).or_insert(next)
            };
            let row = e.row(self.clock, id);
            let bytes = serde_json::to_vec(&row).ok()?.len() + 1;
            size += bytes;
            rows.push((row, bytes));
        }
        if size > MAX_BYTES {
            body["truncated"] = json!(true);
            for priority in 0..3 {
                for (i, (row, bytes)) in rows.iter_mut().enumerate().rev() {
                    if size <= MAX_BYTES {
                        break;
                    }
                    let failure =
                        |j: usize| self.events.get(j).is_some_and(|e| e.result == "failure");
                    let rank = if failure(i) {
                        2
                    } else if failure(i.saturating_sub(1)) || failure(i + 1) {
                        1
                    } else {
                        0
                    };
                    if rank == priority {
                        size -= *bytes;
                        *row = Value::Null;
                    }
                }
            }
        }
        let truncated = body["truncated"].as_bool()?;
        body["logs"] = Value::Array(
            rows.into_iter()
                .filter_map(|(v, _)| (!v.is_null()).then_some(v))
                .collect(),
        );
        let bytes = serde_json::to_vec(&body).ok()?;
        (bytes.len() <= MAX_BYTES).then_some((bytes, truncated))
    }
}
