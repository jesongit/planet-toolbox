//! One capture session per consumer. A live action never combines evidence
//! from two different backends. Fallback is opt-in and scoped to the failing use.
use super::*;
use crate::diagnostics::storage::{leaf, optional, pin_directory};
use crate::{
    diagnostics::{self as diag, Feature, Reason},
    timing::capture::{self as limits, WGC_FRAME_WAIT, WGC_RETRY},
};
use std::{
    io::{self, Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

// Persist only the explicit opt-in. The one-shot CLI override and generations
// never go on disk. The default before setup (including tests) is WGC only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct GdiPolicy {
    pub enabled: bool,
    pub forced: bool,
    pub readable: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Policy(u64);
impl Policy {
    const ENABLED: u64 = 1;
    const FORCED: u64 = 2;
    const INVALID: u64 = 4;
    fn initial(saved: io::Result<bool>, forced: bool) -> Self {
        let flags = match saved {
            Ok(true) => Self::ENABLED,
            Ok(false) => 0,
            Err(_) => Self::INVALID,
        };
        Self(flags | if forced { Self::FORCED } else { 0 })
    }
    fn status(self) -> GdiPolicy {
        GdiPolicy {
            enabled: self.0 & Self::ENABLED != 0,
            forced: self.0 & Self::FORCED != 0,
            readable: self.0 & Self::INVALID == 0,
        }
    }
    fn allowed(self) -> bool {
        self.0 & (Self::ENABLED | Self::FORCED) != 0
    }
    fn changed(self, enabled: bool) -> Self {
        if self.status().enabled == enabled {
            return self;
        }
        // Even off -> on between two reads invalidates the old GDI session.
        Self(self.0.wrapping_add(8) ^ Self::ENABLED)
    }
    fn current() -> Self {
        Self(POLICY.load(Ordering::Acquire))
    }
    fn accepts(self, session: Self) -> bool {
        self.allowed() && self == session
    }
}
static POLICY: AtomicU64 = AtomicU64::new(0);
static SAVE: Mutex<()> = Mutex::new(());

pub(crate) fn gdi_policy() -> GdiPolicy {
    Policy::current().status()
}

// Separate from tools.json so earlier releases can still restore their settings.
fn preference(root: &Path, change: Option<bool>) -> io::Result<bool> {
    let write = change.is_some();
    let Some(_app) = optional(pin_directory(root, write, FILE_SHARE_READ))? else {
        return if write {
            Err(io::ErrorKind::NotFound.into())
        } else {
            Ok(false)
        };
    };
    let dir = root.join("settings");
    let Some(_settings) = optional(pin_directory(
        &dir,
        write,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    ))?
    else {
        return if write {
            Err(io::ErrorKind::NotFound.into())
        } else {
            Ok(false)
        };
    };
    let path = dir.join("gdi-fallback.json");
    let existing = if let Some(file) = optional(leaf(&path, FILE_GENERIC_READ, false))? {
        let mut bytes = Vec::new();
        file.take(6).read_to_end(&mut bytes)?;
        Some(match bytes.as_slice() {
            b"true" => true,
            b"false" => false,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        })
    } else {
        None
    };
    let Some(enabled) = change else {
        return Ok(existing.unwrap_or(false));
    };
    let mut next = tempfile::NamedTempFile::new_in(&dir)?;
    next.write_all(if enabled { b"true" } else { b"false" })?;
    next.as_file().sync_all()?;
    if existing.is_some() {
        next.persist(path).map_err(|e| e.error)?;
    } else {
        next.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(enabled)
}
fn setting(app: &AppHandle, value: Option<bool>) -> io::Result<bool> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| io::ErrorKind::NotFound)?;
    if root.file_name() != Some(app.config().identifier.as_ref()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    preference(&root, value)
}
pub(crate) fn init(app: &AppHandle) {
    let forced = std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--capture-gdi");
    let policy = Policy::initial(setting(app, None), forced);
    POLICY.store(policy.0, Ordering::Release);
}
#[tauri::command]
pub(crate) fn gdi_status(window: WebviewWindow) -> Result<GdiPolicy, String> {
    if window.label() != "main" {
        return Err("仅主窗口可读取采集设置".into());
    }
    Ok(gdi_policy())
}
#[tauri::command]
pub(crate) fn gdi_set(window: WebviewWindow, enabled: bool) -> Result<GdiPolicy, String> {
    if window.label() != "main" {
        return Err("仅主窗口可更改采集设置".into());
    }
    let _save = SAVE.lock().map_err(|_| "采集设置保存已暂停")?;
    let old = Policy::current();
    if old.status().forced {
        return Err("本次已强制使用 GDI，请正常启动后修改".into());
    }
    if !old.status().readable {
        return Err("无法读取 GDI 备用设置，已保留原文件".into());
    }
    let next = old.changed(enabled);
    if next != old {
        setting(window.app_handle(), Some(enabled))
            .map_err(|_| "无法保存 GDI 备用设置，请检查文件权限和磁盘空间")?;
        POLICY.store(next.0, Ordering::Release);
    }
    Ok(next.status())
}

#[derive(Clone, Copy)]
pub(crate) enum Use {
    Manual,
    Realtime,
    Unlock,
    Reel,
    Cooking,
    Shop,
    Tree,
}
impl Use {
    // The existing realtime source serves four named workers. Use the same
    // classification for diagnostics and isolation, never for permission.
    fn resolve(self, worker: Option<&str>) -> Self {
        match (self, worker) {
            (Self::Realtime, Some("tree-hud")) => Self::Tree,
            (Self::Realtime, Some("cooking")) => Self::Cooking,
            (Self::Realtime, Some("shop-buy")) => Self::Shop,
            _ => self,
        }
    }
    fn labels(self) -> (Feature, Feature) {
        match self {
            Self::Manual => (Feature::WgcManual, Feature::GdiManual),
            Self::Realtime => (Feature::Wgc, Feature::Gdi),
            Self::Tree => (Feature::WgcTree, Feature::GdiTree),
            Self::Cooking => (Feature::WgcCooking, Feature::GdiCooking),
            Self::Shop => (Feature::WgcShop, Feature::GdiShop),
            Self::Reel => (Feature::WgcReel, Feature::GdiReel),
            Self::Unlock => (Feature::WgcUnlock, Feature::GdiUnlock),
        }
    }
}

// A temporarily slow full-frame stream must not force the independent reel
// camera into two consecutive slow 4K BitBlts inside its 180 ms watchdog.
type Retry = Option<(Policy, Instant)>;
static RETRY_AT: [Mutex<Retry>; 7] = [const { Mutex::new(None) }; 7];
fn skip_wgc(policy: Policy, now: Instant, retry: Retry) -> Option<Reason> {
    if policy.status().forced {
        Some(Reason::Forced)
    } else if retry.is_some_and(|(session, t)| policy.accepts(session) && now < t) {
        Some(Reason::RetryLater)
    } else {
        None
    }
}
impl Use {
    fn budget(self) -> Duration {
        match self {
            Self::Cooking => limits::WGC_COOK_WAIT,
            Self::Manual => limits::WGC_MANUAL_WAIT,
            Self::Shop => limits::WGC_SHOP_WAIT,
            Self::Unlock => limits::WGC_UNLOCK_WAIT,
            _ => WGC_FRAME_WAIT,
        }
    }
    fn deadline(self, start: Instant, received: Option<Instant>) -> Instant {
        let end = start + self.budget();
        match received {
            Some(t) if self.budget() > WGC_FRAME_WAIT && t >= start && t <= end => {
                end.max(t + limits::WGC_READBACK)
            }
            _ => end,
        }
    }
}
fn observation_boundary(begin: Instant, now: Instant) -> Instant {
    // Scheduler jitter must never increase the maximum accepted frame age.
    begin
        .max(
            now.checked_sub(crate::timing::assist::IDLE_INTERVAL)
                .unwrap_or(now),
        )
        .min(now)
}
fn fresh(start: Instant, captured: Instant, now: Instant, deadline: Instant) -> bool {
    captured >= start && captured <= now && now <= deadline
}
fn blank(bytes: &[u8]) -> bool {
    bytes
        .chunks_exact(4)
        .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0)
}

#[derive(Default)]
enum Backend {
    #[default]
    Pending,
    Wgc(wgc::Engine),
    Gdi(Policy, ScreenDib),
    Stopped,
}
#[derive(Default)]
pub(crate) struct WindowReader {
    backend: Backend,
    pixels: Vec<u8>,
    delivered: bool,
    retrying_sample: bool,
    misses: u32,
    rebuild_pending: bool,
    last_rebuild: Option<Instant>,
    prepared: Option<Instant>,
}
const STOPPED: &str = "WGC 采集中断，已停止当前操作，请稍后重试";
const REVOKED: &str = "GDI 备用设置已变化，已停止当前采集，请重试";

impl WindowReader {
    fn fallback(&mut self, usage: Use, reason: Reason, policy: Policy) -> Result<(), &'static str> {
        diag::blocked(usage.labels().0, reason);
        if !policy.allowed() {
            self.backend = Backend::Stopped;
            return Err("WGC 采集失败，GDI 备用已关闭，请重试");
        }
        if !matches!(reason, Reason::Forced | Reason::RetryLater) {
            *RETRY_AT[usage as usize].lock().unwrap() = Some((policy, Instant::now() + WGC_RETRY));
        }
        if self.delivered {
            self.backend = Backend::Stopped;
            return Err(STOPPED);
        }
        self.backend = Backend::Gdi(policy, ScreenDib::default());
        Ok(())
    }

    // Every continuous caller treats None as a break in consecutive evidence.
    // One-shot readers cannot return None. Reel has its own 180 ms watchdog.
    fn recover(&mut self, usage: Use, failure: Reason, now: Instant) -> bool {
        if !matches!(failure, Reason::Timeout | Reason::Stale) {
            return false;
        }
        let limit = match usage {
            Use::Tree => u32::MAX, // Independent input owner enforces TREE_NO_FRAME.
            Use::Cooking | Use::Shop | Use::Realtime => 2,
            Use::Manual | Use::Unlock | Use::Reel => 0,
        };
        if self.misses >= limit {
            return false;
        }
        self.misses = self.misses.saturating_add(1);
        self.retrying_sample = true;
        if self.misses == 2
            && self
                .last_rebuild
                .is_none_or(|at| now.saturating_duration_since(at) >= limits::WGC_REBUILD_INTERVAL)
        {
            self.rebuild_pending = true;
            self.last_rebuild = Some(now);
        }
        true
    }
    // Callers bind to one immutable game/client per reader and must recheck
    // foreground, identity and geometry after capture before consuming bytes.
    pub(crate) unsafe fn capture(
        &mut self,
        hwnd: HWND,
        client: RECT,
        area: RECT,
        usage: Use,
        check: impl Fn() -> Result<(), &'static str>,
    ) -> Result<(&[u8], Instant), &'static str> {
        self.poll_frame(hwnd, client, area, usage, check, None)?
            .ok_or(STOPPED)
    }
    // Callers bind to one immutable game/client per reader and must recheck
    // foreground, identity and geometry after capture before consuming bytes.
    pub(crate) unsafe fn poll_frame(
        &mut self,
        hwnd: HWND,
        client: RECT,
        area: RECT,
        usage: Use,
        check: impl Fn() -> Result<(), &'static str>,
        mut render: Option<&mut dyn FnMut(&[u8])>,
    ) -> Result<Option<(&[u8], Instant)>, &'static str> {
        let (w, h) = capture_size(area)?;
        capture_size(client)?;
        if hwnd.is_null()
            || area.left < client.left
            || area.top < client.top
            || area.right > client.right
            || area.bottom > client.bottom
        {
            return Err(MOVED);
        }
        let requested = usage;
        let usage = usage.resolve(std::thread::current().name());
        let (wgc_label, gdi_label) = usage.labels();
        check()?;
        let policy = Policy::current();
        if std::mem::take(&mut self.rebuild_pending) {
            // Defer teardown until the input owner has been sent the missing sample.
            if let Backend::Wgc(engine) = &self.backend {
                engine.retire();
            }
            self.backend = Backend::Pending;
            self.prepared = None;
            check()?;
        }
        if matches!(self.backend, Backend::Pending) {
            let retry = if policy.allowed() {
                *RETRY_AT[usage as usize].lock().unwrap()
            } else {
                None
            };
            if let Some(reason) = skip_wgc(policy, Instant::now(), retry) {
                self.fallback(usage, reason, policy)?;
            } else {
                match wgc::Engine::new(hwnd, client) {
                    Ok(engine) => self.backend = Backend::Wgc(engine),
                    Err(_) => self.fallback(usage, Reason::Init, policy)?,
                }
            }
            check()?;
        }
        if let Backend::Wgc(engine) = &mut self.backend {
            engine.trace = diag::is_enabled().then(diag::WgcTrace::default);
            engine.received = None;
            let start = Instant::now();
            let boundary = self
                .prepared
                .take()
                .filter(|_| matches!(requested, Use::Tree))
                .map_or_else(|| engine.fence(), |t| Ok(observation_boundary(t, start)));
            if let Some(t) = &mut engine.trace {
                t.prefetch_us = boundary
                    .map(|b| start.saturating_duration_since(b).as_micros() as u64)
                    .unwrap_or_default();
                t.consecutive_misses = self.misses;
            }
            let mut direct_blank = false;
            let mut mapped_at = None;
            let can_render = render.is_some();
            let mut consume = |raw: &[u8]| {
                mapped_at = Some(Instant::now());
                direct_blank = blank(raw);
                if !direct_blank {
                    if let Some(f) = render.as_mut() {
                        f(raw);
                    }
                }
            };
            let failure = loop {
                let Ok(boundary) = boundary else {
                    break Reason::Readback;
                };
                if Instant::now() >= usage.deadline(start, engine.received) {
                    break Reason::Timeout;
                }
                let call = engine.trace.as_ref().map(|_| Instant::now());
                let mut sink = can_render.then_some(&mut consume as &mut dyn FnMut(&[u8]));
                let frame = engine.frame(area, boundary, &mut self.pixels, &mut sink);
                let rendered = can_render && sink.is_none();
                if let (Some(t), Some(call)) = (&mut engine.trace, call) {
                    t.max_call_us = t.max_call_us.max(call.elapsed().as_micros() as u64);
                }
                match frame {
                    Ok(Some(captured)) => {
                        if !fresh(
                            boundary,
                            captured,
                            mapped_at.unwrap_or_else(Instant::now),
                            usage.deadline(start, engine.received),
                        ) {
                            break Reason::Stale;
                        }
                        if !rendered && self.pixels.len() != (w * h * 4) as usize {
                            break Reason::Readback;
                        }
                        let is_blank = if rendered {
                            direct_blank
                        } else {
                            blank(&self.pixels)
                        };
                        if is_blank {
                            break Reason::Black;
                        }
                        if self.retrying_sample {
                            if let Some(t) = engine.trace.take() {
                                t.finish(wgc_label, None, true, start.elapsed());
                            }
                        }
                        self.delivered = true;
                        self.retrying_sample = false;
                        self.misses = 0;
                        island::sample(wgc_label, true);
                        diag::timing(
                            wgc_label,
                            mapped_at.unwrap_or_else(Instant::now).duration_since(start),
                        );
                        if matches!(requested, Use::Tree) {
                            self.prepared = Some(Instant::now());
                        }
                        return Ok(Some((&self.pixels, captured)));
                    }
                    Ok(None) => {
                        let sleep = engine.trace.as_ref().map(|_| Instant::now());
                        let remaining = usage
                            .deadline(start, engine.received)
                            .saturating_duration_since(Instant::now());
                        let event = engine.wait(remaining);
                        if let (Some(t), Some(sleep)) = (&mut engine.trace, sleep) {
                            if event {
                                t.event_waits += 1;
                            }
                            t.max_sleep_us = t.max_sleep_us.max(sleep.elapsed().as_micros() as u64);
                        }
                    }
                    Err(_) => break Reason::Readback,
                }
            };
            let trace = engine.trace.take();
            let was_retry = self.retrying_sample;
            let retry = self.recover(requested, failure, Instant::now());
            if let Some(mut t) = trace {
                t.rebuild = self.rebuild_pending;
                t.consecutive_misses = self.misses;
                t.finish(wgc_label, Some(failure), was_retry, start.elapsed());
            }
            check()?;
            if matches!(failure, Reason::Readback) {
                if let Backend::Wgc(engine) = &self.backend {
                    engine.retire();
                }
            }
            if retry {
                diag::blocked(wgc_label, failure);
                return Ok(None);
            }
            self.fallback(usage, failure, policy)?;
            check()?;
        }
        let Backend::Gdi(session, dib) = &mut self.backend else {
            return Err(STOPPED);
        };
        // Revoke both existing readers and in-flight BitBlts. A revoked
        // reader cannot restart in another backend using old evidence.
        if !Policy::current().accepts(*session) {
            return Err(REVOKED);
        }
        let captured = Instant::now();
        let pixels = dib.capture(area)?;
        if !Policy::current().accepts(*session) {
            return Err(REVOKED);
        }
        island::sample(wgc_label, false);
        diag::timing(gdi_label, captured.elapsed());
        Ok(Some((pixels, captured)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use limits::WGC_POLL;
    #[test]
    fn an_invalid_target_never_enters_either_backend() {
        let mut reader = WindowReader::default();
        let client = RECT {
            left: 10,
            top: 20,
            right: 410,
            bottom: 220,
        };
        let outside = RECT { left: 9, ..client };
        let hwnd = std::ptr::dangling_mut();
        unsafe {
            assert_eq!(
                reader.capture(hwnd, client, outside, Use::Manual, || panic!(
                    "out of bounds"
                )),
                Err(MOVED)
            );
            assert_eq!(
                reader.capture(hwnd, client, client, Use::Realtime, || Err(FOREGROUND)),
                Err(FOREGROUND)
            );
            assert!(matches!(reader.backend, Backend::Pending));
            reader
                .fallback(
                    Use::Unlock,
                    Reason::Forced,
                    Policy::initial(Ok(false), true),
                )
                .unwrap();
            assert_eq!(
                reader.capture(hwnd, client, client, Use::Unlock, || Err(OBSCURED)),
                Err(OBSCURED)
            );
            // Setup never runs in unit tests. This simulated old session must
            // be rejected before it could attempt to capture the desktop.
            assert!(!Policy::current().allowed());
            assert_eq!(
                reader.capture(hwnd, client, client, Use::Unlock, || Ok(())),
                Err(REVOKED)
            );
        }
    }
    #[test]
    fn usage_has_independent_cooldowns_for_each_worker() {
        let policy = Policy::initial(Ok(true), false);
        let t = Instant::now();
        let mut deadlines = [None; 7];
        let uses = [
            Use::Realtime,
            Use::Manual,
            Use::Reel,
            Use::Unlock,
            Use::Realtime.resolve(Some("cooking")),
            Use::Realtime.resolve(Some("shop-buy")),
            Use::Realtime.resolve(Some("tree-hud")),
        ];
        for usage in uses {
            assert_eq!(skip_wgc(policy, t, deadlines[usage as usize]), None);
            deadlines[usage as usize] = Some((policy, t + WGC_RETRY));
            assert_eq!(
                skip_wgc(policy, t, deadlines[usage as usize]),
                Some(Reason::RetryLater)
            );
            assert_eq!(
                skip_wgc(policy, t + WGC_RETRY, deadlines[usage as usize]),
                None
            );
        }
        assert_eq!(
            Use::Manual.resolve(Some("cooking")).labels().0,
            Feature::WgcManual
        );
        assert_eq!(uses[4].labels().0, Feature::WgcCooking);
        assert_eq!(uses[5].labels().0, Feature::WgcShop);
        assert_eq!(uses[6].labels().0, Feature::WgcTree);
    }
    #[test]
    fn revoked_readers_and_cooldown_cannot_survive_off_on() {
        let on = Policy::initial(Ok(true), false);
        let off = on.changed(false);
        let t = Instant::now();
        let deadline = Some((on, t + WGC_RETRY));
        assert!(on.accepts(on.changed(true)));
        for next in [off, off.changed(true)] {
            assert!(!next.accepts(on));
            assert_eq!(skip_wgc(next, t, deadline), None);
        }
        let mut reader = WindowReader::default();
        assert!(reader
            .fallback(Use::Realtime, Reason::Timeout, off)
            .is_err());
        assert!(matches!(reader.backend, Backend::Stopped));
    }
    #[test]
    fn default_and_cli_override_are_never_persisted_by_loading() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let startup = |forced| Policy::initial(preference(root, None), forced);
        assert!(!startup(false).allowed());
        let forced = startup(true);
        assert!(forced.allowed() && !forced.status().enabled);
        assert_eq!(skip_wgc(forced, Instant::now(), None), Some(Reason::Forced));
        assert!(!root.join("settings").exists());
        assert!(!startup(false).allowed());
        preference(root, Some(true)).unwrap();
        assert!(startup(false).status().enabled);
        preference(root, Some(false)).unwrap();
        assert!(!startup(false).allowed());
        let invalid = root.join("settings/gdi-fallback.json");
        std::fs::write(&invalid, b"true!!").unwrap();
        assert!(!startup(false).allowed() && !startup(false).status().readable);
        assert!(preference(root, Some(true)).is_err());
        assert_eq!(std::fs::read(invalid).unwrap(), b"true!!");
    }
    #[test]
    fn recovery_is_bounded_and_never_retries_invalid_pixels() {
        let t = Instant::now();
        for usage in [
            Use::Tree,
            Use::Realtime,
            Use::Cooking,
            Use::Shop,
            Use::Reel,
            Use::Unlock,
            Use::Manual,
        ] {
            let mut reader = WindowReader::default();
            for error in [
                Reason::Black,
                Reason::Readback,
                Reason::Init,
                Reason::Blocked,
            ] {
                assert!(!reader.recover(usage, error, t));
            }
            if matches!(usage, Use::Reel | Use::Manual | Use::Unlock) {
                assert!(!reader.recover(usage, Reason::Timeout, t));
                continue;
            }
            assert!(reader.recover(usage, Reason::Timeout, t));
            assert!(!reader.rebuild_pending);
            assert!(reader.recover(usage, Reason::Stale, t));
            assert!(std::mem::take(&mut reader.rebuild_pending));
            assert_eq!(
                reader.recover(usage, Reason::Timeout, t),
                matches!(usage, Use::Tree)
            );
            assert!(!reader.rebuild_pending);
            reader.misses = 0;
            for _ in 0..2 {
                assert!(reader.recover(usage, Reason::Timeout, t));
            }
            assert!(!reader.rebuild_pending);
        }
    }
    #[test]
    fn prefetch_never_outlives_the_sampling_interval() {
        let now = Instant::now();
        let tick = crate::timing::assist::IDLE_INTERVAL;
        assert_eq!(observation_boundary(now - tick, now), now - tick);
        assert_eq!(
            observation_boundary(now - tick - Duration::from_nanos(1), now),
            now - tick
        );
        assert_eq!(observation_boundary(now, now), now);
        assert_eq!(observation_boundary(now + tick, now), now);
    }
    #[test]
    fn late_arrivals_only_get_bounded_readback_time_on_relaxed_channels() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        for usage in [Use::Realtime, Use::Reel, Use::Tree] {
            assert_eq!(
                usage.deadline(start, Some(start + ms(119))),
                start + ms(120)
            );
        }
        for usage in [Use::Cooking, Use::Manual, Use::Unlock, Use::Shop] {
            let end = start + usage.budget();
            assert_eq!(usage.deadline(start, None), end);
            assert_eq!(usage.deadline(start, Some(start + ms(10))), end);
            assert_eq!(usage.deadline(start, Some(end + ms(1))), end);
            assert_eq!(usage.deadline(start, Some(end - ms(1))), end + ms(24));
            assert!(!fresh(
                start,
                start - ms(1),
                end,
                usage.deadline(start, Some(end))
            ));
        }
        let late = start + Duration::from_micros(118577);
        assert!(fresh(
            start,
            late,
            late + ms(15),
            Use::Cooking.deadline(start, Some(late))
        ));
    }
    #[test]
    fn no_cross_backend_confirmation_or_old_frames() {
        let mut reader = WindowReader::default();
        reader
            .fallback(
                Use::Realtime,
                Reason::Forced,
                Policy::initial(Ok(false), true),
            )
            .unwrap();
        assert!(matches!(reader.backend, Backend::Gdi(..)));
        reader.delivered = true;
        assert_eq!(
            reader.fallback(
                Use::Realtime,
                Reason::RetryLater,
                Policy::initial(Ok(true), false)
            ),
            Err(STOPPED)
        );
        assert!(matches!(reader.backend, Backend::Stopped));
        let t = Instant::now();
        assert!(!fresh(t + WGC_POLL, t, t + WGC_POLL, t + WGC_FRAME_WAIT));
        assert!(!fresh(t, t + WGC_POLL, t, t + WGC_FRAME_WAIT));
        assert!(!fresh(
            t,
            t,
            t + WGC_FRAME_WAIT + WGC_POLL,
            t + WGC_FRAME_WAIT
        ));
        assert!(fresh(t, t + WGC_POLL, t + WGC_POLL, t + WGC_FRAME_WAIT));
        assert!(blank(&[0, 0, 0, 255, 0, 0, 0, 0]));
        assert!(!blank(&[0, 1, 0, 255]));
    }
}
