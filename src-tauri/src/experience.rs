//! Foreground-only game assists. The read-only unlock worker is independent of input. A hold never
//! waits for another frame, and only its owner can release the button.
mod dialog_click;
mod dialogue;
mod feed;
mod input;
mod reel;
mod skip;
mod tree;
pub(crate) use tree::{start_tree, stop_tree};
pub(crate) mod unlock;
mod vision;

use crate::{
    codex::win::{self, island::Assist},
    diagnostics::{self as diag, Feature, Reason},
    realtime::Source,
    repeat::Repeat,
    tool_settings::{self, Experience},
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
const ACTIONS: u64 = ICONS | FEEDING | DIALOGUE | SKIP;
const UNLOCK: u64 = 512;
const ENABLED: u64 = ACTIONS | UNLOCK;
const COOKING: u64 = 16;
const CLOSED: u64 = 32;
const BUSY: u64 = 64;
const FAULT: u64 = 128;
const UNAVAILABLE: u64 = 256;
const TREE: u64 = SKIP << 1;
const EPOCH: u64 = TREE << 1;
use crate::timing::assist::{
    ABSENCE, CONFIRM_WAIT, FEED_HOLD_MS, FEED_INTERVAL_MS, IDLE_INTERVAL, MAX_AGE,
};
const _: () =
    assert!((ENABLED | COOKING | CLOSED | BUSY | FAULT | UNAVAILABLE | TREE) == EPOCH - 1);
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
    #[serde(rename = "feedIntervalMs")]
    feed_interval_ms: u64,
    feeding: bool,
    unlock: bool,
    dialogue: bool,
    skip: bool,
    #[serde(rename = "skipError")]
    skip_error: Option<&'static str>,
    message: String,
}

