//! Local logs and an independent, explicitly requested diagnostic recording.
mod diagnosis;
mod environment;
mod evidence;
mod feed;
mod runtime;
pub(crate) mod recording;
use recording::Source;
pub(crate) mod storage;
pub(crate) use feed::{FeedFrame, FeedTrace};
#[cfg(test)]
mod tests;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{
            AtomicBool, AtomicU64,
            Ordering::{Acquire, Relaxed, Release},
        },
        mpsc::{self, RecvTimeoutError},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};
#[cfg(test)]
pub(crate) use tests::{query_log, reel_log, shop_log};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            GetActiveProcessorCount, GetCurrentProcess, GetProcessTimes, ALL_PROCESSOR_GROUPS,
        },
    },
};

const INTERVAL: Duration = Duration::from_secs(5);
const DISK: &str = "诊断日志写入失败，请检查磁盘空间、日志目录及文件权限";
const PREF: &str = "无法访问调试开关，请检查本地数据目录及权限";
const START: &str = "无法启动诊断线程";
const MISSING: &str = "诊断服务不可用";

macro_rules! labels {
    ($name:ident, $($key:ident => $label:literal),+ $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub(crate) enum $name { $($key),+ }
        impl $name { const LABELS:&'static [&'static str]=&[$($label),+]; }
    }
}
labels!(Feature,Reel=>"reel",Catch=>"catch",Vault=>"vault",Feed=>"feed",Unlock=>"unlock",Dialogue=>"dialogue",Cooking=>"cooking",Experience=>"experience",Capture=>"capture",CookStart=>"cook_start",CookSkip=>"cook_skip",CookQuality=>"cook_quality",CookReward=>"cook_reward",FoodNotice=>"food_notice",Shell=>"shell",Copy=>"copy",Scale=>"scale",UnlockShared=>"unlock_shared",UnlockFallback=>"unlock_fallback",Skip=>"skip",Wgc=>"wgc",Gdi=>"gdi",WgcManual=>"wgc_manual",GdiManual=>"gdi_manual",WgcUnlock=>"wgc_unlock",GdiUnlock=>"gdi_unlock",WgcReel=>"wgc_reel",GdiReel=>"gdi_reel",WgcCooking=>"wgc_cooking",GdiCooking=>"gdi_cooking",WgcShop=>"wgc_shop",GdiShop=>"gdi_shop",ShopItem=>"shop_item",Visit=>"visit",Gather=>"gather",FeedConfirmed=>"feed_confirmed",NvidiaOverlay=>"nvidia_overlay",ToolboxSite=>"toolbox_site",XingjianSite=>"xingjian_site",QqGroup=>"qq_group");
const _: () = assert!(Feature::LABELS.len() <= u64::BITS as usize);
labels!(Reason,Conflict=>"conflict",Stale=>"stale",Focus=>"focus",Blocked=>"blocked",Input=>"input",Cancelled=>"cancelled",Failed=>"failed",NoFood=>"no_food",Busy=>"busy",Timeout=>"timeout",Pointer=>"pointer",Cooldown=>"cooldown",Confirm=>"confirm",Black=>"black",Empty=>"empty",Partial=>"partial",Suppressed=>"suppressed",Init=>"init",Readback=>"readback",RetryLater=>"retry_later",Forced=>"forced",Ingredients=>"ingredients_changed",RewardMissing=>"reward_missing",ClickFailed=>"click_failed",PointCovered=>"point_covered",WindowMoved=>"window_moved",Offscreen=>"offscreen",Obscured=>"obscured",CaptureFailed=>"capture_failed",Incomplete=>"incomplete_frame",NoBanner=>"no_banner",BannerText=>"banner_text",SummaryButton=>"summary_button_uncertain",SummaryConfirm=>"summary_confirm",SummarySuppressed=>"summary_suppressed",ZHeld=>"z_held",FeedWait=>"feed_wait",Consuming=>"consuming",OverlayStyle=>"overlay_style",OverlayBounds=>"overlay_bounds",OverlayAffinity=>"overlay_affinity");

struct Counts {
    hit: AtomicU64,
    sent: AtomicU64,
    dwm_samples: AtomicU64,
    blocked: [AtomicU64; Reason::LABELS.len()],
    // Pack count and sum together so a sample cannot straddle two windows.
    elapsed: AtomicU64,
}
impl Default for Counts {
    fn default() -> Self {
        Self {
            hit: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            dwm_samples: AtomicU64::new(0),
            blocked: std::array::from_fn(|_| AtomicU64::new(0)),
            elapsed: AtomicU64::new(0),
        }
    }
}
const ONE: u64 = 1 << 40;
#[derive(Serialize)]
pub(crate) struct FeedPress {
    pub down_unix_ms: Option<u64>,
    pub up_unix_ms: Option<u64>,
    pub hold_ms: u64,
    pub interval_ms: u64,
    pub actual_hold_ms: Option<u64>,
    pub up_attempts: usize,
    pub interrupted: bool,
}

// Keep visit diagnostics independent from clipboard data and game frames.
pub(crate) fn visit_event(
    run_id: u64,
    step: usize,
    event: &'static str,
    frames: usize,
    hits: usize,
    elapsed: Duration,
    reason: Option<&'static str>,
) {
    metrics().record_visit(run_id, step, event, frames, hits, elapsed, reason);
}
impl Metrics {
    fn record_visit(
        &self,
        run_id: u64,
        step: usize,
        event: &'static str,
        frames: usize,
        hits: usize,
        elapsed: Duration,
        reason: Option<&'static str>,
    ) {
        self.recorder.step(Source::Visit, run_id, event, reason.unwrap_or_default(), elapsed.as_millis() as u64);
        if !self.active.load(Acquire) {
            return;
        }
        self.record_step(&self.visit_events, event, json!({
            "run_id":run_id,"step":step,"event":event,"frames":frames,"hits":hits,"elapsed_ms":elapsed.as_millis(),"reason":reason}));
    }
    fn record_step(&self, queue: &Mutex<Vec<Value>>, event: &str, row: Value) {
        let mut events = queue.lock().unwrap_or_else(|e| e.into_inner());
        self.push_step(&mut events, event, row, |label| {
            matches!(label, "stop" | "complete" | "failed")
        });
    }
    fn push_step(
        &self,
        events: &mut Vec<Value>,
        event: &str,
        mut row: Value,
        terminal: impl Fn(&str) -> bool,
    ) {
        if !self.active.load(Acquire) {
            return;
        }
        if events.len() >= 128 {
            if let Some(i) = events
                .iter()
                .position(|row| !terminal(row["event"].as_str().unwrap_or_default()))
            {
                events.remove(i);
            } else if terminal(event) {
                events.remove(0);
            } else {
                return;
            }
        }
        row["unix_ms"] = json!(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis());
        events.push(row);
    }
    fn record_gather(
        &self,
        id: u64,
        stage: &str,
        event: &str,
        row: usize,
        elapsed: Duration,
        reason: Option<&str>,
    ) {
        self.recorder.step(Source::Gather, id, event, reason.unwrap_or_default(), elapsed.as_millis() as u64);
        if self.active.load(Acquire) {
            self.record_step(
                &self.gather_events,
                event,
                json!({
                "run_id":id, "stage":stage, "event":event, "row":row,
                "elapsed_ms":elapsed.as_millis(), "reason":reason}),
            );
        }
    }
}

pub(crate) fn gather_event(
    id: u64,
    stage: &'static str,
    event: &'static str,
    row: usize,
    elapsed: Duration,
    reason: Option<&'static str>,
) {
    metrics().record_gather(id, stage, event, row, elapsed, reason)
}

pub(crate) fn ingredient_event(
    mode: &'static str,
    slot: usize,
    delta: usize,
    frames: u32,
    elapsed: Duration,
    result: &'static str,
) {
    let m = metrics();
    if !m.active.load(Acquire) {
        return;
    }
    if let Ok(mut events) = m.ingredient_events.try_lock() {
        if events.len() < 64 && m.active.load(Acquire) {
            events.push(json!({"unix_ms":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),"mode":mode,"slot":slot,"difference_bp":delta,"frames":frames,"elapsed_ms":elapsed.as_millis(),"result":result}));
        }
    }
}
pub(crate) fn feed_press(press: FeedPress) {
    metrics().record_feed(press);
}

