//! Foreground-only game assists. The read-only unlock worker is independent of input. A hold never
//! waits for another frame, and only its owner can release the button.
mod backpack;
mod backpack_shortcut;
mod dialog_click;
mod dialogue;
mod feed;
mod gather;
mod input;
mod reel;
mod skip;
pub(crate) use backpack_shortcut::{start_backpack, stop_backpack};
pub(crate) mod unlock;
mod vision;

use crate::{
    codex::win::{self, island::Assist},
    diagnostics::{self as diag, Feature, Reason},
    realtime::Source,
    repeat::Repeat,
    tool_settings::{self, Experience, GatherWhitelist},
    tool_startup::Persistence,
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        Arc, Mutex, OnceLock,
    },
    thread::{self, Thread},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, State};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::EqualRect,
    UI::HiDpi::GetDpiForWindow,
};

const REEL: u64 = 1;
const CATCHING: u64 = 2;
const VAULT: u64 = 4;
const FEEDING: u64 = 8;
const DIALOGUE: u64 = 1024;
const SHELL: u64 = 2048;
const SKIP: u64 = 4096;
const ICONS: u64 = REEL | CATCHING | VAULT | SHELL;
const ACTIONS: u64 = ICONS | FEEDING | DIALOGUE | SKIP | GATHER;
const UNLOCK: u64 = 512;
const ENABLED: u64 = ACTIONS | UNLOCK;
const COOKING: u64 = 16;
const CLOSED: u64 = 32;
const BUSY: u64 = 64;
const FAULT: u64 = 128;
const UNAVAILABLE: u64 = 256;
const BACKPACK: u64 = SKIP << 1;
const REEL_ACTIVE: u64 = BACKPACK << 1;
const GATHER: u64 = REEL_ACTIVE << 1;
const CONTINUOUS: u64 = GATHER << 1;
const EPOCH: u64 = CONTINUOUS << 1;
use crate::timing::assist::{
    ABSENCE, CONFIRM_WAIT, FEED_HOLD_MS, FEED_INTERVAL, IDLE_INTERVAL, MAX_AGE,
};
const _: () = assert!(
    (ENABLED | COOKING | CLOSED | BUSY | FAULT | UNAVAILABLE | BACKPACK | REEL_ACTIVE | CONTINUOUS)
        == EPOCH - 1
);
const EMPTY: &str = "食物不足，补充后将自动喂食";
const RELEASE_ERROR: &str = "鼠标释放失败，体验优化已停用，请手动点击并松开左键";
const WAIT: &str = "请将星布谷地切到前台";
const BLOCKED: &str = "游戏画面已变化，等待重新确认";

#[derive(serde::Serialize)]
pub struct Status {
    #[serde(flatten)]
    persistence: Persistence,
    reel: bool,
    catching: bool,
    shell: bool,
    vault: bool,
    feeding: bool,
    unlock: bool,
    dialogue: bool,
    skip: bool,
    gather: bool,
    whitelist: Option<GatherWhitelist>,
    #[serde(rename = "skipError")]
    skip_error: Option<&'static str>,
    message: String,
}

// No UI lock across SendInput. Both a configuration change and a cooking
// transition invalidate all previously captured frames, even after a quick resume.
#[derive(Default)]
pub struct Control {
    persistence: Mutex<Persistence>,
    whitelist: Mutex<Option<GatherWhitelist>>,
    // Preserve older settings on save without using them to pace input.
    legacy_feed_interval: OnceLock<Option<u64>>,
    gate: AtomicU64,
    backpack_target: Mutex<Option<((usize, u32), diag::AltF)>>,
    // Serialize the cooking handoff and input. Only holds and targeted clicks
    // also set BUSY in the scanner's gate; short presses do not break its frames.
    reserved: AtomicBool,
    down: AtomicBool,
    z_down: AtomicBool,
    space_down: AtomicBool,
    worker: OnceLock<Thread>,
    scanner: unlock::Scanner,
    message: Mutex<(u64, std::borrow::Cow<'static, str>)>,
    skip_error: Mutex<Option<&'static str>>,
}
impl Control {
    fn wake(&self) {
        if let Some(worker) = self.worker.get() {
            worker.unpark()
        }
    }
    fn update(&self, change: impl Fn(u64) -> u64) -> u64 {
        self.update_unless(0, change)
    }
    // A declined shortcut must not change the generation of an active reel.
    // Check the exclusion in the same CAS as the transition, including races.
    fn update_unless(&self, blocked: u64, change: impl Fn(u64) -> u64) -> u64 {
        let mut skip_error = self.skip_error.lock().unwrap();
        let old = match self.gate.try_update(SeqCst, SeqCst, |v| {
            (v & blocked == 0).then(|| change(v).wrapping_add(EPOCH))
        }) {
            Ok(old) => old,
            Err(current) => return current,
        };
        if (old ^ self.gate.load(SeqCst)) & SKIP != 0 {
            *skip_error = None;
        }
        drop(skip_error);
        let mut previous = old & ENABLED;
        loop {
            let bits = self.gate.load(SeqCst) & ENABLED;
            if bits == previous {
                break;
            }
            for (mask, feature) in ASSISTS {
                diag::enabled(feature, bits & mask != 0);
            }
            diag::enabled(Feature::Unlock, bits & UNLOCK != 0);
            previous = bits;
        }
        self.scanner.reset();
        self.wake();
        old
    }
    pub(crate) fn cooking_skip(&self) -> Option<u64> {
        let token = self.gate.load(SeqCst);
        (token & (SKIP | COOKING | CLOSED | BUSY | FAULT | UNAVAILABLE) == SKIP | COOKING)
            .then_some(token)
    }
    pub(crate) fn begin_capture(&self) -> bool {
        // Serialize with short presses too. A declined handoff must leave the owner intact.
        if self.reserved.swap(true, SeqCst) {
            return false;
        }
        let blocked = COOKING | BACKPACK | BUSY | REEL_ACTIVE | CONTINUOUS | CLOSED | FAULT;
        let prior = self.update_unless(blocked, |v| v | CONTINUOUS);
        self.reserved.store(false, SeqCst);
        prior & blocked == 0
    }
    pub(crate) fn end_capture(&self) {
        self.update(|v| v & !CONTINUOUS);
    }
    fn pause(&self) -> bool {
        if self.gate.load(SeqCst) & (BACKPACK | CONTINUOUS) != 0 {
            return false;
        }
        // Do not arm cooking over another owner. Only a reel may keep its
        // reservation through the rejected handoff, including a red-line UP.
        if self.reserved.swap(true, SeqCst) {
            self.update_unless(REEL_ACTIVE, |v| v);
            return false;
        }
        let blocked = BUSY | CLOSED | COOKING | BACKPACK | CONTINUOUS;
        let prior = self.update(|v| if v & blocked == 0 { v | COOKING } else { v });
        self.reserved.store(false, SeqCst);
        prior & blocked == 0
    }
    fn report(&self, token: u64, message: &'static str) {
        let message = win::explain(message);
        *self.message.lock().unwrap() = (token, message)
    }
    // Retain only explicit failures for this switch cycle. A callback from a
    // former worker must not repopulate the warning after a rapid off/on.
    pub(crate) fn skip_failed(&self, token: u64, error: &'static str) {
        let mut last = self.skip_error.lock().unwrap();
        if !error.is_empty() && token & SKIP != 0 && self.gate.load(SeqCst) & !BUSY == token {
            *last = Some(error);
        }
    }
    fn release_error(&self) -> &'static str {
        if self.space_down.load(SeqCst) {
            "空格键释放失败，自动操作已停用，请手动按下并松开空格键"
        } else if self.z_down.load(SeqCst) {
            "Z 键释放失败，自动操作已停用，请手动按下并松开 Z 键"
        } else {
            RELEASE_ERROR
        }
    }
    fn status(&self) -> Status {
        self.snapshot(self.persistence.lock().unwrap().clone())
    }
    fn snapshot(&self, persistence: Persistence) -> Status {
        let token = self.gate.load(SeqCst) & !(BUSY | REEL_ACTIVE);
        let (epoch, text) = self.message.lock().unwrap().clone();
        let message = if token & FAULT != 0 {
            self.release_error()
        } else if token & (CLOSED | UNAVAILABLE) != 0 {
            "体验优化不可用"
        } else if token & ENABLED == 0 {
            ""
        } else if token & CONTINUOUS != 0 {
            "持续录入期间暂停"
        } else if token & COOKING != 0 {
            if token & SKIP != 0 {
                "自动烹饪中，仅自动跳过生效"
            } else {
                "自动烹饪期间暂停"
            }
        } else if epoch == token {
            text.as_ref()
        } else {
            ""
        };
        Status {
            persistence,
            reel: token & REEL != 0,
            catching: token & CATCHING != 0,
            shell: token & SHELL != 0,
            vault: token & VAULT != 0,
            feeding: token & FEEDING != 0,
            unlock: token & UNLOCK != 0,
            dialogue: token & DIALOGUE != 0,
            skip: token & SKIP != 0,
            gather: token & GATHER != 0,
            whitelist: self.whitelist.lock().unwrap().clone(),
            skip_error: *self.skip_error.lock().unwrap(),
            message: message.into(),
        }
    }
    fn reserve(&self, token: u64) -> Option<Reservation<'_>> {
        self.reserve_action(token, true)
    }
    fn reserve_reel(&self, token: u64) -> Option<Reservation<'_>> {
        if token & (REEL | BACKPACK) != REEL {
            return None;
        }
        self.reserve_with(token, BUSY | REEL_ACTIVE)
    }
    fn reserve_action(&self, token: u64, interrupt_scan: bool) -> Option<Reservation<'_>> {
        self.reserve_with(token, if interrupt_scan { BUSY } else { 0 })
    }
    fn reserve_with(&self, token: u64, flags: u64) -> Option<Reservation<'_>> {
        if token & (CLOSED | COOKING | CONTINUOUS | BUSY) != 0
            || token & (ACTIONS | BACKPACK) == 0
            || self.reserved.swap(true, SeqCst)
        {
            return None;
        }
        let expected = token | flags;
        if self
            .gate
            .compare_exchange(token, expected, SeqCst, SeqCst)
            .is_err()
        {
            self.reserved.store(false, SeqCst);
            return None;
        }
        if flags & BUSY != 0 && token & UNLOCK != 0 {
            self.scanner.interrupt();
        }
        Some(Reservation(self, expected))
    }
}
struct Reservation<'a>(&'a Control, u64);
impl Reservation<'_> {
    fn valid(&self) -> bool {
        self.0.gate.load(SeqCst) == self.1
    }
}
impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.1 & BUSY != 0 {
            self.0.gate.fetch_and(!(BUSY | REEL_ACTIVE), SeqCst);
        }
        self.0.reserved.store(false, SeqCst);
    }
}