// No UI lock across SendInput. Both a configuration change and a cooking
// transition invalidate all previously captured frames, even after a quick resume.
#[derive(Default)]
pub struct Control {
    persistence: Mutex<Persistence>,
    feed_interval_ms: AtomicU64,
    gate: AtomicU64,
    tree_target: Mutex<Option<(usize, u32)>>,
    tree_key: AtomicU64,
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
    fn feed_interval(&self) -> u64 {
        let ms = self.feed_interval_ms.load(SeqCst);
        if crate::timing::assist::FEED_RANGE_MS.contains(&ms) {
            ms
        } else {
            FEED_INTERVAL_MS
        }
    }
    fn wake(&self) {
        if let Some(worker) = self.worker.get() {
            worker.unpark()
        }
    }
    fn update(&self, change: impl Fn(u64) -> u64) -> u64 {
        let mut skip_error = self.skip_error.lock().unwrap();
        let old = self
            .gate
            .try_update(SeqCst, SeqCst, |v| Some(change(v).wrapping_add(EPOCH)))
            .unwrap();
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
    fn pause(&self) -> bool {
        if self.gate.load(SeqCst) & TREE != 0 {
            return false;
        }
        // Invalidate an outstanding lease without ever arming cooking over it.
        if self.reserved.swap(true, SeqCst) {
            self.update(|v| v);
            return false;
        }
        let blocked = BUSY | CLOSED | COOKING | TREE;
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
        if self.tree_key.load(SeqCst) != 0 {
            "砍树按键释放失败，请手动按下并松开 W、F、D"
        } else if self.space_down.load(SeqCst) {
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
        let token = self.gate.load(SeqCst) & !BUSY;
        let (epoch, text) = self.message.lock().unwrap().clone();
        let message = if token & FAULT != 0 {
            self.release_error()
        } else if token & (CLOSED | UNAVAILABLE) != 0 {
            "体验优化不可用"
        } else if token & ENABLED == 0 {
            ""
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
            feed_interval_ms: self.feed_interval(),
            feeding: token & FEEDING != 0,
            unlock: token & UNLOCK != 0,
            dialogue: token & DIALOGUE != 0,
            skip: token & SKIP != 0,
            skip_error: *self.skip_error.lock().unwrap(),
            message: message.into(),
        }
    }
    fn reserve(&self, token: u64) -> Option<Reservation<'_>> {
        self.reserve_action(token, true)
    }
    fn reserve_action(&self, token: u64, interrupt_scan: bool) -> Option<Reservation<'_>> {
        if token & (CLOSED | COOKING | BUSY) != 0
            || token & (ACTIONS | TREE) == 0
            || self.reserved.swap(true, SeqCst)
        {
            return None;
        }
        let expected = if interrupt_scan { token | BUSY } else { token };
        if self
            .gate
            .compare_exchange(token, expected, SeqCst, SeqCst)
            .is_err()
        {
            self.reserved.store(false, SeqCst);
            return None;
        }
        if interrupt_scan && token & UNLOCK != 0 {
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
            self.0.gate.fetch_and(!BUSY, SeqCst);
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
    feed_interval_ms: Option<u64>,
) -> Result<Status, &'static str> {
    if feed_interval_ms.is_some_and(|ms| !crate::timing::assist::FEED_RANGE_MS.contains(&ms)) {
        return Err("喂食间隔须为 0.3 至 60 秒");
    }
    let requested = Experience {
        feed_interval_ms: Some(feed_interval_ms.unwrap_or_else(|| state.feed_interval())),
        reel,
        catching,
        shell: shell.unwrap_or(false),
        vault,
        feeding,
        unlock,
        dialogue,
        skip: skip.unwrap_or(false),
    };
    state.configure(requested, |value| {
        tool_settings::save_experience(&app, value)
    })
}
impl Control {
    pub(crate) fn restore(&self, persistence: Persistence, settings: Option<Experience>) {
        let mut current = self.persistence.lock().unwrap();
        if let Some(value) = settings {
            self.apply(value);
        }
        *current = persistence;
    }
    fn apply(&self, value: Experience) {
        self.feed_interval_ms
            .store(value.feed_interval_ms.unwrap_or(FEED_INTERVAL_MS), SeqCst);
        let selected = [
            (value.reel, REEL),
            (value.catching, CATCHING),
            (value.vault, VAULT),
            (value.feeding, FEEDING),
            (value.dialogue, DIALOGUE),
            (value.shell, SHELL),
            (value.skip, SKIP),
            (value.unlock && self.scanner.available(), UNLOCK),
        ]
        .into_iter()
        .fold(0, |mask, (on, bit)| if on { mask | bit } else { mask });
        self.update(|v| {
            if v & (CLOSED | UNAVAILABLE | FAULT) == 0 {
                (v & !(ENABLED | TREE)) | selected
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
        // its button; its hooks run on the worker, independent of the UI loop.
        let deadline = Instant::now() + Duration::from_millis(450);
        while state.reserved.load(SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1))
        }
        tree::emergency_up(&state);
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
        if diag::is_enabled()
            && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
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
struct Feeding {
    repeat: InputRepeat,
    empty: bool,
    // The alert latch survives monitor restarts and configuration changes. Only
    // a successfully injected feeding press can start a new shortage cycle.
    notified: bool,
    restock_seen: bool,
}
#[derive(Debug, PartialEq, Eq)]
enum FeedAction {
    None,
    Notify,
    Press,
}
impl Default for Feeding {
    fn default() -> Self {
        let mut repeat = InputRepeat::default();
        repeat
            .clock
            .set_interval(Duration::from_millis(FEED_INTERVAL_MS));
        Self {
            repeat,
            empty: false,
            notified: false,
            restock_seen: false,
        }
    }
}
impl Feeding {
    fn observe(&mut self, hungry: bool, empty: bool, allowed: bool, now: Instant) -> FeedAction {
        self.empty = hungry && empty;
        let previous_restock =
            std::mem::replace(&mut self.restock_seen, hungry && !empty && allowed);
        if self.empty {
            self.repeat.failed = false;
            return if std::mem::replace(&mut self.notified, true) {
                FeedAction::None
            } else {
                FeedAction::Notify
            };
        }
        if !hungry || !allowed {
            if !hungry {
                self.repeat.failed = false;
            }
            return FeedAction::None;
        }
        // A single missed cutlery glyph must not turn into a spurious Z and
        // rearm the notification. Normal feeding still starts on its first frame.
        if self.repeat.ready(now) && (!self.notified || previous_restock) {
            FeedAction::Press
        } else {
            FeedAction::None
        }
    }
    fn finish(&mut self, result: input::FeedResult, sent: Instant) {
        self.repeat.finish(result, sent);
        if result == input::FeedResult::Handled {
            self.notified = false;
        }
    }
    fn message(&self) -> &'static str {
        if self.repeat.failed {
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
        self.feeding.restock_seen = false;
        self.interrupt_prompts();
    }
    fn interrupt_prompts(&mut self) {
        self.arrow.interrupt();
        self.skip.interrupt();
        self.reel_previous = false;
        self.reel_absent = None;
    }
    fn usable(&mut self, bgra: &[u8], gap: Duration) -> bool {
        let black = black_frame(bgra);
        if black || gap > MAX_AGE {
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
const ASSISTS: [(u64, Feature); 7] = [
    (REEL, Feature::Reel),
    Pulse::Catch.action(),
    Pulse::Shell.action(),
    (VAULT, Feature::Vault),
    (FEEDING, Feature::Feed),
    (DIALOGUE, Feature::Dialogue),
    (SKIP, Feature::Skip),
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
    )?;
    let mut seq = 0;
    let mut after = Instant::now();
    state.report(token, "");
    while state.gate.load(SeqCst) == token {
        let round = Instant::now();
        // Source validates foreground, PID, geometry and occlusion both sides
        // of capture. Check the bound DPI here and revalidate after detection.
        if unsafe { GetDpiForWindow(game.hwnd) } != game.dpi {
            return Err(win::MOVED);
        }
        let full_before = region.is_none() || game.valid();
        let before = if token & (REEL | DIALOGUE | SKIP) != 0 {
            input::last_input()
        } else {
            None
        };
        let request = state.scanner.request(token, &game);
        let Some(frame) = source.next_with_raw(request.as_ref().map(|r| r.rect()))? else {
            diag::blocked(Feature::Experience, Reason::Empty);
            edges.interrupt();
            thread::park_timeout(idle_wait(round.elapsed()));
            continue;
        };
        if !fresh_frame(seq, after, &frame, Instant::now()) {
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
        // A Z hint alone is part of the normal HUD. It must never participate in
        // mouse conflict detection or suppress another action.
        let arrow = if !feed_only && token & (DIALOGUE | SKIP) != 0 {
            dialogue::detect(frame.bgra)
        } else {
            None
        };
        let target = arrow.filter(|_| token & DIALOGUE != 0);
        let detected = token & FEEDING != 0 && feed::detect(frame.bgra);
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
        let now = Instant::now();
        let cost = now.duration_since(round);
        let action = edges.feeding.observe(detected, empty, check_feed, now);
        if hits & FEEDING != 0 && action != FeedAction::Press {
            let reason = if empty {
                Reason::NoFood
            } else if !check_feed {
                Reason::Conflict
            } else {
                wait_reason(&edges.feeding.repeat, now)
            };
            diag::blocked(Feature::Feed, reason);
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
                let Some(lease) = state.reserve(token) else {
                    diag::blocked(Feature::Reel, Reason::Busy);
                    break;
                };
                let result = input::reel(&lease, &game, frame.captured, before);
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
        } else if action == FeedAction::Press {
            let Some(lease) = state.reserve_action(token, false) else {
                diag::blocked(Feature::Feed, Reason::Busy);
                break;
            };
            let result = input::perform_feed(&lease, &game, frame.captured);
            drop(lease);
            edges.interrupt();
            after = Instant::now();
            edges.feeding.finish(result, after);
            if result == input::FeedResult::Handled {
                wait = Some(edges.feeding.repeat.wait(after, cost).min(IDLE_INTERVAL));
                Assist::Feed.report("补充体力");
            }
            state.report(token, edges.feeding.message());
        } else if check_feed || !icons.iter().any(|&v| v) {
            if detected && !empty && !edges.feeding.repeat.failed {
                wait = Some(
                    edges
                        .feeding
                        .repeat
                        .wait(Instant::now(), cost)
                        .min(IDLE_INTERVAL),
                );
            }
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
fn run(state: &Control, app: &AppHandle) {
    let mut edges = Edges::default();
    loop {
        let token = state.gate.load(SeqCst);
        if token & CLOSED != 0 {
            return;
        }
        edges
            .feeding
            .repeat
            .clock
            .set_interval(Duration::from_millis(state.feed_interval()));
        if token & TREE != 0 {
            edges.interrupt();
            tree::run(state, token, &mut edges.feeding, app);
            continue;
        }
        if token & FEEDING == 0 {
            edges.feeding.empty = false;
            edges.feeding.repeat.failed = false;
        }
        if token & ACTIONS == 0 || token & COOKING != 0 {
            thread::park();
            continue;
        }
        edges.interrupt();
        if let Err(reason) = monitor(state, token, &mut edges, app) {
            if matches!(
                reason,
                WAIT | BLOCKED | win::OBSCURED | win::OFFSCREEN | win::FOREGROUND | win::MOVED
            ) {
                diag::blocked(
                    Feature::Experience,
                    if matches!(reason, WAIT | win::FOREGROUND) {
                        Reason::Focus
                    } else {
                        Reason::Blocked
                    },
                );
            }
            state.report(token, reason);
            thread::park_timeout(Duration::from_millis(250))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feed_interval_does_not_change_other_actions() {
        let start = Instant::now();
        let mut f = Feeding::default();
        f.finish(input::FeedResult::Handled, start);
        let mut other = Repeat::default();
        other.sent(start);
        assert!(other.ready(start + Duration::from_millis(50)));
        assert_eq!(
            f.observe(true, false, true, start + Duration::from_millis(999)),
            FeedAction::None
        );
        assert_eq!(
            f.observe(true, false, true, start + Duration::from_millis(1000)),
            FeedAction::Press
        );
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
            unlock: true,
        };
        assert!(state.configure(all, |_| panic!("not ready")).is_err());
        assert_eq!(state.gate.load(SeqCst) & ENABLED, 0);
        let mut ready = Persistence::default();
        ready.settings_ready = true;
        state.restore(ready, Some(all));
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
    fn only_fresh_complete_frames_and_visible_pixels_can_confirm_a_prompt() {
        let start = Instant::now();
        let captured = start + Duration::from_millis(10);
        let mut pixels = vec![0; 1280 * 720 * 4];
        let mut frame = crate::realtime::Capture {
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
        assert_eq!(hit_mask(ENABLED, all, true, true), ACTIONS & !SKIP);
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
    fn feeding_repeats_while_low_and_stops_on_first_clear_frame() {
        let state = Control::default();
        assert_eq!(state.feed_interval(), 1000);
        state.apply(Experience {
            feed_interval_ms: Some(1250),
            ..Experience::default()
        });
        assert_eq!(state.feed_interval(), 1250);
        let mut f = Feeding::default();
        f.repeat
            .clock
            .set_interval(Duration::from_millis(state.feed_interval()));
        let start = Instant::now();
        for i in 0..5 {
            let at = start + Duration::from_millis(i * 1250);
            assert_eq!(f.observe(true, false, true, at), FeedAction::Press);
            f.finish(input::FeedResult::Handled, at);
            assert_eq!(
                f.observe(true, false, true, at + Duration::from_millis(1249)),
                FeedAction::None
            );
        }
        assert_eq!(
            f.observe(false, false, true, start + Duration::from_secs(10)),
            FeedAction::None
        );
    }
    #[test]
    fn feeding_schedules_from_send_completion_not_previous_deadline() {
        let mut f = Feeding::default();
        f.repeat.clock.set_interval(Duration::from_millis(300));
        let origin = Instant::now();
        let at = |ms| origin + Duration::from_millis(ms);
        let mut pressed = Vec::new();
        for ms in [0, 1, 50, 300, 301, 302, 603, 604, 2025, 2026, 2326, 2327] {
            if f.observe(true, false, true, at(ms)) == FeedAction::Press {
                pressed.push(ms);
                f.repeat.finish(input::FeedResult::Handled, at(ms + 2));
            }
        }
        assert_eq!(pressed, [0, 302, 604, 2025, 2327]);
        assert_eq!(
            f.repeat.wait(at(2329), Duration::from_millis(9)),
            Duration::from_millis(291)
        );
        assert_eq!(f.observe(false, false, true, at(3028)), FeedAction::None);
        assert_eq!(f.observe(true, false, true, at(3029)), FeedAction::Press);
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
        assert_eq!(e.feeding.observe(true, true, true, now), FeedAction::Notify);
        assert_eq!(e.feeding.observe(true, false, true, now), FeedAction::None);
        e.arrow.previous = Some((640, 702));
        e.reel_previous = true;
        e.interrupt_prompts();
        assert_eq!(e.arrow.observe(Some((640, 702)), now), None);
        assert_eq!(e.observe([true, false, false, false], ENABLED, now), None);
        assert_eq!(e.feeding.observe(true, false, true, now), FeedAction::Press);
    }
    #[test]
    fn food_restock_resumes_without_disabling_or_repeating_the_notice() {
        let mut edges = Edges::default();
        let now = Instant::now();
        let state = Control::default();
        state.update(|_| ENABLED);
        assert_eq!(
            edges.feeding.observe(false, true, true, now),
            FeedAction::None
        );
        assert_eq!(
            edges.feeding.observe(true, true, true, now),
            FeedAction::Notify
        );
        for ms in [1, 50, 500, 3000] {
            assert!(!edges.usable(&[0, 0, 0, 255], Duration::from_millis(ms)));
            edges.interrupt();
            assert_eq!(
                edges
                    .feeding
                    .observe(true, true, true, now + Duration::from_millis(ms)),
                FeedAction::None
            );
            assert_eq!(edges.feeding.message(), EMPTY);
        }
        assert_eq!(state.gate.load(SeqCst) & ENABLED, ENABLED);
        let then = now + Duration::from_secs(4);
        assert_eq!(
            edges.feeding.observe(true, false, true, then),
            FeedAction::None
        );
        assert_eq!(edges.feeding.message(), "");
        let then = then + Duration::from_millis(32);
        assert_eq!(
            edges.feeding.observe(true, false, true, then),
            FeedAction::Press
        );
        edges.feeding.finish(input::FeedResult::Handled, then);
        assert_eq!(
            edges.feeding.observe(true, true, true, then),
            FeedAction::Notify
        );
        assert_eq!(
            edges.feeding.observe(false, false, true, then),
            FeedAction::None
        );
    }
    #[test]
    fn only_an_accepted_feed_rearms_shortage_even_across_restarts() {
        let mut e = Edges::default();
        let origin = Instant::now();
        let at = |ms| origin + Duration::from_millis(ms);
        assert_eq!(
            e.feeding.observe(true, true, true, origin),
            FeedAction::Notify
        );
        e.feeding.observe(false, false, true, at(40));
        assert!(!e.usable(&[0, 0, 0, 255], Duration::from_millis(200)));
        e.feeding.observe(false, false, true, at(280));
        assert_eq!(
            e.feeding.observe(true, true, true, at(320)),
            FeedAction::None
        );
        e.feeding.observe(false, false, true, at(400));
        e.feeding.observe(false, false, true, at(520));
        assert_eq!(e.feeding.message(), "");
        assert_eq!(
            e.feeding.observe(true, true, true, at(560)),
            FeedAction::None
        );
        for result in [
            input::FeedResult::Deferred,
            input::FeedResult::Failed,
            input::FeedResult::Handled,
        ] {
            e.interrupt();
            e.feeding.empty = false; // switch off and back on
            let now = Instant::now() + Duration::from_secs(2);
            assert_eq!(e.feeding.observe(true, true, true, now), FeedAction::None);
            assert_eq!(e.feeding.message(), EMPTY);
            assert_eq!(e.feeding.observe(true, false, true, now), FeedAction::None);
            assert_eq!(e.feeding.observe(true, true, true, now), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, true, now), FeedAction::None);
            e.interrupt();
            assert_eq!(e.feeding.observe(true, false, true, now), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, false, now), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, true, now), FeedAction::None);
            assert_eq!(e.feeding.observe(true, false, true, now), FeedAction::Press);
            e.feeding.finish(result, now);
            let expected = if result == input::FeedResult::Handled {
                FeedAction::Notify
            } else {
                FeedAction::None
            };
            assert_eq!(e.feeding.observe(true, true, true, now), expected);
        }
    }
    #[test]
    fn conflict_and_deferred_input_never_queue_a_press() {
        let mut f = Feeding::default();
        let now = Instant::now();
        assert_eq!(f.observe(true, false, false, now), FeedAction::None);
        f.repeat.finish(input::FeedResult::Deferred, now);
        assert_eq!(f.observe(false, false, true, now), FeedAction::None);
        assert_eq!(f.observe(true, false, true, now), FeedAction::Press);
        f.repeat.finish(input::FeedResult::Failed, now);
        assert_eq!(f.observe(true, false, true, now), FeedAction::None);
        assert!(!f.message().is_empty());
        assert_eq!(f.observe(false, false, true, now), FeedAction::None);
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