// The shortcut handler and input worker share one id. Only fixed codes
// and grid positions cross into the diagnostics thread.
#[derive(Clone, Copy)]
pub(crate) struct AltF {
    id: u64,
    start: Instant,
}
impl AltF {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Relaxed),
            start: Instant::now(),
        }
    }
    pub(crate) fn route(self, event: &'static str, reason: &'static str) {
        self.log(0, "route", event, reason);
    }
    pub(crate) fn log(
        self,
        slot: u32,
        stage: &'static str,
        event: &'static str,
        reason: &'static str,
    ) {
        metrics().record_alt_f(self, slot, stage, event, reason);
    }
}
#[derive(Serialize)]
struct AltEvent {
    run_id: u64,
    unix_ms: u128,
    elapsed_ms: u128,
    slot: u32,
    stage: &'static str,
    event: &'static str,
    reason: &'static str,
}
impl AltEvent {
    fn terminal(&self) -> bool {
        matches!(self.event, "stop" | "rejected")
    }
}
impl Metrics {
    fn record_alt_f(
        &self,
        run: AltF,
        slot: u32,
        stage: &'static str,
        event: &'static str,
        reason: &'static str,
    ) {
        self.recorder.step(Source::Hotkey, run.id, event, reason, run.start.elapsed().as_millis() as u64);
        if !self.active.load(Acquire) {
            return;
        }
        let item = AltEvent {
            run_id: run.id,
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            elapsed_ms: run.start.elapsed().as_millis(),
            slot,
            stage,
            event,
            reason,
        };
        // Only a buffer swap on the consumer side. Never serialize or write here.
        let mut events = self.alt_events.lock().unwrap_or_else(|e| e.into_inner());
        if !self.active.load(Acquire) {
            return;
        }
        if events.len() >= 256 {
            if let Some(i) = events.iter().position(|e| !e.terminal()) {
                events.remove(i);
            } else if item.terminal() {
                events.remove(0);
            } else {
                return;
            }
        }
        events.push(item);
    }
}

pub(crate) fn capture_event(
    run_id: u32,
    round: u32,
    elapsed: Duration,
    event: &'static str,
    reason: &'static str,
) {
    metrics().record_capture(run_id, round, elapsed, event, reason)
}

// Only internal stage and reason codes. Neither UI text nor captured content crosses here.
pub(crate) fn capture_step(
    source: &'static str,
    run_id: u64,
    round: u32,
    event: &'static str,
    reason: &'static str,
    elapsed: Duration,
) {
    metrics().record_capture_step(source, run_id, round, event, reason, elapsed)
}

impl Metrics {
    fn record_capture_step(
        &self,
        source: &'static str,
        run_id: u64,
        round: u32,
        event: &'static str,
        reason: &'static str,
        elapsed: Duration,
    ) {
        self.recorder.step(Source::CaptureFlow, run_id, event, reason, elapsed.as_millis() as u64);
        let critical = |label: &str| matches!(label, "timeout" | "stalled" | "failed" | "recovered");
        if critical(event) {
            if let Some(log) = self.runtime.get() {
                log.record(run_id, source, event, reason, elapsed.as_millis() as u64);
            }
        }
        if !self.active.load(Acquire) {
            return;
        }
        let row = json!({
            "source":source, "run_id":run_id, "round":round,
            "event":event, "reason":reason, "elapsed_ms":elapsed.as_millis(),
        });
        // UI and capture workers never wait on each other to publish a trace.
        if let Ok(mut events) = self.capture_flow.try_lock() {
            self.push_step(&mut events, event, row, critical);
        }
    }
}

// A native query can fail before the UI knows which check ran. Never log the PID or path.
#[derive(Clone, Copy)]
pub(crate) struct GameQuery<'a> {
    metrics: &'a Metrics,
    id: u64,
    stage: &'static str,
    start: Instant,
    call: Option<Instant>,
}
impl GameQuery<'static> {
    pub(crate) fn new(stage: &'static str) -> Self {
        Self::with_metrics(metrics(), stage)
    }
}
impl<'a> GameQuery<'a> {
    fn with_metrics(metrics: &'a Metrics, stage: &'static str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = if stage == "game_access" {
            metrics.diagnosis.next_attempt()
        } else {
            NEXT.fetch_add(1, Relaxed)
        };
        Self { metrics, id, stage, start: Instant::now(), call: None }
    }
    #[cfg(any(local_module, test))]
    pub(crate) fn begin_call(self) -> Self {
        Self { call: Some(Instant::now()), ..self }
    }
    // The caller has already captured the return status and (on failure) GetLastError.
    #[cfg(any(local_module, test))]
    pub(crate) fn snapshot_ok(self) {
        let Some(start) = self.call else { return };
        let elapsed = start.elapsed().as_micros() as u64;
        if self.stage != "game_access" { return; }
        self.metrics.recorder.step(Source::Game, self.id, "snapshot", "", elapsed / 1000);
        let Some(access) = self.metrics.diagnosis.snapshot_ok(self.id, elapsed) else { return };
        let total = self.start.elapsed().as_millis() as u64;
        if let Some(log) = self.metrics.runtime.get() {
            log.snapshot_ok(self.id, total, access);
        }
        if self.metrics.active.load(Acquire) {
            self.metrics.record_step(&self.metrics.journal_events, "complete", json!({
                "run_id": self.id, "stage":"environment", "event":"complete",
                "reason":"snapshot_ok", "elapsed_ms":total, "access":access
            }));
        }
    }
    #[cfg(any(local_module, test))]
    pub(crate) fn observed_creation(self, pid: u32, filetime: u64) {
        if let Some(ms) = (filetime / 10_000).checked_sub(11_644_473_600_000) {
            self.metrics.diagnosis.created(self.id, pid, ms);
        }
    }
    pub(crate) fn verified_image(self, pid: u32, path: &std::path::Path) {
        if self.stage == "game_access" && self.metrics.diagnosis.verified(self.id, pid) {
            if let Some(log) = self.metrics.runtime.get() {
                log.observe_image(pid, path);
            }
        }
    }
    pub(crate) fn failed(self, step: &'static str, code: Option<u32>) {
        self.metrics.record_game_query_error(self, step, code);
    }
}
impl Metrics {
    fn record_game_query_error(&self, query: GameQuery<'_>, step: &'static str, code: Option<u32>) {
        if !matches!(query.stage, "game_folder" | "game_access") || !matches!((step, code),
            ("open_query" | "query_path" | "process_snapshot" | "open_process"
                | "module_snapshot" | "process_times", Some(_))
            | ("image_mismatch" | "missing_parent", None)
        ) {
            return;
        }
        let call_us = query.call.map(|start| start.elapsed().as_micros() as u64);
        self.recorder.query(query.id, step, code, call_us.map(|us| us / 1000));
        let elapsed = query.start.elapsed().as_millis() as u64;
        let (failure, access) = if query.stage == "game_access" {
            let (failure, access) = self.diagnosis.fail(query.id, step, code, call_us);
            (Some(failure), access)
        } else { (None, None) };
        if let Some(log) = self.runtime.get() {
            log.game_query_error(query, step, code, elapsed, failure, access);
        }
        if self.active.load(Acquire) {
            let mut row = json!({
                "run_id": query.id, "stage": query.stage, "event": "failed",
                "reason": step, "elapsed_ms": elapsed,
            });
            if let Some(code) = code {
                row["win32"] = json!(code);
            }
            if let Some(failure) = failure {
                row["cause"] = json!(failure.cause);
                row["consecutive"] = json!(failure.consecutive);
                if let Some(us) = failure.call_us { row["call_us"] = json!(us); }
                if let Some(a) = access { row["access"] = json!(a); }
            }
            self.record_step(&self.journal_events, "failed", row);
        }
    }
    fn record_capture(
        &self,
        run_id: u32,
        round: u32,
        elapsed: Duration,
        event: &'static str,
        reason: &'static str,
    ) {
        self.recorder.step(Source::Capture, run_id.into(), event, reason, elapsed.as_millis() as u64);
        if reason.ends_with("_failed") || reason.ends_with("_timeout") {
            if let Some(log) = self.runtime.get() {
                log.record(run_id.into(), "alt_w", "failed", reason, elapsed.as_millis() as u64);
            }
        }
        if self.active.load(Acquire) {
            self.record_step(
                &self.capture_events,
                event,
                json!({
                    "run_id": run_id, "round": round, "elapsed_ms": elapsed.as_millis(),
                    "event": event, "reason": reason,
                }),
            );
        }
    }
}