#[tauri::command]
pub fn experience_status(state: State<'_, Arc<Control>>) -> Status {
    state.status()
}
#[tauri::command]
pub fn experience_configure(
    app: AppHandle,
    state: State<'_, Arc<Control>>,
    reel: bool,
    catching: bool,
    vault: bool,
    feeding: bool,
    unlock: bool,
    dialogue: bool,
    shell: Option<bool>,
    skip: Option<bool>,
    gather: Option<bool>,
) -> Result<Status, &'static str> {
    let requested = Experience {
        feed_interval_ms: state.legacy_feed_interval.get().copied().flatten(),
        reel,
        catching,
        shell: shell.unwrap_or(false),
        vault,
        feeding,
        unlock,
        dialogue,
        skip: skip.unwrap_or(false),
        gather: gather.unwrap_or(false),
    };
    state.configure(requested, |value| {
        tool_settings::save_experience(&app, value)
    })
}
#[tauri::command]
pub fn gather_whitelist_configure(
    app: AppHandle,
    state: State<'_, Arc<Control>>,
    whitelist: GatherWhitelist,
) -> Result<Status, String> {
    state.configure_whitelist(whitelist, |value| {
        tool_settings::save_whitelist(&app, value)
    })
}
impl Control {
    fn configure_whitelist(
        &self,
        whitelist: GatherWhitelist,
        save: impl FnOnce(GatherWhitelist) -> Result<(), String>,
    ) -> Result<Status, String> {
        let current = self.persistence.lock().unwrap();
        if !current.settings_ready || self.whitelist.lock().unwrap().is_none() {
            return Err("未能读取采集白名单，请重启后再试".into());
        }
        if !whitelist.valid() {
            return Err("请检查白名单中的昵称和数量".into());
        }
        save(whitelist.clone())?;
        {
            let mut list = self.whitelist.lock().unwrap();
            // Invalidate any in-flight authorization before exposing the new policy.
            if self.gate.load(SeqCst) & GATHER != 0 {
                self.update(|token| token);
            }
            *list = Some(whitelist);
        }
        Ok(self.snapshot(current.clone()))
    }
    pub(crate) fn restore(
        &self,
        persistence: Persistence,
        settings: Option<(Experience, GatherWhitelist)>,
    ) {
        let mut current = self.persistence.lock().unwrap();
        if let Some((value, whitelist)) = settings {
            *self.whitelist.lock().unwrap() = Some(whitelist);
            let _ = self.legacy_feed_interval.set(value.feed_interval_ms);
            self.apply(value);
        }
        *current = persistence;
    }
    fn apply(&self, value: Experience) {
        let selected = [
            (value.reel, REEL),
            (value.catching, CATCHING),
            (value.vault, VAULT),
            (value.feeding, FEEDING),
            (value.dialogue, DIALOGUE),
            (value.shell, SHELL),
            (value.skip, SKIP),
            (value.gather, GATHER),
            (value.unlock && self.scanner.available(), UNLOCK),
        ]
        .into_iter()
        .fold(0, |mask, (on, bit)| if on { mask | bit } else { mask });
        self.update(|v| {
            if v & (CLOSED | UNAVAILABLE | FAULT) == 0 {
                (v & !(ENABLED | BACKPACK)) | selected
            } else {
                v & !ENABLED
            }
        });
    }
    fn configure(
        &self,
        requested: Experience,
        save: impl FnOnce(Experience) -> Result<(), String>,
    ) -> Result<Status, &'static str> {
        let mut persistence = self.persistence.lock().unwrap();
        if !persistence.settings_ready {
            return Err("工具设置尚未就绪");
        }
        if requested.gather && self.whitelist.lock().unwrap().is_none() {
            return Err("未能读取采集白名单，自动同意采集已暂停");
        }
        // Disable immediately even when the settings file is damaged or read-only.
        self.apply(requested);
        persistence.saved(save(requested));
        let mut status = self.snapshot(persistence.clone());
        if requested.unlock && !self.scanner.available() {
            status.message = "无法启动自动图鉴录入，请重启工具箱".into();
        }
        Ok(status)
    }
}
pub fn register(app: &AppHandle) {
    let state = Arc::new(Control::default());
    if !app.manage(state.clone()) {
        return;
    }
    let worker = state.clone();
    let handle = app.clone();
    match thread::Builder::new()
        .name("experience".into())
        .spawn(move || {
            run(&worker, &handle);
            if worker.gate.load(SeqCst) & FAULT != 0 {
                let error = worker.release_error();
                let _ = handle.run_on_main_thread(move || win::notice(error, 6000));
            }
        }) {
        Ok(handle) => {
            let _ = state.worker.set(handle.thread().clone());
            unlock::register(app, &state);
        }
        Err(_) => {
            state.gate.store(UNAVAILABLE, SeqCst);
        }
    }
}
pub fn pause_for_cooking(app: &AppHandle) -> bool {
    app.try_state::<Arc<Control>>()
        .is_some_and(|state| state.pause())
}
pub fn resume_after_cooking(app: &AppHandle) {
    if let Some(state) = app.try_state::<Arc<Control>>() {
        state.update(|v| v & !COOKING);
    }
}
pub fn shutdown(app: &AppHandle) {
    if let Some(state) = app.try_state::<Arc<Control>>() {
        state.update(|v| (v & !ENABLED) | CLOSED);
        // Never join a capture. Wait only for an already reserved input to return
        // its button; input monitoring is independent of the UI loop.
        let deadline = Instant::now() + Duration::from_millis(450);
        while state.reserved.load(SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1))
        }
        if state.down.load(SeqCst) {
            input::emergency_up();
        }
        if state.z_down.load(SeqCst) {
            input::emergency_z_up();
        }
        if state.space_down.load(SeqCst) {
            input::emergency_space_up();
        }
    }
}

// Only the lower HUD can authorize a press. A pass-through
// notice outside the lower quarter can allow feeding, never other actions.
type Region = Option<fn(RECT) -> Option<RECT>>;
const HUD_ROW: usize = 720 * 3 / 4;
fn hud(mut rect: RECT) -> Option<RECT> {
    rect.top += (rect.bottom - rect.top) * 3 / 4;
    Some(rect)
}
struct Game {
    hwnd: HWND,
    pid: u32,
    rect: RECT,
    dpi: u32,
    protected: Region,
}
impl Game {
    fn bind(protected: Region) -> Result<Self, &'static str> {
        unsafe {
            let (hwnd, pid) = win::foreground_game().ok_or(WAIT)?;
            let rect = win::checked_client(hwnd, pid, protected)?;
            let dpi = GetDpiForWindow(hwnd);
            if dpi == 0 {
                return Err("无法获取游戏窗口缩放比例");
            }
            Ok(Self {
                hwnd,
                pid,
                rect,
                dpi,
                protected,
            })
        }
    }
    fn invalid_reason(&self) -> Reason {
        if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
            != self.hwnd
        {
            Reason::Focus
        } else {
            Reason::Blocked
        }
    }
    fn valid(&self) -> bool {
        self.check(None)
    }
    fn valid_for_feed(&self) -> bool {
        self.check(self.protected)
    }
    fn check(&self, protected: Region) -> bool {
        unsafe {
            win::checked_client(self.hwnd, self.pid, protected).is_ok_and(|r| {
                EqualRect(&r, &self.rect) != 0 && GetDpiForWindow(self.hwnd) == self.dpi
            })
        }
    }
}