// A reminder can wait on the same condition for many timer ticks. Keep only transitions.
pub(crate) struct ImportantRun {
    id: u64,
    start: Instant,
    last: Option<(&'static str, &'static str)>,
}
impl ImportantRun {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { id: NEXT.fetch_add(1, Relaxed), start: Instant::now(), last: None }
    }
    pub(crate) fn log(&mut self, event: &'static str, reason: &'static str) {
        self.record(metrics(), event, reason);
    }
    fn record(&mut self, m: &Metrics, event: &'static str, reason: &'static str) {
        if (!m.active.load(Acquire) && !m.recorder.active()) || self.last == Some((event, reason)) {
            return;
        }
        m.recorder.step(Source::Fertilizer, self.id, event, reason, self.start.elapsed().as_millis() as u64);
        if !m.active.load(Acquire) { return; }
        self.last = Some((event, reason));
        m.record_step(&m.important_events, event, json!({
            "run_id": self.id, "stage": "fertilizer", "event": event,
            "reason": reason, "elapsed_ms": self.start.elapsed().as_millis()
        }));
    }
}

// Only aggregate coverage counts, never names, IDs or mark values.
#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct SyncCoverage {
    verified: u32,
    outside: u32,
    missing: u32,
    unresolved: u32,
}
#[tauri::command]
pub(crate) fn journal_event(run_id: u64, action: &str, elapsed_ms: u64, coverage: Option<SyncCoverage>) {
    metrics().record_journal_detail(run_id, action, elapsed_ms, coverage);
}
impl Metrics {
    #[cfg(test)]
    fn record_journal(&self, run_id: u64, action: &str, elapsed_ms: u64) {
        self.record_journal_detail(run_id, action, elapsed_ms, None);
    }
    fn record_journal_detail(&self, run_id: u64, action: &str, elapsed_ms: u64, coverage: Option<SyncCoverage>) {
        let (stage, event) = match action {
            "unlock_unresolved" | "unlock_wait_pair" => ("unlock", "applied"),
            "unlock_saved" | "unlock_existing" => ("unlock", "complete"),
            "unlock_failed" => ("unlock", "failed"),
            "unlock_expired" => ("unlock", "stop"),
            "enhanced_compare_start" => ("environment", "start"),
            "enhanced_compare_done" => ("environment", "complete"),
            "enhanced_compare_cancelled" | "enhanced_compare_stale" => ("environment", "stop"),
            "enhanced_compare_invalid" | "enhanced_compare_timeout" => ("environment", "failed"),
            "logs_open" => ("logs", "start"),
            "logs_requested" => ("logs", "complete"),
            "logs_open_failed" => ("logs", "failed"),
            "account_load" | "account_daily" | "account_reminder" => ("account", "start"),
            "account_migrated" | "account_saved_uid" | "account_player" => ("account", "applied"),
            "account_saved" | "account_loaded" => ("account", "complete"),
            "account_unbound" | "account_stale" | "account_pending" | "account_game_missing" | "account_blocked" => ("account", "stop"),
            "account_read_failed" | "account_write_failed" | "account_schedule_failed" => ("account", "failed"),
            "enhanced_master_load" | "enhanced_master_enable" | "enhanced_master_disable"
            | "enhanced_master_switch" => ("enhanced_master", "start"),
            "enhanced_master_restore" | "enhanced_master_saved" | "enhanced_master_pending"
            | "enhanced_master_player" => ("enhanced_master", "applied"),
            "enhanced_master_off" | "enhanced_master_restored" => ("enhanced_master", "complete"),
            "enhanced_master_read_failed" | "enhanced_master_write_failed" => ("enhanced_master", "failed"),
            "enhanced_grant_start" | "enhanced_grant_enable" | "enhanced_grant_daily"
            | "enhanced_grant_retry" | "enhanced_grant_recheck" => ("tracking_access", "start"),
            "enhanced_grant_fallback" => ("tracking_access", "applied"),
            "enhanced_grant_allowed" => ("tracking_access", "complete"),
            "enhanced_grant_denied" | "enhanced_grant_expired" | "enhanced_grant_unbound"
            | "enhanced_grant_boundary" | "enhanced_grant_timeout" | "enhanced_grant_network"
            | "enhanced_grant_failed" => ("tracking_access", "stop"),
            "enhanced_panel_opening" | "enhanced_panel_hotkey_pressed" => ("local_panel", "start"),
            "enhanced_panel_hotkey_ready" | "enhanced_panel_hotkey_released" => ("local_panel", "complete"),
            "enhanced_panel_hotkey_conflict" | "enhanced_panel_hotkey_failed"
            | "enhanced_panel_hotkey_ignored" | "enhanced_panel_hotkey_busy"
            | "enhanced_panel_hotkey_background" | "enhanced_panel_hotkey_blocked"
            | "enhanced_panel_hotkey_rejected" => ("local_panel", "stop"),
            "enhanced_panel_available" | "enhanced_panel_preferences" | "enhanced_panel_waiting"
            | "enhanced_panel_hold" | "enhanced_panel_recovered"
            | "enhanced_panel_ready" | "enhanced_panel_copy" | "enhanced_panel_lookup"
            | "enhanced_panel_resolved" | "enhanced_panel_unavailable" => ("local_panel", "applied"),
            "enhanced_panel_opened" | "enhanced_panel_closed" | "enhanced_panel_absent"
            | "enhanced_panel_creature_copy" => ("local_panel", "complete"),
            "enhanced_panel_failed" | "enhanced_panel_invalid" | "enhanced_panel_storage"
            | "enhanced_panel_creature_invalid" | "enhanced_panel_creature_copy_failed"
            | "enhanced_panel_cancelled" | "enhanced_panel_rejected" | "enhanced_panel_timeout"
            | "enhanced_panel_stale" | "enhanced_panel_copy_failed" => ("local_panel", "stop"),
            "enhanced_site_start" => ("journal_site", "start"),
            "enhanced_site_open" => ("journal_site", "applied"),
            "enhanced_site_requested" => ("journal_site", "complete"),
            "enhanced_site_empty" | "enhanced_site_stale" => ("journal_site", "stop"),
            "enhanced_site_browser" | "enhanced_site_invalid" => ("journal_site", "failed"),
            "enhanced_need_gold" | "enhanced_need_purple" => ("creature_need", "start"),
            "enhanced_need_binding" | "enhanced_need_preview" | "enhanced_need_subset"
            | "enhanced_need_all" | "enhanced_need_post" => ("creature_need", "applied"),
            "enhanced_need_saved" | "enhanced_need_partial" | "enhanced_need_existing"
            | "enhanced_need_empty" => ("creature_need", "complete"),
            "enhanced_need_sent" => ("creature_need_group", "complete"),
            "enhanced_need_failed" | "enhanced_need_unknown_delivery" => ("creature_need_group", "failed"),
            "enhanced_need_blocked" | "enhanced_need_unmatched" | "enhanced_need_cancelled"
            | "enhanced_need_stale" | "enhanced_need_pending" | "enhanced_need_uid"
            | "enhanced_need_unbound" | "enhanced_need_invalid_binding"
            | "enhanced_need_tracking_refresh" | "enhanced_need_rate_limited" => ("creature_need", "stop"),
            "enhanced_need_recipient_unavailable" | "enhanced_need_timeout" | "enhanced_need_request_timeout"
            | "enhanced_need_internal_error" | "enhanced_need_not_found" | "enhanced_need_method_not_allowed"
            | "enhanced_need_invalid_request" | "enhanced_need_network" | "enhanced_need_unknown"
            | "enhanced_need_storage" | "enhanced_need_busy" => ("creature_need", "failed"),
            "enhanced_help_scan" | "enhanced_help_prepare" => ("creature_help", "start"),
            "enhanced_help_post" => ("creature_help", "applied"),
            "enhanced_help_unmatched" | "enhanced_help_suppressed" | "enhanced_help_sent"
            | "enhanced_help_self_skipped" | "enhanced_help_skip_self_on" | "enhanced_help_skip_self_off"
            | "enhanced_help_unchanged" | "enhanced_help_on" | "enhanced_help_off" => ("creature_help", "complete"),
            "enhanced_help_stale" | "enhanced_help_deferred" | "enhanced_help_disabled"
            | "enhanced_help_owner_missing" | "enhanced_help_cancelled" => ("creature_help", "stop"),
            "enhanced_help_failed" | "enhanced_help_scan_failed"
            | "enhanced_help_storage" | "enhanced_help_server_denied" => ("creature_help", "failed"),
            "enhanced_track_scan" | "enhanced_track_on" => ("tracking", "start"),
            "enhanced_track_preferences" | "enhanced_track_alert" | "enhanced_track_map_changed"
            | "enhanced_track_skip_self_on" | "enhanced_track_skip_self_off"
            | "enhanced_track_banner_set" | "enhanced_track_banner_clear"
            | "enhanced_track_deferred" | "enhanced_track_resumed"
            | "enhanced_track_gold_on" | "enhanced_track_gold_off" | "enhanced_track_gold_hit"
            | "enhanced_track_owner_uid" | "enhanced_track_owner_code" => ("tracking", "applied"),
            "enhanced_track_owner_missing" | "enhanced_track_banner_failed" => ("tracking", "stop"),
            "enhanced_track_sent" | "enhanced_track_unchanged" | "enhanced_track_suppressed"
            | "enhanced_track_self_skipped"
            | "enhanced_track_skipped" | "enhanced_track_off" | "enhanced_track_individual_seen" => ("tracking", "complete"),
            "enhanced_account_changed" | "enhanced_journal_mismatch" => ("enhanced", "stop"),
            "enhanced_sync_wait" | "enhanced_sync_resumed"
            | "enhanced_market_wait" | "enhanced_market_resumed" => ("enhanced", "applied"),
            "enhanced_sync_wait_timeout" | "enhanced_market_wait_timeout" => ("enhanced", "stop"),
            "enhanced_fruit_plan" | "enhanced_fruit_refresh" | "enhanced_fruit_sync" | "enhanced_fruit_auto_sync"
            | "enhanced_fruit_select" | "enhanced_fruit_cached" => ("fruit", "start"),
            "enhanced_fruit_wait" | "enhanced_fruit_field" | "enhanced_fruit_bag"
            | "enhanced_fruit_auto_on" | "enhanced_fruit_auto_off"
            | "enhanced_fruit_tree" | "enhanced_fruit_visit" | "enhanced_fruit_tree_read" | "enhanced_fruit_shop_seeds"
            | "enhanced_fruit_tree_missing" | "enhanced_fruit_level_read" | "enhanced_fruit_level_missing"
            | "enhanced_fruit_level_page" | "enhanced_fruit_bag_missing" | "enhanced_fruit_plots_missing" | "enhanced_fruit_field_count"
            | "enhanced_fruit_planting" | "enhanced_fruit_rules" | "enhanced_fruit_field_stock" | "enhanced_fruit_harvest" | "enhanced_fruit_rotation"
            | "enhanced_fruit_dye" | "enhanced_fruit_hold" | "enhanced_fruit_journal" | "enhanced_fruit_handled" => ("fruit", "applied"),
            "enhanced_fruit_background" | "enhanced_fruit_loaded" | "enhanced_fruit_saved" | "enhanced_fruit_levels_saved" | "enhanced_fruit_synced"
            | "enhanced_fruit_fast" | "enhanced_fruit_collect" | "enhanced_fruit_crystal"
            | "enhanced_fruit_balance" | "enhanced_fruit_open" | "enhanced_fruit_unchanged" => ("fruit", "complete"),
            "enhanced_fruit_skipped" | "enhanced_fruit_empty" | "enhanced_fruit_need_levels" | "enhanced_fruit_level" | "enhanced_fruit_cancelled" | "enhanced_fruit_wait_timeout" | "enhanced_visiting"
            | "enhanced_fruit_busy" | "enhanced_fruit_unreadable" => ("fruit", "stop"),
            "enhanced_fruit_failed" | "enhanced_fruit_storage" => ("fruit", "failed"),
            "enhanced_inventory_open" | "enhanced_inventory_refresh" => ("inventory", "start"),
            "enhanced_inventory_wait" | "enhanced_inventory_resumed"
            | "enhanced_inventory_read" | "enhanced_inventory_unlabeled" => ("inventory", "applied"),
            "enhanced_inventory_loaded" => ("inventory", "complete"),
            "enhanced_inventory_cancelled" | "enhanced_inventory_wait_timeout" => ("inventory", "stop"),
            "enhanced_inventory_failed" => ("inventory", "failed"),
            "enhanced_history_open" => ("upload_history", "start"),
            "enhanced_history_owner_uid" | "enhanced_history_owner_code"
            | "enhanced_history_owner_missing" => ("upload_history", "applied"),
            "enhanced_history_saved" | "enhanced_history_loaded" | "enhanced_history_empty" => ("upload_history", "complete"),
            "enhanced_history_read_failed" | "enhanced_history_write_failed" => ("upload_history", "failed"),
            "enhanced_qq_verify" | "enhanced_qq_preview" => ("qq", "start"),
            "enhanced_qq_verified" | "enhanced_qq_offline" | "enhanced_qq_unchanged"
            | "enhanced_qq_saved" | "enhanced_qq_unbound" => ("qq", "complete"),
            "enhanced_qq_pending" | "enhanced_qq_compared" | "enhanced_qq_sync_post"
            | "enhanced_qq_extras" | "enhanced_qq_marks_only" | "enhanced_qq_fallback" => ("qq", "applied"),
            "enhanced_qq_conflict" | "enhanced_qq_invalid_binding" => ("qq", "stop"),
            "enhanced_qq_prompt" | "enhanced_qq_toggle" | "enhanced_qq_due" => ("qq", "start"),
            "enhanced_qq_encode" | "enhanced_qq_bind_post" | "enhanced_qq_issued"
            | "enhanced_qq_copied" | "enhanced_qq_notify_post" => ("qq", "applied"),
            "enhanced_qq_user_confirmed" | "enhanced_qq_on" | "enhanced_qq_off"
            | "enhanced_qq_sent" | "enhanced_qq_account_changed" => ("qq", "complete"),
            "enhanced_qq_copy_failed" | "enhanced_qq_save_failed" => ("qq", "failed"),
            "enhanced_qq_cancelled" | "enhanced_qq_expired" | "enhanced_qq_listener_failed"
            | "enhanced_qq_uid" | "enhanced_qq_profile" | "enhanced_qq_journal"
            | "enhanced_qq_changed" | "enhanced_qq_storage" | "enhanced_qq_disabled" | "enhanced_qq_busy"
            | "enhanced_qq_invalid_request" | "enhanced_qq_invalid_backup" | "enhanced_qq_outdated_bot"
            | "enhanced_qq_payload_too_large" | "enhanced_qq_unsupported_media_type"
            | "enhanced_qq_not_found" | "enhanced_qq_method_not_allowed"
            | "enhanced_qq_recipient_unavailable" | "enhanced_qq_rate_limited"
            | "enhanced_qq_codes_exhausted" | "enhanced_qq_bot_offline"
            | "enhanced_qq_network" | "enhanced_qq_request_timeout" | "enhanced_qq_timeout"
            | "enhanced_qq_internal_error" | "enhanced_qq_send_failed"
            | "enhanced_qq_send_timeout" | "enhanced_qq_unknown" => ("qq", "stop"),
            "enhanced_prompt" | "enhanced_sync" | "enhanced_poll" => ("enhanced", "start"),
            "enhanced_ready" | "enhanced_disabled" | "enhanced_saved" | "enhanced_done"
            | "enhanced_unchanged" | "enhanced_preferences" => ("enhanced", "complete"),
            "enhanced_notice_progress" | "enhanced_notice_result" | "enhanced_notice_failed"
            | "enhanced_notice_unchanged" | "enhanced_notice_world" | "enhanced_notice_deferred"
            => ("enhanced_notice", "applied"),
            "enhanced_preview" | "enhanced_confirm" | "enhanced_home" | "enhanced_visit"
            | "enhanced_sync_visit" | "enhanced_sync_home"
            | "enhanced_score_verified" | "enhanced_score_missing"
            | "enhanced_groups_verified" | "enhanced_groups_missing"
            | "enhanced_scope_verified" | "enhanced_scope_missing"
            | "enhanced_missing_code" | "enhanced_crops" | "enhanced_shop" | "enhanced_consignments"
            | "enhanced_shop_filtered" | "enhanced_shop_common"
            | "enhanced_read_manual" | "enhanced_read_start" | "enhanced_read_switch"
            | "enhanced_read_timer" | "enhanced_read_retry" | "enhanced_watch_stable" | "enhanced_identity_fallback"
            | "enhanced_world_post" | "enhanced_world_relay" | "enhanced_sold" | "enhanced_received" | "enhanced_skipped" => ("enhanced", "applied"),
            "enhanced_cancelled" | "enhanced_changed" | "enhanced_incomplete" | "enhanced_busy"
            | "enhanced_layout" | "enhanced_profile" | "enhanced_multiple"
            | "enhanced_access" | "enhanced_missing" | "enhanced_code" | "enhanced_world"
            | "enhanced_invalid" | "enhanced_timeout" | "enhanced_limited" | "enhanced_unknown"
            | "enhanced_network" | "enhanced_conflict" | "enhanced_loading" | "enhanced_failed"
            | "enhanced_storage" | "enhanced_unavailable" => ("enhanced", "stop"),
            "settings_personal" | "settings_general" | "settings_shortcuts" | "settings_about" => {
                ("settings", "complete")
            }
            "radiant_filter"
            | "hybrids_open"
            | "hybrids_search"
            | "hybrids_filter"
            | "hybrids_all"
            | "atlas_sort_default"
            | "atlas_sort_quality_desc"
            | "atlas_sort_quality_asc"
            | "atlas_sort_name_asc"
            | "atlas_sort_region"
            | "atlas_sort_name_desc"
            | "atlas_sort_progress_desc"
            | "atlas_sort_progress_asc"
            | "atlas_sort_stamina_desc"
            | "atlas_sort_stamina_asc"
            | "atlas_quality_full"
            | "atlas_quality_partial"
            | "atlas_quality_missing" => ("browse", "complete"),
            "hybrids_empty" => ("browse", "stop"),
            "badge_max" | "badge_perfect" => ("badge", "start"),
            "badge_saved" => ("badge", "complete"),
            "badge_unsaved" | "badge_stale" => ("badge", "stop"),
            "preview" => ("reset", "start"),
            "atlas" | "all" => ("reset", "confirmed"),
            "daily" | "reminder" | "schedule" | "journal" => ("reset", "applied"),
            "cancelled" | "unreadable" | "changed" | "busy" => ("reset", "stop"),
            "daily_failed" | "reminder_failed" | "schedule_failed" | "journal_failed" => {
                ("reset", "stop")
            }
            "rollback_failed" | "restored" => ("rollback", "stop"),
            "saved" => ("reset", "complete"),
            _ => return,
        };
        // Only known action codes can reach either log. Never pass coverage or UI text to runtime.
        self.recorder.step(Source::Journal, run_id, event, action, elapsed_ms);
        let changed = self.diagnosis.observe(action);
        if let Some(log) = self.runtime.get() {
            if changed {
                log.access_boundary(run_id, action, elapsed_ms);
            }
            log.journal(run_id, stage, event, action, elapsed_ms);
        }
        if !self.active.load(Acquire) {
            return;
        }
        let mut entry = json!({
            "run_id":run_id,"stage":stage,"event":event,"reason":action,"elapsed_ms":elapsed_ms
        });
        if action == "enhanced_preview" {
            if let Some(counts) = coverage {
                entry["coverage"] = json!(counts);
            }
        }
        self.record_step(&self.journal_events, event, entry);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ShopRun<'a> {
    metrics: &'a Metrics,
    id: u64,
    start: Instant,
}
#[derive(Clone, Copy, Default)]
pub(crate) struct ShopStep {
    pub stage: &'static str,
    pub item: Option<usize>,
    pub batch: u32,
    pub expected: u32,
    pub done: u32,
}
impl ShopRun<'static> {
    pub(crate) fn new() -> Self {
        Self::with_metrics(metrics())
    }
}
impl<'a> ShopRun<'a> {
    fn with_metrics(metrics: &'a Metrics) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            metrics,
            id: NEXT.fetch_add(1, Relaxed),
            start: Instant::now(),
        }
    }
    pub(crate) fn reject(self, reason: &'static str) {
        self.log(
            ShopStep {
                stage: "start",
                ..Default::default()
            },
            "stop",
            reason,
        );
    }
    pub(crate) fn log(self, step: ShopStep, event: &'static str, reason: &'static str) {
        self.metrics.recorder.step(Source::Shop, self.id, event, reason, self.start.elapsed().as_millis() as u64);
        if !self.metrics.active.load(Acquire) {
            return;
        }
        self.metrics.record_step(
            &self.metrics.shop_events,
            event,
            json!({
                "run_id": self.id, "elapsed_ms": self.start.elapsed().as_millis(),
                "stage": step.stage, "item": step.item, "batch": step.batch,
                "expected": step.expected, "done": step.done, "event": event, "reason": reason,
            }),
        );
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ReelRun<'a> {
    metrics: &'a Metrics,
    id: u64,
    start: Instant,
}
#[derive(Serialize)]
struct ReelEvent {
    run_id: u64,
    unix_ms: u128,
    elapsed_ms: u128,
    event: &'static str,
    reason: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    since_input_ms: Option<u128>,
    frame_age_ms: u128,
    #[serde(flatten)]
    timing: Option<ReelTiming>,
}
#[derive(Serialize)]
struct ReelTiming {
    read_us: u128,
    scale_us: u128,
    detect_us: u128,
}
impl ReelRun<'static> {
    pub(crate) fn new() -> Self {
        Self::with_metrics(metrics())
    }
}
impl<'a> ReelRun<'a> {
    fn with_metrics(metrics: &'a Metrics) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            metrics,
            id: NEXT.fetch_add(1, Relaxed),
            start: Instant::now(),
        }
    }
    pub(crate) fn log(
        self,
        event: &'static str,
        reason: &'static str,
        interval: Duration,
        age: Duration,
    ) {
        self.record(event, reason, Some(interval), age, None);
    }
    pub(crate) fn slow_frame(
        self,
        age: Duration,
        read: Duration,
        scale: Duration,
        detect: Duration,
    ) {
        self.record(
            "slow_frame",
            "vision",
            None,
            age,
            Some(ReelTiming {
                read_us: read.as_micros(),
                scale_us: scale.as_micros(),
                detect_us: detect.as_micros(),
            }),
        );
    }
    fn record(
        self,
        event: &'static str,
        reason: &'static str,
        interval: Option<Duration>,
        age: Duration,
        timing: Option<ReelTiming>,
    ) {
        self.metrics.recorder.step(Source::Reel, self.id, event, reason, self.start.elapsed().as_millis() as u64);
        if !self.metrics.active.load(Acquire) {
            return;
        }
        let Ok(mut events) = self.metrics.reel_events.try_lock() else {
            return;
        };
        if !self.metrics.active.load(Acquire) {
            return;
        }
        // Leave capacity for terminal causes even during noisy color changes.
        if events.len() >= 512 {
            if !matches!(event, "end" | "rejected") {
                return;
            }
            let i = events
                .iter()
                .position(|v| !matches!(v.event, "end" | "rejected"))
                .unwrap_or(0);
            events.remove(i);
        }
        events.push(ReelEvent {
            run_id: self.id,
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            elapsed_ms: self.start.elapsed().as_millis(),
            event,
            reason,
            since_input_ms: interval.map(|d| d.as_millis()),
            frame_age_ms: age.as_millis(),
            timing,
        });
    }
}

// No image data or window identifiers. Only keep failed or retried requests.
#[derive(Default, Serialize, Clone, Copy)]
pub(crate) struct WgcTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<&'static str>,
    pub event_waits: u32,
    pub event_signals: u32,
    pub gpu_waits: u32,
    pub max_wake_delay_us: u64,
    pub queued_age_us: Option<u64>,
    pub frame_gap_us: Option<u64>,
    pub prefetch_us: u64,
    pub consecutive_misses: u32,
    pub rebuild: bool,
    pub empty_polls: u32,
    pub drained: u32,
    pub rejected_time: u32,
    pub gpu_busy: u32,
    pub fresh_at_us: Option<u64>,
    pub submitted_at_us: Option<u64>,
    pub mapped_at_us: Option<u64>,
    pub max_call_us: u64,
    pub max_sleep_us: u64,
}
impl WgcTrace {
    pub(crate) fn finish(
        self,
        feature: Feature,
        result: Option<Reason>,
        retry: bool,
        elapsed: Duration,
    ) {
        metrics().record_wgc(feature, result, retry, elapsed, self);
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            runtime: OnceLock::new(),
            recorder: Default::default(),
            diagnosis: Default::default(),
            wgc_events: Mutex::default(),
            reel_events: Mutex::default(),
            alt_events: Mutex::default(),
            visit_events: Mutex::default(),
            shop_events: Mutex::default(),
            capture_events: Mutex::default(),
            capture_flow: Mutex::default(),
            journal_events: Mutex::default(),
            important_events: Mutex::default(),
            distribution: Mutex::default(),
            gather_events: Mutex::default(),
            ingredient_events: Mutex::default(),
            feed_presses: Mutex::default(),
            feed_events: Mutex::default(),
            active: AtomicBool::new(false),
            switches: AtomicU64::new(0),
            size: AtomicU64::new(0),
            counts: std::array::from_fn(|_| Counts::default()),
        }
    }
}
struct Metrics {
    recorder: recording::Recorder,
    runtime: OnceLock<runtime::Log>,
    diagnosis: diagnosis::Tracker,
    wgc_events: Mutex<Vec<(Feature, Value)>>,
    reel_events: Mutex<Vec<ReelEvent>>,
    alt_events: Mutex<Vec<AltEvent>>,
    visit_events: Mutex<Vec<Value>>,
    shop_events: Mutex<Vec<Value>>,
    capture_events: Mutex<Vec<Value>>,
    capture_flow: Mutex<Vec<Value>>,
    journal_events: Mutex<Vec<Value>>,
    important_events: Mutex<Vec<Value>>,
    distribution: Mutex<Vec<Value>>,
    gather_events: Mutex<Vec<Value>>,
    ingredient_events: Mutex<Vec<Value>>,
    feed_presses: Mutex<Vec<FeedPress>>,
    feed_events: Mutex<Vec<feed::Event>>,
    active: AtomicBool,
    switches: AtomicU64,
    size: AtomicU64,
    counts: [Counts; Feature::LABELS.len()],
}
static METRICS: OnceLock<Arc<Metrics>> = OnceLock::new();
fn metrics() -> &'static Arc<Metrics> {
    METRICS.get_or_init(Default::default)
}
pub(crate) fn is_enabled() -> bool {
    metrics().active.load(Acquire) || metrics().recorder.active()
}
fn count(f: Feature, add: impl FnOnce(&Counts)) {
    let m = metrics();
    if m.active.load(Acquire) {
        add(&m.counts[f as usize]);
    }
}
pub(crate) fn hit(f: Feature) {
    count(f, |c| {
        c.hit.fetch_add(1, Relaxed);
    });
}
pub(crate) fn sent(f: Feature) {
    count(f, |c| {
        c.sent.fetch_add(1, Relaxed);
    });
}
pub(crate) fn blocked(f: Feature, r: Reason) {
    if matches!(r, Reason::Failed | Reason::Timeout | Reason::Input | Reason::ClickFailed | Reason::CaptureFailed | Reason::Init | Reason::Readback) {
        let source = match f {
            Feature::Reel | Feature::Catch => Source::Reel,
            Feature::NvidiaOverlay => Source::Overlay,
            Feature::Gather => Source::Gather,
            Feature::ShopItem => Source::Shop,
            Feature::Feed | Feature::FeedConfirmed => Source::Feed,
            _ if matches!(r, Reason::CaptureFailed) || matches!(f, Feature::Capture) || Feature::LABELS[f as usize].starts_with("wgc") || Feature::LABELS[f as usize].starts_with("gdi") => Source::Capture,
            _ => Source::Diagnostics,
        };
        metrics().recorder.step(source, 0, if r == Reason::Timeout { "timeout" } else { "failed" }, "", 0);
        if let Some(log) = metrics().runtime.get() {
            log.record(0, Feature::LABELS[f as usize], "failed", Reason::LABELS[r as usize], 0);
        }
    }
    count(f, |c| {
        c.blocked[r as usize].fetch_add(1, Relaxed);
    });
}
pub(crate) fn nvidia_overlay(decision: Result<(), Reason>) {
    metrics().record_nvidia_overlay(decision);
}
pub(crate) fn website(feature: Feature, accepted: bool) {
    metrics().record_website(feature, accepted);
}
pub(crate) fn timing(f: Feature, d: Duration) {
    count(f, |c| {
        c.elapsed
            .fetch_add(ONE + d.as_micros().min(60_000_000) as u64, Relaxed);
    });
}
pub(crate) fn resolution(w: u32, h: u32) {
    metrics().recorder.resolution(w, h);
    if metrics().active.load(Acquire) {
        metrics().size.store((w as u64) << 32 | h as u64, Relaxed);
    }
}
// Keep current switches, including changes made before diagnostics was enabled.
pub(crate) fn enabled(f: Feature, on: bool) {
    let bit = 1u64 << (f as usize);
    if on {
        metrics().switches.fetch_or(bit, Relaxed);
    } else {
        metrics().switches.fetch_and(!bit, Relaxed);
    }
}
impl Metrics {
    fn record_website(&self, feature: Feature, accepted: bool) {
        if self.active.load(Acquire) {
            let counts = &self.counts[feature as usize];
            counts.hit.fetch_add(1, Relaxed);
            // Shell acceptance cannot tell us whether the page loaded or a user joined.
            let result = if accepted {
                &counts.sent
            } else {
                &counts.blocked[Reason::Failed as usize]
            };
            result.fetch_add(1, Relaxed);
        }
    }