// Only a new frame can authorize a send. Keep the rate limit across window
// changes, capture restarts and quick toggle cycles. No pending input is queued.
#[derive(Default)]
struct InputRepeat {
    clock: Repeat,
    failed: bool,
}
impl InputRepeat {
    fn ready(&self, now: Instant) -> bool {
        !self.failed && self.clock.ready(now)
    }
    fn finish(&mut self, result: input::FeedResult, sent: Instant) {
        match result {
            input::FeedResult::Handled => self.clock.sent(sent),
            input::FeedResult::Failed => self.failed = true,
            input::FeedResult::Deferred => (),
        }
    }
    fn wait(&self, now: Instant, cost: Duration) -> Duration {
        self.clock.wait(now, cost)
    }
}
#[derive(Default)]
struct Feeding {
    trace: diag::FeedTrace,
    failed: bool,
    readiness: feed::Readiness,
    // Preserve the last accepted key-down across interruptions and lost frames.
    last_down: Option<Instant>,
    empty: bool,
    // The alert latch survives monitor restarts and configuration changes. Only
    // a successfully injected feeding press can start a new shortage cycle.
    notified: bool,
    restock_seen: bool,
}
#[derive(Debug, PartialEq, Eq)]
enum FeedAction {
    None,
    Cooldown(Instant),
    Notify,
    Press,
}
impl Feeding {
    fn interrupt(&mut self) {
        self.trace.stop("interrupted");
        self.readiness.reset();
        self.restock_seen = false;
    }
    // Confirmation can arrive after the low number has already disappeared.
    // Both modes use the same press gate and the same success notification.
    fn decide(
        &mut self,
        hungry: bool,
        empty: bool,
        allowed: bool,
        availability: &feed::Availability,
        captured: Instant,
    ) -> FeedAction {
        if availability.confirmed {
            diag::hit(Feature::FeedConfirmed);
            Assist::Feed.report("喂食成功");
        }
        if empty || !allowed {
            self.readiness.reset();
        }
        let action = self.observe(
            hungry,
            empty,
            allowed && availability.ready && !availability.consuming,
        );
        if action == FeedAction::Press {
            if let Some(deadline) = self.last_down.map(|down| down + FEED_INTERVAL) {
                if captured < deadline {
                    diag::blocked(Feature::Feed, Reason::Cooldown);
                    return FeedAction::Cooldown(deadline);
                }
            }
        }
        if hungry && action != FeedAction::Press && diag::is_enabled() {
            let reason = if empty {
                Reason::NoFood
            } else if availability.consuming {
                Reason::Consuming
            } else if !allowed {
                Reason::Conflict
            } else if !availability.ready {
                Reason::FeedWait
            } else if self.failed {
                Reason::Suppressed
            } else {
                Reason::Confirm
            };
            diag::blocked(Feature::Feed, reason);
        }
        action
    }
    fn observe(&mut self, hungry: bool, empty: bool, allowed: bool) -> FeedAction {
        self.empty = hungry && empty;
        let previous_restock =
            std::mem::replace(&mut self.restock_seen, hungry && !empty && allowed);
        if self.empty {
            self.failed = false;
            return if std::mem::replace(&mut self.notified, true) {
                FeedAction::None
            } else {
                FeedAction::Notify
            };
        }
        if !hungry || !allowed {
            if !hungry {
                self.failed = false;
            }
            return FeedAction::None;
        }
        // A single missed cutlery glyph must not turn into a spurious Z and
        // rearm the notification. Restock requires two eligible frames.
        if !self.failed && (!self.notified || previous_restock) {
            FeedAction::Press
        } else {
            FeedAction::None
        }
    }
    fn finish(&mut self, result: input::FeedResult) {
        if result == input::FeedResult::Handled {
            self.trace.accepted();
            self.readiness.sent();
            self.notified = false;
        } else {
            self.trace.stop(if result == input::FeedResult::Failed {
                "input_failed"
            } else {
                "input_deferred"
            });
            self.readiness.reset();
            self.failed |= result == input::FeedResult::Failed;
        }
    }
    fn message(&self) -> &'static str {
        if self.failed {
            "系统未接受 Z 键输入"
        } else if self.empty {
            EMPTY
        } else {
            ""
        }
    }
}