    fn record_nvidia_overlay(&self, decision: Result<(), Reason>) {
        if self.active.load(Acquire) {
            let counts = &self.counts[Feature::NvidiaOverlay as usize];
            let counter = match decision {
                Ok(()) => &counts.hit,
                Err(reason) => &counts.blocked[reason as usize],
            };
            counter.fetch_add(1, Relaxed);
        }
    }

    fn record_wgc(
        &self,
        feature: Feature,
        result: Option<Reason>,
        retry: bool,
        elapsed: Duration,
        trace: WgcTrace,
    ) {
        if !self.active.load(Acquire) {
            return;
        }
        if result.is_none() {
            if trace.geometry == Some("dwm_content") {
                self.counts[feature as usize]
                    .dwm_samples
                    .fetch_add(1, Relaxed);
            }
            if !retry {
                return;
            }
        }
        if let Ok(mut events) = self.wgc_events.try_lock() {
            if events.len() < 32 && self.active.load(Acquire) {
                events.push((feature,json!({
                    "unix_ms":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
                    "result":result.map_or("recovered",|r|Reason::LABELS[r as usize]),
                    "retry":retry,"elapsed_us":elapsed.as_micros(),"trace":trace
                })));
            }
        }
    }
    fn record_feed(&self, press: FeedPress) {
        if !self.active.load(Acquire) {
            return;
        }
        let mut presses = self.feed_presses.lock().unwrap();
        if self.active.load(Acquire) && presses.len() < 4096 {
            presses.push(press);
        }
    }
    fn drain(&self) -> Value {
        let mut out = json!({});
        for (&name, c) in Feature::LABELS.iter().zip(&self.counts) {
            let hit = c.hit.swap(0, Relaxed);
            let sent = c.sent.swap(0, Relaxed);
            let dwm_samples = c.dwm_samples.swap(0, Relaxed);
            let t = c.elapsed.swap(0, Relaxed);
            let mut reasons = json!({});
            for (&kind, v) in Reason::LABELS.iter().zip(&c.blocked) {
                let n = v.swap(0, Relaxed);
                if n > 0 {
                    reasons[kind] = json!(n);
                }
            }
            if hit > 0
                || sent > 0
                || dwm_samples > 0
                || t > 0
                || reasons.as_object().is_some_and(|map| !map.is_empty())
            {
                let n = t / ONE;
                out[name] = json!({"hit":hit,"sent":sent,"blocked":reasons,"samples":n,"mean_us":(t%ONE).checked_div(n)});
                if dwm_samples > 0 {
                    out[name]["dwm_samples"] = json!(dwm_samples);
                }
            }
        }
        let events = std::mem::take(&mut *self.wgc_events.lock().unwrap());
        for (feature, event) in events {
            let slot = &mut out[Feature::LABELS[feature as usize]]["events"];
            if slot.is_null() {
                *slot = json!([]);
            }
            if let Some(items) = slot.as_array_mut() {
                items.push(event);
            }
        }
        let events = std::mem::take(&mut *self.reel_events.lock().unwrap());
        if !events.is_empty() {
            let phases = |reason: &str| {
                events
                    .iter()
                    .filter(|e| e.event == "signal" && e.reason == reason)
                    .count()
            };
            out["reel"]["yellow_phases"] = json!(phases("yellow"));
            out["reel"]["red_phases"] = json!(phases("red"));
            out["reel"]["unknown_phases"] = json!(phases("unknown"));
            out["reel"]["events"] = json!(events);
        }
        let alt = std::mem::take(&mut *self.alt_events.lock().unwrap_or_else(|e| e.into_inner()));
        let (routes, bag): (Vec<_>, Vec<_>) = alt.into_iter().partition(|e| e.stage == "route");
        if !routes.is_empty() {
            out["alt_f"]["events"] = json!(routes);
        }
        if !bag.is_empty() {
            out["backpack"]["events"] = json!(bag);
        }
        let visits =
            std::mem::take(&mut *self.visit_events.lock().unwrap_or_else(|e| e.into_inner()));
        if !visits.is_empty() {
            out["visit"]["events"] = Value::Array(visits);
        }
        let shop = std::mem::take(&mut *self.shop_events.lock().unwrap_or_else(|e| e.into_inner()));
        if !shop.is_empty() {
            out["shop_buy"]["events"] = Value::Array(shop);
        }
        let capture = std::mem::take(
            &mut *self
                .capture_events
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        if !capture.is_empty() {
            out["alt_w"]["events"] = Value::Array(capture);
        }
        let flow = std::mem::take(&mut *self.capture_flow.lock().unwrap_or_else(|e| e.into_inner()));
        if !flow.is_empty() {
            out["capture_flow"]["events"] = Value::Array(flow);
        }
        let journal = std::mem::take(
            &mut *self
                .journal_events
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        if !journal.is_empty() {
            out["journal"]["events"] = Value::Array(journal);
        }
        let important = std::mem::take(
            &mut *self.important_events.lock().unwrap_or_else(|e| e.into_inner()),
        );
        if !important.is_empty() {
            out["important"]["events"] = Value::Array(important);
        }
        let gather =
            std::mem::take(&mut *self.gather_events.lock().unwrap_or_else(|e| e.into_inner()));
        if !gather.is_empty() {
            out["gather"]["events"] = Value::Array(gather);
        }
        let distribution =
            std::mem::take(&mut *self.distribution.lock().unwrap_or_else(|e| e.into_inner()));
        if !distribution.is_empty() {
            out["distribution"]["events"] = Value::Array(distribution);
        }
        let ingredients = std::mem::take(&mut *self.ingredient_events.lock().unwrap());
        if !ingredients.is_empty() {
            out["cooking"]["ingredients"] = Value::Array(ingredients);
        }
        let presses = std::mem::take(&mut *self.feed_presses.lock().unwrap());
        if !presses.is_empty() {
            out["feed"]["presses"] = json!(presses);
        }
        let events = std::mem::take(&mut *self.feed_events.lock().unwrap());
        if !events.is_empty() {
            out["feed"]["events"] = json!(events);
        }
        out
    }
}

#[derive(Serialize, Default, Clone, Copy)]
pub(crate) struct Status {
    enabled: bool,
    error: &'static str,
    cpu: Option<f64>,
    memory: Option<f64>,
}
#[derive(Default)]
struct Sampler {
    previous: Option<(Instant, u64)>,
}
fn round(x: f64) -> f64 {
    (x * 100.).round() / 100.
}
impl Sampler {
    fn sample(&mut self) -> (Option<f64>, Option<f64>) {
        unsafe {
            let proc = GetCurrentProcess();
            let mut usage = PROCESS_MEMORY_COUNTERS::default();
            let memory = (K32GetProcessMemoryInfo(
                proc,
                &mut usage,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ) != 0)
                .then(|| round(usage.WorkingSetSize as f64 / 1048576.));
            let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
            let cores = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS);
            if cores == 0
                || GetProcessTimes(proc, &mut start, &mut end, &mut kernel, &mut user) == 0
            {
                self.previous = None;
                return (None, memory);
            }
            let ticks = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
            let total = ticks(kernel) + ticks(user);
            let now = Instant::now();
            let cpu = self
                .previous
                .replace((now, total))
                .and_then(|(then, last)| {
                    let seconds = now.duration_since(then).as_secs_f64();
                    let delta = total.checked_sub(last)?;
                    (seconds > 0.).then(|| {
                        round((delta as f64 / (100_000. * seconds * cores as f64)).min(100.))
                    })
                });
            (cpu, memory)
        }
    }
}
struct Writer {
    sampler: Sampler,
    storage: storage::Logs,
    previous: Instant,
}
impl Writer {
    fn record(
        &mut self,
        kind: &'static str,
        metrics: &Metrics,
        status: &Mutex<Status>,
    ) -> std::io::Result<()> {
        let (cpu, memory) = self.sampler.sample();
        let dimensions = metrics.size.load(Relaxed);
        let mask = metrics.switches.load(Relaxed);
        let enabled: Vec<_> = Feature::LABELS
            .iter()
            .enumerate()
            .filter_map(|(i, &name)| (mask & (1 << i) != 0).then_some(name))
            .collect();
        let now = Instant::now();
        let elapsed = now.duration_since(self.previous).as_millis();
        self.previous = now;
        let mut sample = json!({"event":kind,"unix_ms":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),"version":env!("CARGO_PKG_VERSION"),"elapsed_ms":elapsed,"cpu_percent":cpu,"working_set_mib":memory,"resolution":(dimensions!=0).then_some([dimensions>>32,dimensions&0xffff_ffff]),"enabled":enabled,"actions":metrics.drain()});
        if let Some(env) = diagnosis::cached_environment(metrics) {
            if kind == "start" || sample["actions"]["journal"]["events"].as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["stage"] == "game_access" || r["stage"] == "environment")) {
                sample["environment"] = json!(env);
            }
        }
        let mut line = serde_json::to_vec(&sample)?;
        line.push(b'\n');
        self.storage.write(&line, kind == "stop")?;
        if evidence::retain_incidents(&mut sample) {
            let mut incident = serde_json::to_vec(&sample)?;
            incident.push(b'\n');
            self.storage.write_incident(&incident, kind == "stop")?;
        }
        let mut s = status.lock().unwrap();
        s.cpu = cpu;
        s.memory = memory;
        Ok(())
    }
}
// The switch represents the persisted choice. If that choice cannot be cleared,
// leave the switch on so the user can retry disabling it, but stop sampling.
fn failed_write(root: &std::path::Path, status: &Mutex<Status>) {
    let retained = storage::mark(root, false).is_err();
    let mut s = status.lock().unwrap();
    s.enabled = retained;
    s.cpu = None;
    s.memory = None;
    s.error = if retained {
        "写入失败，采样已停止。无法清除开关，重启后可能再次启用，请重试关闭"
    } else {
        DISK
    };
}
struct Worker {
    stop: mpsc::SyncSender<()>,
    join: thread::JoinHandle<()>,
}
struct Service {
    root: Option<PathBuf>,
    status: Arc<Mutex<Status>>,
    metrics: Arc<Metrics>,
    worker: Option<Worker>,
    closed: bool,
}
impl Service {
    fn new(root: Option<PathBuf>, metrics: Arc<Metrics>) -> Self {
        let mut this = Self {
            root,
            status: Default::default(),
            metrics,
            worker: None,
            closed: false,
        };
        match this.root.as_ref().and_then(|p| storage::marked(p).ok()) {
            Some(true) => {
                this.start();
                if !this.status().enabled {
                    if let Some(path) = &this.root {
                        failed_write(path, &this.status);
                    }
                }
            }
            Some(false) => (),
            None => this.status.lock().unwrap().error = PREF,
        }
        this
    }
    fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }
    fn start(&mut self) {
        let Some(root) = &self.root else { return };
        let Ok(storage) = storage::Logs::new(root) else {
            self.status.lock().unwrap().error = DISK;
            return;
        };
        let mut writer = Writer {
            storage,
            sampler: Sampler::default(),
            previous: Instant::now(),
        };
        self.metrics.size.store(0, Relaxed);
        self.metrics.drain();
        if writer.record("start", &self.metrics, &self.status).is_err() {
            self.status.lock().unwrap().error = DISK;
            return;
        }
        let root = root.clone();
        let (tx, rx) = mpsc::sync_channel(0);
        let metrics = self.metrics.clone();
        let status = self.status.clone();
        self.status.lock().unwrap().enabled = true;
        self.metrics.active.store(true, Release);
        let join = thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || loop {
                let stopping = !matches!(rx.recv_timeout(INTERVAL), Err(RecvTimeoutError::Timeout));
                if writer
                    .record(if stopping { "stop" } else { "sample" }, &metrics, &status)
                    .is_err()
                {
                    metrics.active.store(false, Release);
                    failed_write(&root, &status);
                    break;
                }
                if stopping {
                    break;
                }
            });
        match join {
            Ok(join) => self.worker = Some(Worker { stop: tx, join }),
            Err(_) => {
                self.metrics.active.store(false, Release);
                *self.status.lock().unwrap() = Status {
                    error: START,
                    ..Default::default()
                };
            }
        }
    }
    fn stop(&mut self) {
        self.metrics.active.store(false, Release);
        if let Some(worker) = self.worker.take() {
            drop(worker.stop);
            if worker.join.join().is_err() {
                self.status.lock().unwrap().error = DISK;
            }
        }
        let mut s = self.status.lock().unwrap();
        s.enabled = false;
        s.cpu = None;
        s.memory = None;
    }
    fn set(&mut self, on: bool) -> Status {
        if self.closed {
            return self.status();
        }
        let Some(path) = self.root.clone() else {
            return self.status();
        };
        if self.status().enabled == on && self.status().error.is_empty() {
            return self.status();
        }
        self.status.lock().unwrap().error = "";
        self.stop();
        if !on {
            if storage::mark(&path, false).is_err() {
                failed_write(&path, &self.status);
            }
        } else if storage::mark(&path, true).is_err() {
            self.status.lock().unwrap().error = PREF;
        } else {
            self.start();
            if !self.status().enabled {
                failed_write(&path, &self.status);
            }
        }
        self.status()
    }
}
static SERVICE: OnceLock<Mutex<Service>> = OnceLock::new();
pub(crate) fn init(app: &AppHandle) {
    let id = &app.config().identifier;
    let valid = if cfg!(feature = "update-test") {
        id.starts_with("im.pid.xbgd.toolbox.test.")
    } else {
        id == "im.pid.xbgd.toolbox"
    };
    let root = app
        .path()
        .app_local_data_dir()
        .ok()
        .filter(|p| valid && p.file_name() == Some(id.as_ref()));
    SERVICE.get_or_init(|| {
        metrics().runtime.get_or_init(|| runtime::Log::start(root.clone()));
        Mutex::new(Service::new(root, metrics().clone()))
    });
}
pub(crate) fn shutdown() {
    metrics().recorder.shutdown();
    if let Some(service) = SERVICE.get() {
        let mut s = service.lock().unwrap();
        s.closed = true;
        s.stop();
    }
    if let Some(log) = metrics().runtime.get() {
        log.stop();
    }
}
fn with_runtime_status(mut status: Status) -> Status {
    if status.error.is_empty() && metrics().runtime.get().is_some_and(runtime::Log::failed) {
        status.error = "运行日志写入失败，请检查磁盘空间和日志目录权限";
    }
    status
}
#[tauri::command]
pub(crate) fn diagnostics_status() -> Status {
    SERVICE
        .get()
        .map(|s| with_runtime_status(s.lock().unwrap().status()))
        .unwrap_or(Status {
            error: MISSING,
            ..Default::default()
        })
}
#[tauri::command]
pub(crate) fn diagnostics_set(enabled: bool) -> Status {
    SERVICE
        .get()
        .map(|s| with_runtime_status(s.lock().unwrap().set(enabled)))
        .unwrap_or(Status {
            error: MISSING,
            ..Default::default()
        })
}
#[tauri::command]
pub(crate) async fn diagnostics_environment(
    window: tauri::WebviewWindow,
) -> Result<diagnosis::Report, &'static str> {
    if window.label() != "main" {
        return Err(MISSING);
    }
    tauri::async_runtime::spawn_blocking(|| diagnosis::inspect(metrics()))
        .await
        .map_err(|_| MISSING)
}
#[tauri::command]
pub(crate) async fn diagnostics_open(window: tauri::WebviewWindow) -> Result<(), &'static str> {
    if window.label() != "main" {
        return Err(MISSING);
    }
    tauri::async_runtime::spawn_blocking(|| {
        open_logs(metrics(), || {
            let root = SERVICE.get().and_then(|s| s.lock().unwrap().root.clone()).ok_or(MISSING)?;
            storage::open(&root).map_err(|_| "无法打开本地日志目录")
        })
    }).await.map_err(|_| MISSING)?
}
fn open_logs(m: &Metrics, open: impl FnOnce() -> Result<(), &'static str>) -> Result<(), &'static str> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Relaxed);
    let start = Instant::now();
    m.record_journal_detail(id, "logs_open", 0, None);
    if let Some(log) = m.runtime.get() {
        log.flush();
    }
    let result = open();
    let action = if result.is_ok() { "logs_requested" } else { "logs_open_failed" };
    m.record_journal_detail(id, action, start.elapsed().as_millis() as u64, None);
    result
}

#[derive(Clone, Copy)]
pub(crate) struct Distribution {
    id: u64,
    operation: &'static str,
    start: Instant,
}
impl Distribution {
    pub(crate) fn new(operation: &'static str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let run = Self {
            id: NEXT.fetch_add(1, Relaxed),
            operation,
            start: Instant::now(),
        };
        run.log("start", "request", "started", 0);
        run
    }
    pub(crate) fn log(
        self,
        event: &'static str,
        stage: &'static str,
        reason: &'static str,
        value: u64,
    ) {
        self.record(metrics(), event, stage, reason, value);
    }
    fn record(
        self,
        m: &Metrics,
        event: &'static str,
        stage: &'static str,
        reason: &'static str,
        value: u64,
    ) {
        m.recorder.step(Source::Distribution, self.id, event, reason, self.start.elapsed().as_millis() as u64);
        if event == "stop" {
            if let Some(log) = m.runtime.get() {
                log.record(self.id, self.operation, event, reason, self.start.elapsed().as_millis() as u64);
            }
        }
        if m.active.load(Acquire) {
            let row = json!({
                "run_id": self.id, "operation": self.operation,
                "event": event, "stage": stage, "reason": reason,
                "value": value, "elapsed_ms": self.start.elapsed().as_millis()
            });
            m.record_step(&m.distribution, event, row);
        }
    }
    pub(crate) fn finish<T>(self, result: &Result<T, String>, stage: &'static str) {
        match result {
            Ok(_) => self.log("complete", stage, "ok", 0),
            Err(e) => self.log("stop", stage, Self::reason(e), 0),
        }
    }
    pub(crate) fn reason(e: &str) -> &'static str {
        match e {
            "分发请求超时" => "timeout",
            "分发节点限流" => "rate_limit",
            "分发节点文件不可用" => "not_found",
            "分发连接失败" | "分发节点响应异常" => "network",
            "正在安装更新" | "正在下载或安装更新" => "busy",
            "所选下载节点或文件已变化，请重新检查更新" => "node_changed",
            _ if e.starts_with("无法创建临时文件") => "storage",
            _ if e.contains("签名") => "signature",
            _ if e.contains("摘要")
                || e.contains("SHA-256")
                || e.contains("大小")
                || e.contains("过大") =>
            {
                "integrity"
            }
            _ if e.contains("修订") => "revision",
            _ if e.contains("版本") || e.contains("旧版") || e.contains("结构") => "version",
            _ if e.contains("缓存") || e.contains("写入") => "storage",
            _ => "unavailable",
        }
    }
}