// Require two nearby detections, then follow the current centre on every frame.
// A missed frame invalidates the position, never the last successful send time.
#[derive(Default)]
struct Arrow {
    previous: Option<(i32, i32)>,
    repeat: InputRepeat,
}
impl Arrow {
    fn interrupt(&mut self) {
        self.previous = None;
    }
    fn observe(&mut self, target: Option<(i32, i32)>, now: Instant) -> Option<(i32, i32)> {
        let previous = std::mem::replace(&mut self.previous, target);
        if target.is_none() {
            self.repeat.failed = false;
        }
        let point = target?;
        let previous = previous?;
        (point.0.abs_diff(previous.0) <= 5
            && point.1.abs_diff(previous.1) <= 8
            && self.repeat.ready(now))
        .then_some(point)
    }
    fn finish(&mut self, result: Result<(), &str>, now: Instant) {
        match result {
            Ok(()) => self.repeat.clock.sent(now),
            Err(reason) => {
                self.interrupt();
                self.repeat.failed = reason == input::FAILED;
            }
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pulse {
    Catch,
    Shell,
}
impl Pulse {
    const fn action(self) -> (u64, Feature) {
        match self {
            Self::Catch => (CATCHING, Feature::Catch),
            Self::Shell => (SHELL, Feature::Shell),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prompt {
    Reel,
    Pulse(Pulse),
    Vault,
}
#[derive(Default)]
struct Edges {
    arrow: Arrow,
    skip: skip::Tracker,
    gather: gather::Trigger,
    reel_previous: bool,
    reel_latched: bool,
    reel_absent: Option<Instant>,
    // Both icons drive the same button, including across fast toggle changes.
    pulse: InputRepeat,
    pulse_icon: Option<Pulse>,
    vault: InputRepeat,
    feeding: Feeding,
}
fn black_frame(bgra: &[u8]) -> bool {
    // The cropped scaler leaves zero padding along the top and left.
    // Try the middle row first, still checking every pixel on dark frames.
    let (first, last) = bgra.split_at(bgra.len() / 8 * 4);
    last.chunks_exact(4)
        .chain(first.chunks_exact(4))
        .all(|p| p[0] < 8 && p[1] < 8 && p[2] < 8)
}
impl Edges {
    // A missing/stale frame or window transition is not evidence of disappearance.
    fn interrupt(&mut self) {
        self.feeding.interrupt();
        self.interrupt_prompts();
    }
    fn interrupt_prompts(&mut self) {
        self.arrow.interrupt();
        self.skip.interrupt();
        self.gather.interrupt();
        self.reel_previous = false;
        self.reel_absent = None;
    }
    fn usable(&mut self, bgra: &[u8], gap: Duration) -> bool {
        let black = black_frame(bgra);
        if black || gap > MAX_AGE {
            self.feeding
                .trace
                .stop(if black { "black" } else { "frame_gap" });
            self.interrupt()
        }
        !black
    }
    fn observe(&mut self, icons: [bool; 4], enabled: u64, now: Instant) -> Option<Prompt> {
        if icons.iter().filter(|&&v| v).count() > 1 {
            self.interrupt();
            return None;
        }
        let [reel, catching, vault, shell] = icons;
        let pulse = if catching {
            Some(Pulse::Catch)
        } else if shell {
            Some(Pulse::Shell)
        } else {
            None
        };
        // A rejected DOWN suppresses only the same continuously visible icon.
        if self.pulse_icon != pulse {
            self.pulse.failed = false;
            self.pulse_icon = pulse;
        }
        if !vault {
            self.vault.failed = false;
        }
        if reel {
            self.reel_absent = None;
            let previous = std::mem::replace(&mut self.reel_previous, enabled & REEL != 0);
            if previous && self.reel_previous && !self.reel_latched {
                self.reel_latched = true;
                return Some(Prompt::Reel);
            }
            return None;
        }
        self.reel_previous = false;
        if self.reel_latched && now.duration_since(*self.reel_absent.get_or_insert(now)) >= ABSENCE
        {
            self.reel_latched = false;
        }
        // These prompts request one fresh check per frame, never a queued click.
        if let Some(icon) = pulse.filter(|p| enabled & p.action().0 != 0) {
            Some(Prompt::Pulse(icon))
        } else if vault && enabled & VAULT != 0 {
            Some(Prompt::Vault)
        } else {
            None
        }
    }
    fn finish_reel(&mut self, result: Result<(), &str>) {
        if matches!(result, Err(input::OUTSIDE | input::OCCUPIED)) {
            self.reel_latched = false;
        }
        self.interrupt();
    }
}
fn can_feed(token: u64, icons: [bool; 4]) -> bool {
    // A single disabled mouse assist may coexist with the food HUD. Multiple
    // simultaneous mouse prompts are ambiguous even if their toggles are off.
    token & FEEDING != 0
        && icons.iter().filter(|&&present| present).count() <= 1
        && hit_mask(token, icons, false, false) == 0
}
const ASSISTS: [(u64, Feature); 8] = [
    (REEL, Feature::Reel),
    Pulse::Catch.action(),
    Pulse::Shell.action(),
    (VAULT, Feature::Vault),
    (FEEDING, Feature::Feed),
    (DIALOGUE, Feature::Dialogue),
    (SKIP, Feature::Skip),
    (GATHER, Feature::Gather),
];

// Count only enabled hits. A disabled icon can still prevent a different assist.
fn hit_mask(token: u64, icons: [bool; 4], hungry: bool, arrow: bool) -> u64 {
    token
        & (icons[0] as u64 * REEL
            | icons[1] as u64 * CATCHING
            | icons[2] as u64 * VAULT
            | icons[3] as u64 * SHELL
            | hungry as u64 * FEEDING
            | arrow as u64 * DIALOGUE)
}
fn record_hits(mask: u64, reason: Option<Reason>) {
    if mask == 0 {
        return;
    }
    for (bit, feature) in ASSISTS {
        if mask & bit != 0 {
            if let Some(reason) = reason {
                diag::blocked(feature, reason);
            } else {
                diag::hit(feature);
            }
        }
    }
}
fn wait_reason(repeat: &InputRepeat, now: Instant) -> Reason {
    if repeat.failed {
        Reason::Suppressed
    } else if !repeat.ready(now) {
        Reason::Cooldown
    } else {
        Reason::Confirm
    }
}
fn mouse_error(feature: Feature, error: &str, game: &Game, captured: Instant) {
    if !diag::is_enabled() {
        return;
    }
    let reason = match error {
        input::FAILED => Reason::Failed,
        input::OCCUPIED => Reason::Input,
        _ if game.invalid_reason() == Reason::Focus => Reason::Focus,
        input::OUTSIDE => Reason::Pointer,
        "" if captured.elapsed() > MAX_AGE => Reason::Stale,
        "" => Reason::Cancelled,
        _ => Reason::Failed,
    };
    diag::blocked(feature, reason);
}
// Pace idle scans from the start of the round. Active prompts retain the
// short confirmation delay or a per-action deadline based on the last send.
fn idle_wait(elapsed: Duration) -> Duration {
    IDLE_INTERVAL.saturating_sub(elapsed)
}
// A queued sample or an empty poll cannot authorize a press. Do not mistake
// either for loss of the HUD until the last accepted evidence actually expires.
fn awaiting_feed_frame(
    last: Option<Instant>,
    released: Instant,
    captured: Option<Instant>,
    now: Instant,
) -> bool {
    last.is_some_and(|at| now.saturating_duration_since(at) <= MAX_AGE)
        && captured.is_none_or(|at| at <= released)
}
fn fresh_frame(
    seq: u64,
    after: Instant,
    frame: &crate::realtime::Capture<'_>,
    now: Instant,
) -> bool {
    frame.seq > seq
        && frame.captured > after
        && now
            .checked_duration_since(frame.captured)
            .is_some_and(|age| age <= MAX_AGE)
        && frame.bgra.len() == 1280 * 720 * 4
}
fn monitor(
    state: &Control,
    token: u64,
    edges: &mut Edges,
    app: &AppHandle,
) -> Result<(), &'static str> {
    let region: Region = if token & FEEDING != 0 {
        Some(hud)
    } else {
        None
    };
    let game = Game::bind(region)?;
    let mut source = Source::with_region(
        game.hwnd,
        game.rect,
        region,
        token & DIALOGUE != 0,
        token & SKIP != 0,
        token & GATHER != 0,
    )?;
    let mut seq = 0;
    let reel_listener = (token & REEL != 0).then(input::ReelListener::new);
    let mut after = Instant::now();
    let mut feed_frame = None;
    state.report(token, "");
    while state.gate.load(SeqCst) == token {
        let round = Instant::now();
        // Source validates foreground, PID, geometry and occlusion both sides
        // of capture. Check the bound DPI here and revalidate after detection.
        if unsafe { GetDpiForWindow(game.hwnd) } != game.dpi {
            return Err(win::MOVED);
        }
        let full_before = region.is_none() || game.valid();
        let before = if token & (DIALOGUE | SKIP) != 0 {
            input::last_input()
        } else {
            None
        };
        let request = state.scanner.request(token, &game);
        let sample = source.next_with_raw(request.as_ref().map(|r| r.rect()))?;
        let received = Instant::now();
        if awaiting_feed_frame(
            feed_frame,
            after,
            sample.as_ref().map(|f| f.captured),
            received,
        ) {
            edges.interrupt_prompts();
            thread::park_timeout(crate::timing::assist::PULSE_POLL);
            continue;
        }
        if feed_frame
            .take()
            .is_some_and(|last| received.saturating_duration_since(last) > MAX_AGE)
        {
            edges.feeding.trace.stop("fresh_frame_timeout");
            edges.feeding.interrupt();
        }
        let Some(frame) = sample else {
            edges.feeding.trace.stop("empty_frame");
            diag::blocked(Feature::Experience, Reason::Empty);
            edges.interrupt();
            thread::park_timeout(idle_wait(round.elapsed()));
            continue;
        };
        if !fresh_frame(seq, after, &frame, Instant::now()) {
            edges.feeding.trace.stop("stale");
            diag::blocked(Feature::Experience, Reason::Stale);
            return Err("画面无效或已过期，等待重试");
        }
        seq = frame.seq;
        let elapsed = frame.captured.duration_since(after);
        after = frame.captured;
        let feed_only = !full_before || (region.is_some() && !game.valid());
        // A notice on a black screen cannot make the food HUD valid.
        let first = if feed_only { HUD_ROW } else { 0 };
        if !edges.usable(&frame.bgra[first * 1280 * 4..], elapsed) {
            diag::blocked(Feature::Experience, Reason::Black);
            state.report(token, "游戏画面暂不可用，等待恢复");
            thread::park_timeout(idle_wait(round.elapsed()));
            continue;
        }
        let started = diag::is_enabled().then(Instant::now);
        let icons = if feed_only {
            [false; 4]
        } else {
            vision::detect(frame.bgra)
        };
        // Keep any manual left transition across both prompt captures, even
        // if an intervening readback is empty or the HUD is partly covered.
        if !feed_only {
            if let Some(Ok(listener)) = &reel_listener {
                listener.observe_prompt(icons[0]);
            }
        }
        // A Z hint alone is part of the normal HUD. It must never participate in
        // mouse conflict detection or suppress another action.
        let arrow = if !feed_only && token & (DIALOGUE | SKIP) != 0 {
            dialogue::detect(frame.bgra)
        } else {
            None
        };
        let target = arrow.filter(|_| token & DIALOGUE != 0);
        let stamina = if token & FEEDING != 0 {
            feed::probe(frame.bgra)
        } else {
            feed::Stamina::default()
        };
        let detected = stamina.low();
        let skip_prompt = if !feed_only && token & SKIP != 0 {
            skip::Prompt::detect(
                frame.bgra,
                icons.contains(&true) || arrow.is_some() || detected,
            )
        } else {
            skip::Prompt::Absent
        };
        let skipping = skip_prompt != skip::Prompt::Absent;
        let check_feed = !skipping && target.is_none() && can_feed(token, icons);
        let empty = detected && feed::no_food(frame.bgra);
        let hits = if let Some(start) = started {
            diag::timing(Feature::Experience, start.elapsed());
            let hits =
                hit_mask(token, icons, detected, target.is_some()) | (skipping as u64) * SKIP;
            record_hits(hits, None);
            hits
        } else {
            0
        };
        let stale = frame.captured.elapsed() > MAX_AGE;
        if stale || !game.valid_for_feed() {
            edges.feeding.trace.stop(if stale {
                "stale"
            } else if game.invalid_reason() == Reason::Focus {
                "focus"
            } else {
                "blocked"
            });
            if hits != 0 {
                record_hits(
                    hits,
                    Some(if stale {
                        Reason::Stale
                    } else {
                        game.invalid_reason()
                    }),
                );
            }
            return Err(if stale {
                "画面已过期，等待重试"
            } else {
                BLOCKED
            });
        }
        if state.gate.load(SeqCst) != token {
            record_hits(hits, Some(Reason::Cancelled));
            break;
        }
        if token & GATHER != 0 {
            if feed_only {
                edges.gather.interrupt();
                diag::blocked(Feature::Gather, Reason::Obscured);
            } else if let Some(request) = edges.gather.observe(frame.bgra, frame.captured) {
                edges.feeding.trace.stop("gather");
                drop(source);
                gather::start(state, token, app, &game, request);
                edges.interrupt();
                break;
            }
        }
        let (signals, availability) = if token & FEEDING != 0 {
            let signals = feed::read(frame.bgra);
            (
                signals,
                edges
                    .feeding
                    .readiness
                    .observe_sample(signals, frame.captured, detected),
            )
        } else {
            (feed::Icons::default(), feed::Availability::default())
        };
        let now = Instant::now();
        let cost = now.duration_since(round);
        let action =
            edges
                .feeding
                .decide(detected, empty, check_feed, &availability, frame.captured);
        let feeding = &mut edges.feeding;
        if !diag::is_enabled() || token & FEEDING == 0 {
            feeding.trace.clear();
        } else if let Some((key_visible, orange_bounds, stroke_pixels)) =
            feed::evidence(frame.bgra, stamina, feeding.trace.active())
        {
            let reason = if availability.confirmed {
                if signals.fork { "fork_confirmed" } else { "cup_confirmed" }
            } else if !detected && feeding.readiness.pending() {
                "low_missing"
            } else if !detected
                && (stamina == feed::Stamina::NoInk
                    || (!key_visible && stamina != feed::Stamina::MissingZ))
            {
                "low_gone"
            } else if !detected {
                "digit_rejected"
            } else if empty {
                "no_food"
            } else if signals.cup {
                "cup_visible"
            } else if signals.fork {
                "fork_visible"
            } else if availability.consuming {
                "meal_latched"
            } else if !check_feed {
                "conflict"
            } else if !availability.ready {
                "wait_runner"
            } else if feeding.failed {
                "suppressed"
            } else if action == FeedAction::Press {
                "plan"
            } else if matches!(action, FeedAction::Cooldown(_)) {
                "cooldown"
            } else {
                "restock_check"
            };
            feeding.trace.observe(
                diag::FeedFrame {
                    key_visible,
                    orange_bounds,
                    stroke_pixels,
                    stamina: stamina.label(),
                    running: signals.running,
                    cup: signals.cup,
                    fork: signals.fork,
                    consuming: availability.consuming,
                    empty,
                    allowed: check_feed,
                },
                reason,
            );
        }
        if action == FeedAction::Notify {
            diag::hit(Feature::FoodNotice);
            let handle = app.clone();
            if app
                .run_on_main_thread(move || {
                    let state = handle.state::<Arc<Control>>();
                    if state.gate.load(SeqCst) & !BUSY != token {
                        diag::blocked(Feature::FoodNotice, Reason::Cancelled);
                    } else if !win::game_foreground() {
                        diag::blocked(Feature::FoodNotice, Reason::Focus);
                    } else {
                        win::food_notice(EMPTY);
                        diag::sent(Feature::FoodNotice);
                    }
                })
                .is_err()
            {
                diag::blocked(Feature::FoodNotice, Reason::Failed);
            }
        }
        // No pending input by default, including conflicts, failed input,
        // empty food and a latched reel. Only confirmations and repeats hurry.
        let mut wait = None;
        let mouse_icon = icons.iter().any(|&hit| hit);
        if feed_only {
            // Do not treat a covered prompt as absent or allow a previous
            // candidate to survive. Only the independent food evidence is valid.
            edges.interrupt_prompts();
        }
        let conflict =
            skip_prompt == skip::Prompt::Conflict || target.is_some() && (mouse_icon || detected);
        let skip_target = if !feed_only {
            edges.skip.observe(skip_prompt, now)
        } else {
            None
        };
        if conflict || ((skipping || target.is_some() || mouse_icon) && !game.valid()) {
            let pending = if action == FeedAction::Press {
                hits
            } else {
                hits & !FEEDING
            };
            if pending != 0 {
                record_hits(
                    pending,
                    Some(if conflict {
                        Reason::Conflict
                    } else {
                        game.invalid_reason()
                    }),
                );
            }
            // An automatic notification may allow keyboard detection, but it
            // cannot authorize a mouse click or consume the waiting mouse prompt.
            edges.interrupt();
        } else if skipping {
            edges.arrow.interrupt();
            edges.reel_previous = false;
            edges.reel_absent = None;
            if let Some(button) = skip_target {
                let Some(lease) = state.reserve(token) else {
                    diag::blocked(Feature::Skip, Reason::Busy);
                    break;
                };
                let result = dialog_click::perform(
                    &lease,
                    &game,
                    frame.captured,
                    dialog_click::Target::Skip(button),
                    before,
                );
                drop(lease);
                match result {
                    Ok(()) => diag::sent(Feature::Skip),
                    Err(error) => {
                        mouse_error(Feature::Skip, error, &game, frame.captured);
                        state.skip_failed(
                            token,
                            if error == input::OCCUPIED {
                                "请松开按键和鼠标"
                            } else {
                                error
                            },
                        );
                    }
                }
                after = Instant::now();
                edges.skip.finish(button, result, after);
                if result.is_ok() {
                    Assist::Skip.report(match button {
                        skip::Target::Button(..) => "点击右上角",
                        skip::Target::Feast => "点击空白处",
                    });
                }
                state.report(token, result.err().unwrap_or(""));
            } else {
                diag::blocked(Feature::Skip, Reason::Confirm);
                if edges.skip.confirming() {
                    wait = Some(CONFIRM_WAIT);
                }
            }
        } else if let Some(point) = if feed_only {
            None
        } else {
            edges.arrow.observe(target, now)
        } {
            let Some(lease) = state.reserve_action(token, false) else {
                diag::blocked(Feature::Dialogue, Reason::Busy);
                break;
            };
            let result = dialog_click::perform(
                &lease,
                &game,
                frame.captured,
                dialog_click::Target::Dialogue(point),
                before,
            );
            drop(lease);
            match result {
                Ok(()) => diag::sent(Feature::Dialogue),
                Err(error) => mouse_error(Feature::Dialogue, error, &game, frame.captured),
            }
            after = Instant::now();
            edges.arrow.finish(result, after);
            if result.is_ok() {
                wait = Some(edges.arrow.repeat.wait(after, cost));
                Assist::Dialogue.report("点击下一句");
            }
            state.report(token, result.err().unwrap_or(""));
        } else if target.is_some() {
            if hits & DIALOGUE != 0 {
                diag::blocked(Feature::Dialogue, wait_reason(&edges.arrow.repeat, now));
            }
            // Never fall through to another action while the arrow is stabilizing
            // or rate limited. Recheck an early frame without an extra 32 ms delay.
            edges.reel_previous = false;
            edges.reel_absent = None;
            if edges.arrow.repeat.ready(now) {
                wait = Some(CONFIRM_WAIT);
            } else if !edges.arrow.repeat.failed {
                wait = Some(edges.arrow.repeat.wait(Instant::now(), cost));
            }
        } else if let Some(prompt) = if feed_only {
            None
        } else {
            let prompt = edges.observe(icons, token, frame.captured);
            if edges.reel_previous && !edges.reel_latched {
                wait = Some(CONFIRM_WAIT);
            }
            let mouse_hits = hits & ICONS;
            if mouse_hits != 0 && prompt.is_none() {
                let reason = if icons.iter().filter(|&&hit| hit).count() > 1 {
                    Reason::Conflict
                } else if edges.reel_latched {
                    Reason::Suppressed
                } else {
                    Reason::Confirm
                };
                record_hits(mouse_hits, Some(reason));
            }
            prompt
        } {
            if prompt == Prompt::Reel {
                let run = diag::ReelRun::new();
                let Some(lease) = state.reserve_reel(token) else {
                    run.log("rejected", "busy", Duration::ZERO, frame.captured.elapsed());
                    diag::blocked(Feature::Reel, Reason::Busy);
                    break;
                };
                let result = match reel_listener.as_ref() {
                    Some(Ok(listener)) => input::reel(&lease, &game, frame.captured, listener, run),
                    _ => {
                        run.log(
                            "rejected",
                            "listener",
                            Duration::ZERO,
                            frame.captured.elapsed(),
                        );
                        Err(input::NO_LISTENER)
                    }
                };
                drop(lease);
                if let Err(error) = result {
                    mouse_error(Feature::Reel, error, &game, frame.captured);
                }
                edges.finish_reel(result);
                after = Instant::now();
                state.report(token, result.err().unwrap_or(""));
            } else {
                let (repeat, feature, error) = if let Prompt::Pulse(pulse) = prompt {
                    (&mut edges.pulse, pulse.action().1, input::FAILED)
                } else {
                    (&mut edges.vault, Feature::Vault, "系统未接受空格键输入")
                };
                if repeat.ready(now) {
                    let Some(lease) = state.reserve_action(token, false) else {
                        diag::blocked(feature, Reason::Busy);
                        break;
                    };
                    let mut message = "";
                    let mut down = None;
                    let result = if let Prompt::Pulse(pulse) = prompt {
                        let caught = input::pulse(pulse, &lease, &game, frame.captured);
                        if let Err(reason) = caught {
                            mouse_error(feature, reason, &game, frame.captured);
                        }
                        match caught {
                            Ok(sent) => {
                                down = Some(sent);
                                input::FeedResult::Handled
                            }
                            Err(input::FAILED) => input::FeedResult::Failed,
                            Err(reason) => {
                                message = reason;
                                input::FeedResult::Deferred
                            }
                        }
                    } else {
                        input::vault(&lease, &game, frame.captured)
                    };
                    drop(lease);
                    after = Instant::now();
                    repeat.finish(result, down.unwrap_or(after));
                    if result == input::FeedResult::Handled {
                        wait = Some(repeat.wait(after, cost));
                        match prompt {
                            Prompt::Pulse(Pulse::Catch) => Assist::Catch.report("短按左键"),
                            Prompt::Pulse(Pulse::Shell) => Assist::Shell.report("采集贝壳"),
                            Prompt::Vault => Assist::Vault.report("按下空格"),
                            Prompt::Reel => (),
                        }
                    }
                    state.report(token, if repeat.failed { error } else { message });
                } else {
                    diag::blocked(feature, wait_reason(repeat, now));
                    if !repeat.failed {
                        wait = Some(repeat.wait(Instant::now(), cost));
                    }
                }
            }
        } else if let FeedAction::Cooldown(deadline) = action {
            // Keep observing for a meal icon, lost stamina or empty food.
            // Never queue a press from a frame captured before the deadline.
            feed_frame = Some(frame.captured);
            wait = Some(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(CONFIRM_WAIT),
            );
        } else if action == FeedAction::Press {
            let Some(lease) = state.reserve_action(token, false) else {
                diag::blocked(Feature::Feed, Reason::Busy);
                edges.feeding.trace.stop("busy");
                break;
            };
            let result =
                input::perform_feed(&lease, &game, frame.captured, &mut edges.feeding.last_down);
            drop(lease);
            edges.interrupt_prompts();
            after = Instant::now();
            edges.feeding.finish(result);
            if result == input::FeedResult::Handled {
                // The completed hold already paced this iteration. Request the next
                // frame immediately; fresh_frame rejects anything captured before UP.
                feed_frame = Some(frame.captured);
                wait = Some(Duration::ZERO);
            }
            state.report(token, edges.feeding.message());
        } else if check_feed || !icons.iter().any(|&v| v) {
            state.report(
                token,
                if detected {
                    edges.feeding.message()
                } else {
                    ""
                },
            );
        }
        let finished = Instant::now();
        if let Some(r) = request.filter(|_| !feed_only) {
            r.finish(frame.captured, frame.rect, frame.raw);
        }
        let remaining = match wait {
            Some(delay) => delay.saturating_sub(finished.elapsed()),
            None => idle_wait(round.elapsed()),
        };
        if !remaining.is_zero() && state.gate.load(SeqCst) == token {
            thread::park_timeout(remaining);
        }
    }
    Ok(())
}
fn visibility_reason(reason: &str) -> Option<Reason> {
    match reason {
        WAIT | win::FOREGROUND => Some(Reason::Focus),
        win::OBSCURED => Some(Reason::Obscured),
        win::OFFSCREEN => Some(Reason::Offscreen),
        win::MOVED => Some(Reason::WindowMoved),
        BLOCKED => Some(Reason::Blocked),
        _ => None,
    }
}
fn run(state: &Control, app: &AppHandle) {
    let mut edges = Edges::default();
    loop {
        let token = state.gate.load(SeqCst);
        if token & CLOSED != 0 {
            return;
        }
        if token & BACKPACK != 0 {
            edges.interrupt();
            backpack_shortcut::run(state, token, app);
            continue;
        }
        if token & FEEDING == 0 {
            edges.feeding.empty = false;
            edges.feeding.failed = false;
        }
        if token & ACTIONS == 0 || token & (COOKING | CONTINUOUS) != 0 {
            thread::park();
            continue;
        }
        edges.interrupt();
        if let Err(reason) = monitor(state, token, &mut edges, app) {
            edges.feeding.trace.stop(match visibility_reason(reason) {
                Some(Reason::Focus) => "focus",
                Some(Reason::Obscured) => "obscured",
                Some(Reason::WindowMoved) => "window_moved",
                Some(Reason::Offscreen) => "offscreen",
                Some(_) => "blocked",
                None => "capture_failed",
            });
            if let Some(code) = visibility_reason(reason) {
                diag::blocked(Feature::Experience, code);
            }
            state.report(token, reason);
            thread::park_timeout(Duration::from_millis(250))
        } else {
            let next = state.gate.load(SeqCst);
            edges.feeding.trace.stop(if next & FEEDING == 0 {
                "disabled"
            } else {
                "task_changed"
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visibility_failures_keep_the_specific_reason() {
        assert_eq!(visibility_reason(WAIT), Some(Reason::Focus));
        assert_eq!(visibility_reason(win::FOREGROUND), Some(Reason::Focus));
        assert_eq!(visibility_reason(win::OBSCURED), Some(Reason::Obscured));
        assert_eq!(visibility_reason(win::OFFSCREEN), Some(Reason::Offscreen));
        assert_eq!(visibility_reason(win::MOVED), Some(Reason::WindowMoved));
        assert_eq!(visibility_reason(BLOCKED), Some(Reason::Blocked));
        assert_eq!(visibility_reason("other"), None);
    }
    #[test]
    fn repeated_feeding_does_not_change_other_action_deadlines() {
        let start = Instant::now();
        let mut f = Feeding::default();
        let mut other = Repeat::default();
        other.sent(start);
        f.finish(input::FeedResult::Handled);
        assert!(!other.ready(start));
        assert!(other.ready(start + Duration::from_millis(50)));
    }

    #[test]
    fn restore_and_failed_save_never_prevent_switching_off() {
        let state = Control::default();
        let all = Experience {
            feed_interval_ms: Some(1250),
            reel: true,
            catching: true,
            shell: true,
            vault: true,
            feeding: true,
            dialogue: true,
            skip: true,
            gather: true,
            unlock: true,
        };
        assert!(state.configure(all, |_| panic!("not ready")).is_err());
        assert_eq!(state.gate.load(SeqCst) & ENABLED, 0);
        let mut ready = Persistence::default();
        ready.settings_ready = true;
        state.restore(ready, Some((all, GatherWhitelist::default())));
        assert_eq!(state.legacy_feed_interval.get(), Some(&Some(1250)));
        // Without a scanner thread, even a saved opt-in cannot start unlock.
        assert_eq!(state.gate.load(SeqCst) & ENABLED, ACTIONS);
        let off = Experience::default();
        let status = state
            .configure(off, |saved| {
                assert_eq!(saved, off);
                assert_eq!(state.gate.load(SeqCst) & ENABLED, 0);
                Err("只读".into())
            })
            .unwrap();
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(json["skip"], false);
        assert_eq!(json["settingsReady"], true);
        assert!(json["persistenceError"]
            .as_str()
            .unwrap()
            .contains("旧设置"));
        assert_eq!(serde_json::to_value(state.status()).unwrap(), json);
        state.configure(off, |_| Ok(())).unwrap();
        assert!(serde_json::to_value(state.status()).unwrap()["persistenceError"].is_null());
        for flag in [FAULT, CLOSED, UNAVAILABLE] {
            state.update(|_| flag);
            state.apply(all);
            assert_eq!(state.gate.load(SeqCst) & (flag | ENABLED), flag);
        }
    }
    #[test]
    fn only_current_skip_errors_survive_worker_transitions() {
        let state = Control::default();
        state.update(|_| SKIP);
        let token = state.gate.load(SeqCst);
        state.skip_failed(token, input::OUTSIDE);
        state.report(token, "");
        assert!(state.pause());
        assert_eq!(state.status().skip_error, Some(input::OUTSIDE));
        let cooking = state.cooking_skip().unwrap();
        state.skip_failed(cooking, input::FAILED);
        state.skip_failed(cooking, "");
        state.update(|v| v & !COOKING);
        assert_eq!(state.status().skip_error, Some(input::FAILED));
        state.update(|v| v & !SKIP);
        assert_eq!(state.status().skip_error, None);
        state.update(|v| v | SKIP);
        state.skip_failed(token, input::FAILED);
        state.skip_failed(cooking, input::OUTSIDE);
        assert_eq!(state.status().skip_error, None);
    }
    #[test]
    fn skip_defaults_off_and_only_one_worker_can_use_the_current_token() {
        let state = Control::default();
        assert!(!state.status().skip);
        assert_eq!(state.cooking_skip(), None);
        state.update(|_| SKIP);
        let token = state.gate.load(SeqCst);
        assert!(state.status().skip);
        assert!(state.cooking_skip().is_none());
        let lease = state.reserve(token).unwrap();
        assert!(!state.pause());
        assert!(!lease.valid());
        drop(lease);
        assert!(state.pause());
        let cooking = state.cooking_skip().unwrap();
        assert!(state.reserve(cooking).is_none());
        assert!(state.status().message.contains("仅自动跳过生效"));
        state.update(|v| v & !SKIP);
        assert!(state.cooking_skip().is_none());
        state.update(|v| v | SKIP);
        assert_ne!(state.cooking_skip(), Some(cooking));
        state.update(|v| v & !COOKING);
        assert!(state.cooking_skip().is_none());
        assert!(state.reserve(token).is_none());
        assert!(state.reserve(state.gate.load(SeqCst)).is_some());
        for flag in [BUSY, CLOSED, FAULT, UNAVAILABLE] {
            state.gate.store(SKIP | COOKING | flag, SeqCst);
            assert!(state.cooking_skip().is_none());
        }
    }
    #[test]
    fn queued_or_empty_polls_do_not_end_a_burst_or_extend_its_deadline() {
        let last = Instant::now();
        let released = last + Duration::from_millis(FEED_HOLD_MS);
        let next = released + Duration::from_millis(1);
        for queued in [None, Some(last), Some(released)] {
            assert!(awaiting_feed_frame(Some(last), released, queued, next));
            assert!(!awaiting_feed_frame(None, released, queued, next));
            assert!(!awaiting_feed_frame(
                Some(last),
                released,
                queued,
                last + MAX_AGE + Duration::from_millis(1)
            ));
        }
        assert!(!awaiting_feed_frame(Some(last), released, Some(next), next));
    }
    #[test]
    fn only_fresh_complete_frames_and_visible_pixels_can_confirm_a_prompt() {
        let start = Instant::now();
        let captured = start + Duration::from_millis(10);
        let mut pixels = vec![0; 1280 * 720 * 4];
        let mut frame = crate::realtime::Capture {
            reel_timing: None,
            seq: 2,
            captured,
            bgra: &pixels,
            raw: &[],
            rect: RECT::default(),
        };
        assert!(fresh_frame(1, start, &frame, captured + MAX_AGE));
        assert!(!fresh_frame(2, start, &frame, captured));
        assert!(!fresh_frame(1, captured, &frame, captured));
        assert!(!fresh_frame(1, start, &frame, start));
        assert!(!fresh_frame(
            1,
            start,
            &frame,
            captured + MAX_AGE + Duration::from_millis(1)
        ));
        frame.bgra = &pixels[..pixels.len() - 4];
        assert!(!fresh_frame(1, start, &frame, captured));
        let mut edges = Edges::default();
        edges.reel_previous = true;
        pixels[3] = 255;
        assert!(!edges.usable(&pixels, Duration::ZERO));
        assert!(!edges.reel_previous);
        pixels[2] = 8;
        assert!(edges.usable(&pixels, Duration::ZERO));
        assert!(!edges.usable(&pixels[HUD_ROW * 1280 * 4..], Duration::ZERO));
        pixels[HUD_ROW * 1280 * 4] = 8;
        assert!(edges.usable(&pixels[HUD_ROW * 1280 * 4..], Duration::ZERO));
    }
    #[test]
    fn idle_wait_accounts_for_capture_detection_and_shared_work() {
        for (cost, wait) in [(0, 80), (9, 71), (67, 13), (80, 0), (112, 0)] {
            assert_eq!(
                idle_wait(Duration::from_millis(cost)),
                Duration::from_millis(wait)
            );
        }
    }
    #[test]
    fn failed_pulse_is_suppressed_only_for_the_same_icon() {
        let mut edges = Edges::default();
        let now = Instant::now();
        for icon in [
            [false, true, false, false],
            [false, false, false, true],
            [false, true, false, false],
        ] {
            assert!(edges.observe(icon, ENABLED, now).is_some());
            assert!(edges.pulse.ready(now));
            edges.pulse.finish(input::FeedResult::Failed, now);
            assert!(edges
                .observe([false, true, false, true], ENABLED, now)
                .is_none());
            assert!(edges.observe(icon, ENABLED, now).is_some());
            assert!(!edges.pulse.ready(now));
        }
    }
    #[test]
    fn shell_does_not_alias_epoch_or_feed_and_shares_the_button_deadline() {
        let state = Control::default();
        let shell = [false, false, false, true];
        let mut edges = Edges::default();
        let now = Instant::now();
        for _ in 0..3 {
            state.update(|v| v | FEEDING | CATCHING);
            assert!(!state.status().shell);
            let token = state.gate.load(SeqCst);
            assert_eq!(hit_mask(token, shell, false, false), 0);
            assert!(can_feed(token, shell));
            assert_eq!(edges.observe(shell, token, now), None);
        }
        edges.pulse.finish(input::FeedResult::Handled, now);
        edges.interrupt();
        state.update(|v| (v & !CATCHING) | SHELL);
        assert!(state.status().shell && !state.status().catching);
        let token = state.gate.load(SeqCst);
        assert_eq!(hit_mask(token, shell, false, false), SHELL);
        assert!(!can_feed(token, shell));
        assert_eq!(edges.observe([false, true, false, true], token, now), None);
        assert_eq!(
            edges.observe(shell, token, now),
            Some(Prompt::Pulse(Pulse::Shell))
        );
        assert!(!edges.pulse.ready(now + Duration::from_millis(49)));
        assert!(edges.pulse.ready(now + Duration::from_millis(50)));
    }
    #[test]
    fn diagnostic_hits_exclude_disabled_assists_and_separate_waits() {
        let all = [true; 4];
        assert_eq!(
            hit_mask(ENABLED, all, true, true),
            ACTIONS & !(SKIP | GATHER)
        );
        assert_eq!(hit_mask(CATCHING | UNLOCK, all, true, true), CATCHING);
        assert_eq!(hit_mask(ENABLED, [false; 4], false, false), 0);
        let now = Instant::now();
        let mut repeat = InputRepeat::default();
        assert_eq!(wait_reason(&repeat, now), Reason::Confirm);
        repeat.finish(input::FeedResult::Handled, now);
        assert_eq!(wait_reason(&repeat, now), Reason::Cooldown);
        repeat.finish(input::FeedResult::Failed, now);
        assert_eq!(wait_reason(&repeat, now), Reason::Suppressed);
    }
    #[test]
    fn all_off_and_four_independent_edges() {
        let state = Control::default();
        let status = state.status();
        assert!(
            !status.reel
                && !status.catching
                && !status.shell
                && !status.vault
                && !status.feeding
                && !status.unlock
                && !status.dialogue
                && !status.skip
        );
        assert!(state.reserve(0).is_none());
        for (i, bit) in [REEL, CATCHING, VAULT, SHELL].into_iter().enumerate() {
            let mut icons = [false; 4];
            icons[i] = true;
            let mut edges = Edges::default();
            let now = Instant::now();
            for _ in 0..2 {
                assert_eq!(edges.observe(icons, ENABLED ^ bit, now), None)
            }
            let expected = [
                None,
                Some(Prompt::Pulse(Pulse::Catch)),
                Some(Prompt::Vault),
                Some(Prompt::Pulse(Pulse::Shell)),
            ][i];
            assert_eq!(edges.observe(icons, bit, now), expected);
            if i == 0 {
                assert_eq!(edges.observe(icons, REEL, now), Some(Prompt::Reel));
                assert_eq!(edges.observe(icons, REEL, now), None);
            }
        }
    }
    #[test]
    fn release_or_cooking_does_not_rearm_persistent_reel() {
        let mut e = Edges::default();
        let icon = [true, false, false, false];
        let start = Instant::now();
        let see = |e: &mut Edges, present: bool, ms| {
            e.observe(
                if present { icon } else { [false; 4] },
                ENABLED,
                start + Duration::from_millis(ms),
            )
        };
        assert_eq!(see(&mut e, true, 0), None);
        assert_eq!(see(&mut e, true, 40), Some(Prompt::Reel));
        e.interrupt();
        assert_eq!(see(&mut e, false, 90), None);
        e.interrupt();
        assert_eq!(see(&mut e, false, 500), None);
        assert_eq!(see(&mut e, true, 550), None);
        assert_eq!(see(&mut e, true, 590), None);
        for ms in [630, 690, 750] {
            assert_eq!(see(&mut e, false, ms), None)
        }
        assert_eq!(see(&mut e, true, 810), None);
        assert_eq!(see(&mut e, true, 870), Some(Prompt::Reel));
    }
    #[test]
    fn active_input_and_stale_frames_are_exclusive_with_cooking() {
        let state = Control::default();
        state.update(|_| ENABLED);
        let token = state.gate.load(SeqCst);
        let input = state.reserve(token).unwrap();
        assert!(input.valid());
        assert!(!state.pause());
        assert!(!input.valid());
        assert!(!state.pause());
        drop(input);
        assert!(state.pause());
        assert!(state.reserve(state.gate.load(SeqCst)).is_none());
        state.update(|v| v & !COOKING);
        assert!(state.reserve(token).is_none());
        let input = state.reserve(state.gate.load(SeqCst)).unwrap();
        state.update(|v| v & !ENABLED);
        assert!(!input.valid());
        drop(input);
        state.update(|v| v | CLOSED);
        assert!(!state.pause());
        assert!(state.reserve(token).is_none());
    }

    #[test]
    fn conflict_does_not_clear_latches_or_count_as_disappearance() {
        let mut edges = Edges::default();
        let now = Instant::now();
        let icon = [true, false, false, false];
        assert_eq!(edges.observe(icon, 1, now), None);
        assert_eq!(edges.observe(icon, 1, now), Some(Prompt::Reel));
        edges.finish_reel(Ok(()));
        for i in 1..6 {
            assert_eq!(
                edges.observe(
                    [true, true, false, false],
                    1,
                    now + Duration::from_millis(i * 100)
                ),
                None
            );
        }
        for _ in 0..3 {
            assert_eq!(edges.observe(icon, 1, now + Duration::from_secs(1)), None)
        }
    }
    #[test]
    fn reel_lease_survives_shortcut_refusal_until_disabled_or_released() {
        let state = Control::default();
        state.update(|_| REEL | SKIP);
        let token = state.gate.load(SeqCst);
        let lease = state.reserve_reel(token).unwrap();
        for down in [false, true, false] {
            state.down.store(down, SeqCst);
            assert!(!state.pause());
            assert!(lease.valid());
            assert!(state.reserve(token).is_none());
            assert!(state.status().reel);
        }
        state.update(|v| v & !REEL);
        assert!(!lease.valid());
        drop(lease);
        assert_eq!(
            state.gate.load(SeqCst) & (REEL_ACTIVE | BUSY | ENABLED),
            SKIP
        );
        assert!(state.pause());
    }

    #[test]
    fn outside_or_occupied_can_retry_but_manual_release_cannot() {
        let mut edges = Edges::default();
        let now = Instant::now();
        let icon = [true, false, false, false];
        for result in [Err(input::OUTSIDE), Err(input::OCCUPIED), Ok(())] {
            assert_eq!(edges.observe(icon, REEL, now), None);
            assert_eq!(edges.observe(icon, REEL, now), Some(Prompt::Reel));
            edges.finish_reel(result);
        }
        assert_eq!(edges.observe(icon, REEL, now), None);
        assert_eq!(edges.observe(icon, REEL, now), None);
    }

    #[test]
    fn repeat_icons_fire_immediately_and_only_on_fresh_unambiguous_frames() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for (icon, bit, prompt) in [
            (
                [false, true, false, false],
                CATCHING,
                Prompt::Pulse(Pulse::Catch),
            ),
            ([false, false, true, false], VAULT, Prompt::Vault),
            (
                [false, false, false, true],
                SHELL,
                Prompt::Pulse(Pulse::Shell),
            ),
        ] {
            let mut edges = Edges::default();
            let mut sends = vec![];
            for ms in [0, 1, 49, 50, 51, 52, 104, 106, 305, 306, 357] {
                assert_eq!(edges.observe(icon, bit, at(ms)), Some(prompt));
                let repeat = if bit == VAULT {
                    &mut edges.vault
                } else {
                    &mut edges.pulse
                };
                if repeat.ready(at(ms)) {
                    sends.push(ms);
                    repeat.finish(input::FeedResult::Handled, at(ms + 2));
                    assert_eq!(
                        repeat.wait(at(ms + 2), Duration::from_millis(20)),
                        Duration::from_millis(30)
                    );
                }
                edges.interrupt(); // no rate limit bypass on quick resume
            }
            assert_eq!(sends, [0, 52, 104, 305, 357]);
            assert!(!edges.usable(&[0, 0, 0, 255], Duration::from_millis(100)));
            assert_eq!(edges.observe([false; 4], bit, at(500)), None);
            assert_eq!(
                edges.observe([false, true, true, false], bit, at(550)),
                None
            );
            assert_eq!(edges.observe(icon, ENABLED ^ bit, at(600)), None);
            assert_eq!(edges.observe(icon, bit, at(650)), Some(prompt));
        }
    }

    #[test]
    fn failed_repeats_wait_for_clear_and_short_inputs_do_not_reset_unlock() {
        let mut edges = Edges::default();
        let now = Instant::now();
        edges.vault.finish(input::FeedResult::Failed, now);
        edges.observe([false, true, true, false], ENABLED, now);
        assert!(!edges.vault.ready(now));
        edges.observe([false; 4], ENABLED, now);
        assert!(edges.vault.ready(now));
        let state = Control::default();
        state.update(|_| ENABLED);
        let token = state.gate.load(SeqCst);
        let lease = state.reserve_action(token, false).unwrap();
        assert_eq!(state.gate.load(SeqCst), token);
        assert!(state.reserve(token).is_none());
        assert!(!state.pause());
        assert!(!lease.valid());
        assert_eq!(state.gate.load(SeqCst) & COOKING, 0);
        drop(lease);
        assert!(state.pause());
        assert!(state.reserve_action(token, false).is_none());
        assert!(!state.reserved.load(SeqCst));
    }

    #[test]
    fn racing_cooking_and_short_input_cannot_both_acquire() {
        for _ in 0..32 {
            let state = Control::default();
            state.update(|_| ENABLED);
            let token = state.gate.load(SeqCst);
            let barrier = std::sync::Barrier::new(2);
            thread::scope(|scope| {
                let cooking = scope.spawn(|| {
                    barrier.wait();
                    state.pause()
                });
                barrier.wait();
                let lease = state.reserve_action(token, false);
                let won = cooking.join().unwrap();
                // Both can decline if pause invalidates the token mid-reservation.
                assert!(!won || lease.is_none());
                assert_eq!(state.gate.load(SeqCst) & COOKING != 0, won);
                if let Some(input) = lease {
                    assert!(!input.valid());
                }
            });
            assert!(!state.reserved.load(SeqCst));
        }
    }

    #[test]
    fn running_allows_immediate_feed_and_cup_confirms_even_without_low_stamina() {
        let mut edges = Edges::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let step = |edges: &mut Edges, ms, hungry, running, cup| {
            let f = &mut edges.feeding;
            let icons = feed::Icons { running, cup, fork: false };
            let available = f.readiness.observe_sample(icons, at(ms), hungry);
            let action = f.decide(hungry, false, true, &available, at(ms));
            (action, available.confirmed)
        };
        assert_eq!(
            step(&mut edges, 0, true, false, false),
            (FeedAction::None, false)
        );
        assert_eq!(
            step(&mut edges, 80, true, true, false),
            (FeedAction::Press, false)
        );
        edges.interrupt();
        assert_eq!(
            step(&mut edges, 160, true, false, false),
            (FeedAction::None, false)
        );
        assert_eq!(
            step(&mut edges, 240, true, true, false),
            (FeedAction::Press, false)
        );
        edges.feeding.last_down = Some(at(240));
        edges.feeding.finish(input::FeedResult::Handled);
        assert_eq!(
            step(&mut edges, 320, false, true, true),
            (FeedAction::None, true)
        );
        for ms in (400..=2800).step_by(80) {
            assert_eq!(
                step(&mut edges, ms, false, true, true),
                (FeedAction::None, false)
            );
        }
    }
    #[test]
    fn feeding_requires_a_new_frame_at_or_after_each_200ms_deadline() {
        for empty in [false, true] {
            let mut f = Feeding::default();
            let start = Instant::now();
            let mut step = |ms, low, running, missing| {
                let icons = feed::Icons {
                    running,
                    ..feed::Icons::default()
                };
                let a = f
                    .readiness
                    .observe_sample(icons, start + Duration::from_millis(ms), low);
                let captured = start + Duration::from_millis(ms);
                let action = f.decide(low, missing, true, &a, captured);
                if action == FeedAction::Press {
                    f.last_down = Some(captured);
                    f.finish(input::FeedResult::Handled);
                }
                action
            };
            for ms in [0, 200, 425] {
                assert_eq!(step(ms, true, ms == 0, false), FeedAction::Press);
                for offset in [51, 130, 199] {
                    assert_eq!(
                        step(ms + offset, true, false, false),
                        FeedAction::Cooldown(start + Duration::from_millis(ms + 200))
                    );
                }
            }
            assert_eq!(
                step(625, empty, false, empty),
                if empty {
                    FeedAction::Notify
                } else {
                    FeedAction::None
                }
            );
            for ms in [680, 740] {
                assert_eq!(step(ms, true, false, false), FeedAction::None);
            }
            assert_eq!(
                step(800, true, true, false),
                if empty {
                    FeedAction::None
                } else {
                    FeedAction::Press
                }
            );
            assert_eq!(step(1000, true, true, false), FeedAction::Press);
        }
    }
    #[test]
    fn covered_prompts_cannot_keep_evidence_but_clear_food_hud_still_works() {
        let r = hud(RECT {
            left: -2560,
            top: -100,
            right: 0,
            bottom: 1340,
        })
        .unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (-2560, 980, 0, 1340));
        let mut e = Edges::default();
        let now = Instant::now();
        assert_eq!(e.feeding.observe(true, true, true), FeedAction::Notify);
        assert_eq!(e.feeding.observe(true, false, true), FeedAction::None);
        e.arrow.previous = Some((640, 702));
        e.reel_previous = true;
        e.interrupt_prompts();
        assert_eq!(e.arrow.observe(Some((640, 702)), now), None);
        assert_eq!(e.observe([true, false, false, false], ENABLED, now), None);
        assert_eq!(e.feeding.observe(true, false, true), FeedAction::Press);
    }
    #[test]
    fn food_restock_resumes_without_disabling_or_repeating_the_notice() {
        let mut edges = Edges::default();
        let state = Control::default();
        state.update(|_| ENABLED);
        assert_eq!(edges.feeding.observe(false, true, true), FeedAction::None);
        assert_eq!(edges.feeding.observe(true, true, true), FeedAction::Notify);
        for ms in [1, 50, 500, 3000] {
            assert!(!edges.usable(&[0, 0, 0, 255], Duration::from_millis(ms)));
            edges.interrupt();
            assert_eq!(edges.feeding.observe(true, true, true), FeedAction::None);
            assert_eq!(edges.feeding.message(), EMPTY);
        }
        assert_eq!(state.gate.load(SeqCst) & ENABLED, ENABLED);
        assert_eq!(edges.feeding.observe(true, false, true), FeedAction::None);
        assert_eq!(edges.feeding.message(), "");
        assert_eq!(edges.feeding.observe(true, false, true), FeedAction::Press);
        edges.feeding.finish(input::FeedResult::Handled);
        assert_eq!(edges.feeding.observe(true, true, true), FeedAction::Notify);
        assert_eq!(edges.feeding.observe(false, false, true), FeedAction::None);
    }
    #[test]
    fn only_an_accepted_feed_rearms_shortage_even_across_restarts() {
        let mut e = Edges::default();
        assert_eq!(e.feeding.observe(true, true, true), FeedAction::Notify);
        e.feeding.observe(false, false, true);
        assert!(!e.usable(&[0, 0, 0, 255], Duration::from_millis(200)));
        e.feeding.observe(false, false, true);
        assert_eq!(e.feeding.observe(true, true, true), FeedAction::None);
        e.feeding.observe(false, false, true);
        e.feeding.observe(false, false, true);
        assert_eq!(e.feeding.message(), "");
        assert_eq!(e.feeding.observe(true, true, true), FeedAction::None);
        for result in [
            input::FeedResult::Deferred,
            input::FeedResult::Failed,
            input::FeedResult::Handled,
        ] {
            e.interrupt();
            e.feeding.empty = false; // switch off and back on
            assert_eq!(e.feeding.observe(true, true, true), FeedAction::None);
            assert_eq!(e.feeding.message(), EMPTY);
            assert_eq!(e.feeding.observe(true, false, true), FeedAction::None);
            assert_eq!(e.feeding.observe(true, true, true), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, true), FeedAction::None);
            e.interrupt();
            assert_eq!(e.feeding.observe(true, false, true), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, false), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, true), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, true), FeedAction::Press);
            e.feeding.finish(result);
            let expected = if result == input::FeedResult::Handled {
                FeedAction::Notify
            } else {
                FeedAction::None
            };
            assert_eq!(e.feeding.observe(true, true, true), expected);
        }
    }
    #[test]
    fn conflict_and_deferred_input_never_queue_a_press() {
        let mut f = Feeding::default();
        assert_eq!(f.observe(true, false, false), FeedAction::None);
        f.finish(input::FeedResult::Deferred);
        assert_eq!(f.observe(false, false, true), FeedAction::None);
        assert_eq!(f.observe(true, false, true), FeedAction::Press);
        f.finish(input::FeedResult::Failed);
        assert_eq!(f.observe(true, false, true), FeedAction::None);
        assert!(!f.message().is_empty());
        assert_eq!(f.observe(false, false, true), FeedAction::None);
        assert_eq!(f.message(), "");
    }
    #[test]
    fn only_feeding_and_stale_cooking_or_disabled_generations() {
        let state = Control::default();
        state.update(|_| FEEDING);
        let token = state.gate.load(SeqCst);
        assert!(state.status().feeding && !state.status().dialogue);
        assert!(can_feed(token, [false; 4]));
        let request = state.reserve_action(token, false).unwrap();
        assert!(request.valid());
        assert!(!state.pause());
        assert!(!request.valid());
        drop(request);
        assert!(state.pause());
        assert!(state.reserve_action(token, false).is_none());
        state.update(|v| v & !COOKING);
        let token = state.gate.load(SeqCst);
        state.update(|v| v & !FEEDING);
        state.update(|v| v | FEEDING);
        assert!(state.reserve_action(token, false).is_none());
    }
    #[test]
    fn dialogue_repeats_on_new_stable_centres_until_disappearance() {
        let state = Control::default();
        state.update(|_| DIALOGUE);
        let status = state.status();
        assert!(status.dialogue && !status.feeding && !status.unlock);
        let mut a = Arrow::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let arrow = Some((640, 702));
        assert_eq!(a.observe(arrow, now), None);
        assert_eq!(a.observe(Some((650, 702)), at(32)), None);
        assert_eq!(a.observe(arrow, at(64)), None);
        assert_eq!(a.observe(arrow, at(96)), arrow);
        a.finish(Ok(()), at(100));
        assert_eq!(a.observe(arrow, at(149)), None);
        let moved = Some((641, 699));
        assert_eq!(a.observe(moved, at(150)), moved);
        a.finish(Ok(()), at(150));
        assert_eq!(a.observe(None, at(155)), None);
        assert_eq!(a.observe(arrow, at(160)), None);
        assert_eq!(a.observe(arrow, at(199)), None);
        assert_eq!(a.observe(arrow, at(200)), arrow);
        a.finish(Ok(()), at(200));
        assert_eq!(a.observe(None, at(250)), None);
        assert_eq!(a.observe(arrow, at(300)), None);
        assert_eq!(a.observe(moved, at(332)), moved);
    }
    #[test]
    fn dialogue_cancel_requires_new_evidence_and_does_not_block_unlock() {
        let mut edges = Edges::default();
        let token = DIALOGUE | UNLOCK;
        let state = Control::default();
        state.gate.store(token, SeqCst);
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let point = Some((640, 702));
        assert_eq!(edges.arrow.observe(point, now), None);
        assert_eq!(edges.arrow.observe(point, at(20)), point);
        let lease = state.reserve_action(token, false).unwrap();
        assert!(lease.valid());
        assert_eq!(state.gate.load(SeqCst), token);
        drop(lease);
        edges.arrow.finish(Err(""), at(21));
        assert_eq!(edges.arrow.observe(point, at(40)), None);
        assert!(!edges.usable(&[0; 4], Duration::from_millis(5)));
        assert_eq!(edges.arrow.observe(point, at(60)), None);
        assert_eq!(edges.arrow.observe(point, at(80)), point);
        edges.arrow.finish(Err(input::FAILED), at(81));
        assert_eq!(edges.arrow.observe(point, at(120)), None);
        assert_eq!(edges.arrow.observe(point, at(250)), None);
        assert_eq!(edges.arrow.observe(None, at(260)), None);
        assert_eq!(edges.arrow.observe(point, at(300)), None);
        assert_eq!(edges.arrow.observe(point, at(320)), point);
    }
    #[test]
    fn feeding_is_independent_of_disabled_mouse_actions_but_never_acts_on_conflict() {
        for mask in 0..16u64 {
            let icons = [mask & 1 != 0, mask & 2 != 0, mask & 4 != 0, mask & 8 != 0];
            assert!(!can_feed(ICONS, icons));
            assert_eq!(can_feed(FEEDING, icons), mask.count_ones() <= 1);
            assert_eq!(can_feed(ENABLED, icons), mask == 0);
            assert_eq!(can_feed(FEEDING | 1, icons), matches!(mask, 0 | 2 | 4 | 8));
        }
    }
}
