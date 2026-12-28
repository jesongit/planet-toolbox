//! Only the capture worker sends input. A mouse-only listener catches short
//! left clicks even during capture and the reel's brief release intervals.
#[cfg(test)]
use super::reel::Frame;
use super::reel::{Action, Camera, Reel, Sample};
use super::{
    Control, Game, Pulse, Reservation, SeqCst, CLOSED, ENABLED, FAULT, FEED_HOLD_MS, FEED_INTERVAL,
    MAX_AGE,
};
use crate::diagnostics::{self as diag, Feature, Reason};
use std::{
    mem::size_of,
    ptr::null_mut,
    sync::{atomic::AtomicU32, Arc},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::PtInRect,
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateEventW, SetEvent},
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const TAG: usize = 0x584A455850;
// Keep the mouse marker intact even if a hook forwards only the low DWORD.
// Use a positive 32-bit value so sign extension cannot change the comparison.
pub(super) const MOUSE_TAG: usize = 0x4A455850;
const CANCEL: &str = "";
pub(super) const OUTSIDE: &str = "请将鼠标移到游戏窗口内";
pub(super) const OCCUPIED: &str = "请松开鼠标或组合键";
const UP_ATTEMPTS: usize = 12;
pub(super) fn emergency_up() {
    let _ = send(&[MOUSEEVENTF_LEFTUP]);
}
pub(super) const FAILED: &str = "系统未接受鼠标输入";
#[cfg(test)]
use std::cell::Cell;

pub(super) fn last_input() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    (unsafe { GetLastInputInfo(&mut info) } != 0).then_some(info.dwTime)
}
fn mouse_stop(msg: u32, flags: u32, tag: usize) -> Option<&'static str> {
    // Pointer bounds are checked independently. Only our own injected left
    // transitions are exempt, even during the very first SendInput call.
    let injected = flags & LLMHF_INJECTED != 0;
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONUP if injected && tag == MOUSE_TAG => None,
        WM_LBUTTONDOWN if injected => Some("foreign_left_down"),
        WM_LBUTTONUP if injected => Some("foreign_left_up"),
        WM_LBUTTONDOWN => Some("left_down"),
        WM_LBUTTONUP => Some("left_up"),
        _ => None,
    }
}
#[derive(Default)]
struct ReelInput(AtomicU32);
impl ReelInput {
    fn observe_prompt(&self, visible: bool) {
        if !visible && self.0.load(SeqCst) != 0 {
            self.0.store(0, SeqCst);
        }
    }
    fn record(&self, msg: u32, flags: u32, tag: usize) {
        if mouse_stop(msg, flags, tag).is_some() {
            // Preserve the first cause, including DOWN+UP between two polls.
            let event = msg | ((flags & LLMHF_INJECTED) << 16);
            let _ = self.0.compare_exchange(0, event, SeqCst, SeqCst);
        }
    }
    fn interruption(&self, down: bool, mut held: impl FnMut(u16) -> bool) -> Option<&'static str> {
        let event = self.0.load(SeqCst);
        mouse_stop(event & 0xffff, event >> 16, 0)
            .or_else(|| (!down && held(VK_LBUTTON)).then_some("left_held"))
    }
}

thread_local! {static REEL_INPUT: std::cell::OnceCell<Arc<ReelInput>> = const { std::cell::OnceCell::new() };}
unsafe extern "system" fn mouse(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(msg as u32, WM_LBUTTONDOWN | WM_LBUTTONUP) {
        let e = &*(data as *const MSLLHOOKSTRUCT);
        REEL_INPUT.with(|slot| {
            if let Some(input) = slot.get() {
                input.record(msg as u32, e.flags, e.dwExtraInfo);
            }
        });
    }
    CallNextHookEx(null_mut(), code, msg, data)
}

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
pub(super) const NO_LISTENER: &str = "无法监听左键，未按住鼠标";

// One message pump per bound, foreground monitoring session. Keeping the hook
// off the capture thread prevents a slow readback from blocking system input.
pub(super) struct ReelListener {
    input: Arc<ReelInput>,
    stop: Arc<OwnedHandle>,
    worker: thread::JoinHandle<()>,
}
impl ReelListener {
    pub(super) fn new() -> Result<Self, &'static str> {
        let event = unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) };
        if event.is_null() {
            return Err(NO_LISTENER);
        }
        let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(event) });
        let input = Arc::new(ReelInput::default());
        let (exit, shared) = (stop.clone(), input.clone());
        let (ready, recv) = std::sync::mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("reel-mouse".into())
            .spawn(move || unsafe {
                REEL_INPUT.with(|slot| {
                    let _ = slot.set(shared);
                });
                let hook =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), GetModuleHandleW(null_mut()), 0);
                if hook.is_null() {
                    return;
                }
                if ready.send(()).is_ok() {
                    let handle = exit.as_raw_handle();
                    let mut msg = MSG::default();
                    while MsgWaitForMultipleObjectsEx(
                        1,
                        &handle,
                        u32::MAX,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    ) == 1
                    {
                        if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0
                            && msg.message == WM_QUIT
                        {
                            break;
                        }
                    }
                }
                UnhookWindowsHookEx(hook);
            })
            .map_err(|_| NO_LISTENER)?;
        let listener = Self {
            input,
            stop,
            worker,
        };
        recv.recv_timeout(MAX_AGE).map_err(|_| NO_LISTENER)?;
        Ok(listener)
    }
    pub(super) fn observe_prompt(&self, visible: bool) {
        self.input.observe_prompt(visible);
    }
    fn interruption(&self, down: bool) -> Option<&'static str> {
        if self.worker.is_finished() {
            return Some("quit");
        }
        self.input.interruption(down, pressed)
    }
}
impl Drop for ReelListener {
    fn drop(&mut self) {
        // The listener owns its copy of the event and the hook until it exits.
        // Never join a system callback while returning a reservation.
        unsafe {
            SetEvent(self.stop.as_raw_handle());
        }
    }
}

fn mouse_input(flag: u32) -> INPUT {
    let mut event = INPUT::default();
    event.r#type = INPUT_MOUSE;
    event.Anonymous.mi = MOUSEINPUT {
        dwFlags: flag,
        dwExtraInfo: MOUSE_TAG,
        ..Default::default()
    };
    event
}

pub(super) fn send(flags: &[u32]) -> u32 {
    let mut batch = [INPUT::default(); 2];
    if flags.len() > batch.len() {
        return 0;
    }
    for (event, &flag) in batch.iter_mut().zip(flags) {
        *event = mouse_input(flag);
    }
    unsafe {
        SendInput(
            flags.len() as u32,
            batch.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    }
}
// SendInput can accept only the first event of a click. Preserve ownership
// through retries, even when the window went away or the reservation expired.
pub(super) struct Button<'a, F: FnMut(&[u32]) -> u32> {
    pub(super) state: &'a Control,
    pub(super) send: F,
    pub(super) down: bool,
}
impl<F: FnMut(&[u32]) -> u32> Button<'_, F> {
    fn release(&mut self) -> Result<(), &'static str> {
        if self.down {
            if (self.send)(&[MOUSEEVENTF_LEFTUP]) != 1 {
                return Err(FAILED);
            }
            self.down = false;
            self.state.down.store(false, SeqCst);
        }
        Ok(())
    }
    pub(super) fn press(&mut self, hold: bool) -> Result<(), &'static str> {
        let pair = [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP];
        let count = if hold { 1 } else { 2 };
        let sent = (self.send)(&pair[..count]);
        self.down = sent == 1;
        self.state.down.store(self.down, SeqCst);
        if sent == count as u32 {
            Ok(())
        } else {
            Err(FAILED)
        }
    }
}
impl<F: FnMut(&[u32]) -> u32> Drop for Button<'_, F> {
    fn drop(&mut self) {
        if !self.down {
            return;
        }
        for _ in 0..UP_ATTEMPTS {
            if self.release().is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(8));
        }
        // Keep both automation paths locked out if Windows rejected every UP.
        self.state.update(|v| (v & !ENABLED) | FAULT | CLOSED);
        diag::blocked(Feature::Experience, Reason::Partial);
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum KeyState {
    Free,
    Manual,
    Modified,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionKey {
    Feed,
    Vault,
}
impl ActionKey {
    fn feature(self) -> Feature {
        match self {
            Self::Feed => Feature::Feed,
            Self::Vault => Feature::Vault,
        }
    }
    fn vk(self) -> u16 {
        match self {
            Self::Feed => VK_Z,
            Self::Vault => VK_SPACE,
        }
    }
    fn enabled(self) -> u64 {
        match self {
            Self::Feed => super::FEEDING,
            Self::Vault => super::VAULT,
        }
    }
    fn down(self, state: &Control) -> &std::sync::atomic::AtomicBool {
        match self {
            Self::Feed => &state.z_down,
            Self::Vault => &state.space_down,
        }
    }
}
fn key_state(key: ActionKey, mut pressed: impl FnMut(u16) -> bool) -> KeyState {
    if pressed(key.vk()) {
        KeyState::Manual
    } else if key == ActionKey::Vault
        && [VK_MENU, VK_SHIFT, VK_CONTROL, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(pressed)
    {
        KeyState::Modified
    } else {
        KeyState::Free
    }
}
fn key_pressed(state: i16) -> bool {
    // Injected Z and Space also set the low bit. Only the high bit means held.
    state < 0
}
pub(super) fn pressed(vk: u16) -> bool {
    key_pressed(unsafe { GetAsyncKeyState(vk as i32) })
}
pub(super) fn send_key(vk: u16, flags: &[u32]) -> u32 {
    let mut batch = [INPUT::default(); 2];
    if flags.len() > batch.len() {
        return 0;
    }
    let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) } as u16;
    for (event, &flag) in batch.iter_mut().zip(flags) {
        event.r#type = INPUT_KEYBOARD;
        event.Anonymous.ki = KEYBDINPUT {
            wVk: vk,
            wScan: scan,
            dwFlags: flag,
            dwExtraInfo: TAG,
            ..Default::default()
        };
    }
    unsafe {
        SendInput(
            flags.len() as u32,
            batch.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    }
}
pub(super) fn emergency_z_up() {
    let _ = send_key(VK_Z, &[KEYEVENTF_KEYUP]);
}
pub(super) fn emergency_space_up() {
    let _ = send_key(VK_SPACE, &[KEYEVENTF_KEYUP]);
}

// A request can expire between detection and final validation. Distinguish a
// skipped attempt from an accepted press or an unrecoverable failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FeedResult {
    Deferred,
    Handled,
    Failed,
}
fn can_press(lease: &Reservation<'_>, key: ActionKey, keys: KeyState) -> bool {
    if !lease.valid() || lease.1 & key.enabled() == 0 || keys != KeyState::Free {
        diag::blocked(
            key.feature(),
            match (key, keys) {
                (_, KeyState::Free) => Reason::Cancelled,
                (ActionKey::Feed, KeyState::Manual) => Reason::ZHeld,
                _ => Reason::Input,
            },
        );
        return false;
    }
    true
}

// Own exactly one accepted DOWN. Even cancellation must return the same key.
struct HeldKey<'a, F: FnMut(u16, &[u32]) -> u32> {
    state: &'a Control,
    key: ActionKey,
    send: F,
    attempts: usize,
}
impl<'a, F: FnMut(u16, &[u32]) -> u32> HeldKey<'a, F> {
    fn new(state: &'a Control, key: ActionKey, send: F) -> Self {
        key.down(state).store(true, SeqCst);
        Self {
            state,
            key,
            send,
            attempts: 0,
        }
    }
    fn release(&mut self) -> FeedResult {
        while self.attempts < UP_ATTEMPTS {
            self.attempts += 1;
            if (self.send)(self.key.vk(), &[KEYEVENTF_KEYUP]) == 1 {
                self.key.down(self.state).store(false, SeqCst);
                if self.attempts > 1 || self.key == ActionKey::Vault {
                    diag::blocked(self.key.feature(), Reason::Partial);
                }
                diag::sent(self.key.feature());
                return FeedResult::Handled;
            }
            thread::sleep(Duration::from_millis(8));
        }
        self.state.update(|v| (v & !ENABLED) | FAULT | CLOSED);
        diag::blocked(self.key.feature(), Reason::Partial);
        FeedResult::Failed
    }
}
impl<F: FnMut(u16, &[u32]) -> u32> Drop for HeldKey<'_, F> {
    fn drop(&mut self) {
        if self.attempts == 0 {
            self.release();
        }
    }
}

fn press_vault(
    lease: &Reservation<'_>,
    keys: KeyState,
    mut send: impl FnMut(u16, &[u32]) -> u32,
) -> FeedResult {
    if !can_press(lease, ActionKey::Vault, keys) {
        return FeedResult::Deferred;
    }
    match send(VK_SPACE, &[0, KEYEVENTF_KEYUP]) {
        2 => {
            diag::sent(Feature::Vault);
            FeedResult::Handled
        }
        1 => HeldKey::new(lease.0, ActionKey::Vault, send).release(),
        _ => {
            diag::blocked(Feature::Vault, Reason::Failed);
            FeedResult::Failed
        }
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn press_feed(
    lease: &Reservation<'_>,
    last_down: &mut Option<Instant>,
    mut send: impl FnMut(u16, &[u32]) -> u32,
    valid: impl Fn() -> bool,
    now: impl Fn() -> Instant,
    wait: impl Fn(Duration),
) -> FeedResult {
    let debug = diag::is_enabled();
    if !lease.valid() {
        return FeedResult::Deferred;
    }
    if send(VK_Z, &[0]) != 1 {
        diag::blocked(Feature::Feed, Reason::Failed);
        if debug {
            diag::feed_press(diag::FeedPress {
                down_unix_ms: None,
                up_unix_ms: None,
                hold_ms: FEED_HOLD_MS,
                interval_ms: FEED_INTERVAL.as_millis() as u64,
                actual_hold_ms: None,
                up_attempts: 0,
                interrupted: false,
            });
        }
        return FeedResult::Failed;
    }
    let mut key = HeldKey::new(lease.0, ActionKey::Feed, send);
    let start = now();
    *last_down = Some(start);
    let down_unix_ms = debug.then(unix_ms);
    let deadline = start + Duration::from_millis(FEED_HOLD_MS);
    let interrupted = loop {
        let remaining = deadline.saturating_duration_since(now());
        if remaining.is_zero() {
            break false;
        }
        if !lease.valid() || !valid() {
            break true;
        }
        wait(remaining.min(POLL));
    };
    let result = key.release();
    if debug {
        let released = result == FeedResult::Handled;
        diag::feed_press(diag::FeedPress {
            down_unix_ms,
            up_unix_ms: released.then(unix_ms),
            hold_ms: FEED_HOLD_MS,
            interval_ms: FEED_INTERVAL.as_millis() as u64,
            actual_hold_ms: released.then(|| now().duration_since(start).as_millis() as u64),
            up_attempts: key.attempts,
            interrupted,
        });
    }
    result
}

pub(super) fn perform_feed(
    lease: &Reservation<'_>,
    game: &Game,
    captured: Instant,
    last_down: &mut Option<Instant>,
) -> FeedResult {
    if !game.valid_for_feed() {
        diag::blocked(Feature::Feed, game.invalid_reason());
        return FeedResult::Deferred;
    }
    if captured.elapsed() > MAX_AGE {
        diag::blocked(Feature::Feed, Reason::Stale);
        return FeedResult::Deferred;
    }
    if unsafe { GetForegroundWindow() } != game.hwnd {
        diag::blocked(Feature::Feed, Reason::Focus);
        return FeedResult::Deferred;
    }
    if !can_press(lease, ActionKey::Feed, key_state(ActionKey::Feed, pressed)) {
        return FeedResult::Deferred;
    }
    press_feed(
        lease,
        last_down,
        send_key,
        || (unsafe { GetForegroundWindow() == game.hwnd }) && game.valid_for_feed(),
        Instant::now,
        thread::park_timeout,
    )
}
pub(super) fn vault(lease: &Reservation<'_>, game: &Game, captured: Instant) -> FeedResult {
    if !game.valid() {
        diag::blocked(Feature::Vault, game.invalid_reason());
        return FeedResult::Deferred;
    }
    if mouse_held(pressed) {
        diag::blocked(Feature::Vault, Reason::Input);
        return FeedResult::Deferred;
    }
    let keys = key_state(ActionKey::Vault, pressed);
    if Instant::now()
        .checked_duration_since(captured)
        .is_none_or(|age| age > MAX_AGE)
    {
        diag::blocked(Feature::Vault, Reason::Stale);
        return FeedResult::Deferred;
    }
    if unsafe { GetForegroundWindow() } != game.hwnd {
        diag::blocked(Feature::Vault, Reason::Focus);
        return FeedResult::Deferred;
    }
    press_vault(lease, keys, send_key)
}

pub(super) fn pointer_in_game(game: &Game) -> bool {
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p) != 0
            && PtInRect(&game.rect, p) != 0
            && WindowFromPoint(p) == game.hwnd
            && GetForegroundWindow() == game.hwnd
    }
}
fn mouse_held(pressed: impl FnMut(u16) -> bool) -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
        .into_iter()
        .any(pressed)
}
pub(super) fn occupied() -> bool {
    mouse_held(pressed)
        || [VK_MENU, VK_CONTROL, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(pressed)
}
// A DOWN and UP in one batch can both land between two game ticks. Keep
// ownership only for a short pulse and measure the repeat interval from DOWN.
use crate::timing::assist::{PULSE_DURATION, PULSE_POLL as POLL, REEL_POLL};
fn pulse_occupied(hidden: bool, down: bool, mut held: impl FnMut(u16) -> bool) -> bool {
    held(VK_LBUTTON) != down
        || (!hidden && held(VK_RBUTTON))
        || [
            VK_MBUTTON,
            VK_XBUTTON1,
            VK_XBUTTON2,
            VK_MENU,
            VK_SHIFT,
            VK_CONTROL,
            VK_LWIN,
            VK_RWIN,
        ]
        .into_iter()
        .any(held)
}
fn pulse_target(game: &Game, hit: HWND, root: HWND, pid: u32) -> bool {
    !hit.is_null() && root == game.hwnd && pid == game.pid
}
fn pulse_check(game: &Game, down: bool) -> Result<(), &'static str> {
    if !game.valid() {
        return Err(CANCEL);
    }
    unsafe {
        let mut cursor = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut cursor) == 0 || PtInRect(&game.rect, cursor.ptScreenPos) == 0 {
            return Err(OUTSIDE);
        }
        let hit = WindowFromPoint(cursor.ptScreenPos);
        let mut pid = 0;
        if hit.is_null()
            || GetWindowThreadProcessId(hit, &mut pid) == 0
            || !pulse_target(game, hit, GetAncestor(hit, GA_ROOT), pid)
            || GetForegroundWindow() != game.hwnd
        {
            return Err(OUTSIDE);
        }
        // Right-click runs in this game. Never allow an ordinary visible
        // cursor drag (or a suppressed touch cursor) to become a left click.
        if pulse_occupied(cursor.flags == 0, down, pressed) {
            return Err(OCCUPIED);
        }
    }
    Ok(())
}
fn pulse_with(
    pulse: Pulse,
    lease: &Reservation<'_>,
    captured: Instant,
    mut validate: impl FnMut(bool) -> Result<(), &'static str>,
    send: impl FnMut(&[u32]) -> u32,
    now: impl Fn() -> Instant,
    wait: impl Fn(Duration),
) -> Result<Instant, &'static str> {
    let (bit, feature) = pulse.action();
    validate(false)?;
    if lease.1 & bit == 0
        || !lease.valid()
        || now()
            .checked_duration_since(captured)
            .is_none_or(|age| age > MAX_AGE)
    {
        return Err(CANCEL);
    }
    let mut button = Button {
        state: lease.0,
        send,
        down: false,
    };
    button.press(true)?;
    let sent = now();
    diag::sent(feature);
    let deadline = sent + PULSE_DURATION;
    while lease.valid() {
        let remaining = deadline.saturating_duration_since(now());
        if remaining.is_zero() {
            break;
        }
        wait(remaining.min(POLL));
        if !lease.valid() || now() >= deadline || validate(true).is_err() {
            break;
        }
    }
    drop(button); // UP is unconditional, even if the game lost focus.
    Ok(sent)
}
pub(super) fn pulse(
    pulse: Pulse,
    lease: &Reservation<'_>,
    game: &Game,
    captured: Instant,
) -> Result<Instant, &'static str> {
    pulse_with(
        pulse,
        lease,
        captured,
        |down| pulse_check(game, down),
        send,
        Instant::now,
        thread::park_timeout,
    )
}
pub(super) fn reel(
    lease: &Reservation<'_>,
    game: &Game,
    captured: Instant,
    listener: &ReelListener,
    run: diag::ReelRun<'static>,
) -> Result<(), &'static str> {
    let mut button = Button {
        state: lease.0,
        send,
        down: false,
    };
    let reject = |reason, error| {
        run.log("rejected", reason, Duration::ZERO, captured.elapsed());
        Err(error)
    };
    let window_reason = || {
        if game.invalid_reason() == Reason::Focus {
            "focus"
        } else {
            "blocked"
        }
    };
    if !game.valid() {
        return reject(window_reason(), CANCEL);
    }
    if !lease.valid() {
        return reject("cancelled", CANCEL);
    }
    if !pointer_in_game(game) {
        return reject("pointer", OUTSIDE);
    }
    if let Some(reason) = listener.interruption(false) {
        return reject(reason, CANCEL);
    }
    if !pointer_in_game(game) {
        return reject("pointer", OUTSIDE);
    }
    if lease.1 & super::REEL_ACTIVE == 0 || !lease.valid() {
        return reject("cancelled", CANCEL);
    }
    if captured.elapsed() > MAX_AGE {
        return reject("stale_prompt", CANCEL);
    }
    if let Some(reason) = listener.interruption(false) {
        return reject(reason, CANCEL);
    }
    if let Err(error) = button.press(true) {
        return reject("press_failed", error);
    }
    let start = Instant::now();
    diag::sent(Feature::Reel);
    run.log("down", "lift", Duration::ZERO, captured.elapsed());
    let mut camera = Camera::start(game, start, run).inspect_err(|_| {
        let released = button.release().is_ok();
        run.log("end", "camera_start", start.elapsed(), start.elapsed());
        if !released {
            run.log("input_failed", "release", start.elapsed(), start.elapsed());
        }
    })?;
    use crate::codex::win::island::Task;
    let _status = Task::Reel.begin();
    Task::Reel.update("提竿控线".into(), "白黄按住 · 红线拉扯".into());
    control_reel(
        &mut button,
        start,
        run,
        |now, reel| camera.poll(now, reel),
        |down| {
            if !lease.valid() {
                Some("cancelled")
            } else if let Some(reason) = listener.interruption(down) {
                Some(reason)
            } else if !game.valid() {
                Some(window_reason())
            } else if !pointer_in_game(game) {
                Some("pointer")
            } else if !down && !lease.valid() {
                Some("cancelled")
            } else if !down {
                listener.interruption(false)
            } else {
                None
            }
        },
        Instant::now,
        thread::park_timeout,
    )
}

fn reel_stage(reel: &Reel) -> &'static str {
    use super::reel::Signal::*;
    match reel.signal {
        White => "白线 · 持续收线",
        Yellow => "黄线 · 持续收线",
        Red => "红线 · 调整拉力",
        Unknown | Winding => match reel.effective_signal() {
            White => "沿用白线 · 持续收线",
            Yellow => "沿用黄线 · 持续收线",
            Red => "沿用红线 · 调整拉力",
            _ => "等待确认线色",
        },
        Lift => "提竿控线",
        Caught | Rod | Idle => "核对收杆结果",
        Dialogue | Blocked => "画面已切换",
    }
}

fn control_reel(
    button: &mut Button<'_, impl FnMut(&[u32]) -> u32>,
    start: Instant,
    run: diag::ReelRun<'_>,
    mut poll: impl FnMut(Instant, &Reel) -> Result<Option<Sample>, &'static str>,
    mut interrupt: impl FnMut(bool) -> Option<&'static str>,
    now: impl Fn() -> Instant,
    wait: impl Fn(Duration),
) -> Result<(), &'static str> {
    let mut reel = Reel::new(start);
    let reason = loop {
        if let Some(reason) = interrupt(button.down).or_else(|| reel.expired(now())) {
            break reason;
        }
        let previous = reel.signal;
        let at = now();
        let gap = at.duration_since(reel.latest);
        // The input thread can itself wake late with a new frame already queued.
        if !reel.waiting && reel.late(at) {
            reel.waiting = true;
            run.log("wait", "frame_gap", at.duration_since(reel.changed), gap);
        }
        let was_waiting = reel.waiting;
        let sample = match poll(at, &reel) {
            Ok(sample) => sample,
            Err(reason) => break reason,
        };
        let pending = sample.is_none();
        let (action, delay) = match sample {
            Some(Sample::Frame(frame)) => (reel.observe(now(), button.down, frame), "stale_frame"),
            Some(Sample::Retry(reason)) => {
                reel.waiting = true;
                (Action::Keep, reason)
            }
            None => (Action::Keep, "frame_gap"),
        };
        if !was_waiting && reel.waiting {
            run.log("wait", delay, at.duration_since(reel.changed), gap);
        } else if was_waiting && !reel.waiting {
            run.log(
                "resume",
                "fresh_frame",
                at.duration_since(reel.changed),
                gap,
            );
        }
        let label = reel.signal.label();
        if previous != reel.signal {
            #[cfg(not(test))]
            crate::codex::win::island::Task::Reel
                .update(reel_stage(&reel).into(), "白黄按住 · 红线拉扯".into());
            run.log(
                "signal",
                label,
                now().duration_since(reel.changed),
                now().duration_since(reel.latest),
            );
        }
        // Never prolong a red hold while waiting for another frame.
        // Only a fresh observation can issue the corresponding DOWN.
        let action = if action == Action::Keep && button.down && reel.release_due(at) {
            Action::Up
        } else {
            action
        };
        let event = match action {
            Action::End(reason) => break reason,
            Action::Keep => {
                if pending {
                    wait(REEL_POLL);
                }
                continue;
            }
            Action::Up => {
                if button.release().is_err() {
                    break "release_failed";
                }
                "up"
            }
            Action::Down => {
                if let Some(reason) = interrupt(false).or_else(|| reel.expired(now())) {
                    break reason;
                }
                if reel.late(now()) {
                    reel.waiting = true;
                    run.log(
                        "wait",
                        "stale_press",
                        now().duration_since(reel.changed),
                        now().duration_since(reel.latest),
                    );
                    continue;
                }
                if button.press(true).is_err() {
                    break "press_failed";
                }
                "down"
            }
        };
        let changed = now();
        run.log(
            event,
            label,
            changed.duration_since(reel.changed),
            changed.duration_since(reel.latest),
        );
        reel.changed = changed;
    };
    let released = button.release();
    run.log(
        "end",
        reason,
        now().duration_since(reel.changed),
        now().duration_since(reel.latest),
    );
    if released.is_err() {
        run.log(
            "input_failed",
            "release",
            now().duration_since(reel.changed),
            now().duration_since(reel.latest),
        );
    }
    if matches!(reason, "press_failed" | "release_failed") {
        return Err(FAILED);
    }
    released
}

#[cfg(test)]
mod reel_tests;
#[cfg(test)]
mod tests {
    use super::super::{can_feed, dialogue, feed, vision, Edges, Prompt, CATCHING, SHELL, UNLOCK};
    use super::*;

    #[test]
    fn catch_accepts_only_game_root_and_hidden_right_button_run() {
        let game = Game {
            hwnd: 1usize as HWND,
            pid: 7,
            dpi: 96,
            rect: Default::default(),
            protected: None,
        };
        let child = 2usize as HWND;
        assert!(pulse_target(&game, game.hwnd, game.hwnd, 7));
        assert!(pulse_target(&game, child, game.hwnd, 7));
        assert!(!pulse_target(&game, child, child, 7));
        assert!(!pulse_target(&game, child, game.hwnd, 8));
        assert!(!pulse_target(&game, null_mut(), game.hwnd, 7));
        for down in [true, false] {
            for key in [
                VK_W, VK_A, VK_S, VK_D, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RBUTTON,
            ] {
                let held = |vk| vk == key || (vk == VK_LBUTTON && down);
                assert!(!pulse_occupied(true, down, held));
                assert_eq!(pulse_occupied(false, down, held), key == VK_RBUTTON);
            }
            for key in [
                VK_MENU,
                VK_CONTROL,
                VK_SHIFT,
                VK_LWIN,
                VK_RWIN,
                VK_MBUTTON,
                VK_XBUTTON1,
                VK_XBUTTON2,
            ] {
                assert!(pulse_occupied(true, down, |vk| vk == key || (vk == VK_LBUTTON && down)));
            }
            assert!(pulse_occupied(true, down, |vk| !down && vk == VK_LBUTTON));
        }
    }

    #[test]
    fn pulse_releases_on_loss_of_focus_user_takeover_or_expiry() {
        for pulse in [Pulse::Catch, Pulse::Shell] {
            let (bit, _) = pulse.action();
            for reason in [CANCEL, OUTSIDE, OCCUPIED] {
                let state = Control::default();
                state.update(|_| bit);
                let lease = state
                    .reserve_action(state.gate.load(SeqCst), false)
                    .unwrap();
                let start = Instant::now();
                let never = |_: &[u32]| -> u32 { panic!("unexpected input") };
                assert_eq!(
                    pulse_with(
                        pulse,
                        &lease,
                        start,
                        |_| Err(reason),
                        never,
                        || start,
                        |_| unreachable!()
                    ),
                    Err(reason)
                );
                assert!(pulse_with(
                    pulse,
                    &lease,
                    start,
                    |_| Ok(()),
                    never,
                    || start + MAX_AGE + POLL,
                    |_| unreachable!()
                )
                .is_err());
                let t = Cell::new(start);
                let mut events = vec![];
                assert_eq!(
                    pulse_with(
                        pulse,
                        &lease,
                        start,
                        |down| if down { Err(reason) } else { Ok(()) },
                        |flags| {
                            events.push((flags.to_vec(), t.get()));
                            1
                        },
                        || t.get(),
                        |dt| t.set(t.get() + dt)
                    ),
                    Ok(start)
                );
                assert_eq!(
                    events,
                    [
                        (vec![MOUSEEVENTF_LEFTDOWN], start),
                        (vec![MOUSEEVENTF_LEFTUP], start + POLL)
                    ]
                );
                assert!(!state.down.load(SeqCst));
                state.update(|v| v & !bit);
                assert!(pulse_with(
                    pulse,
                    &lease,
                    start,
                    |_| Ok(()),
                    never,
                    || start,
                    |_| unreachable!()
                )
                .is_err());
            }
        }
    }
    // Local lossless PNG replay only. No Win32 input calls, files or frame buffers emitted.
    #[test]
    #[ignore = "set CATCH_REPLAY_DIR to the directory containing 铺抓1.png and 铺抓2.png"]
    fn catch_png_to_simulated_input() {
        replay(
            "CATCH_REPLAY_DIR",
            &["铺抓1.png", "铺抓2.png"],
            Pulse::Catch,
        );
    }
    #[test]
    #[ignore = "set SHELL_REPLAY_DIR to the directory containing 赶海.png, 赶海2.png and 赶海3.png"]
    fn shell_png_to_simulated_input() {
        replay(
            "SHELL_REPLAY_DIR",
            &["赶海.png", "赶海2.png", "赶海3.png"],
            Pulse::Shell,
        );
    }
    fn replay(var: &str, names: &[&str], pulse: Pulse) {
        use super::super::{DIALOGUE, FEEDING};
        use crate::realtime::scaler::{Area, Scaler};
        let dir = std::path::PathBuf::from(std::env::var_os(var).unwrap());
        let (bit, _) = pulse.action();
        for name in names {
            let bytes = std::fs::read(dir.join(name)).unwrap();
            let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut rgba).unwrap();
            assert_eq!(
                (info.width, info.height, info.color_type, info.bit_depth),
                (2560, 1440, png::ColorType::Rgba, png::BitDepth::Eight)
            );
            let frame = Scaler::experience(2560, 1440).normalize(&rgba);
            let icons = vision::detect(&frame);
            assert_eq!(
                icons,
                [false, bit == CATCHING, false, bit == SHELL],
                "{name}"
            );
            assert_eq!(
                vision::detect(&Scaler::new(2560, 1440).normalize(&rgba)),
                icons
            );
            assert!(dialogue::detect(&frame).is_none());
            assert!(!feed::detect(&frame));
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            let other = (SHELL | CATCHING) ^ bit;
            for enabled in [bit, bit | UNLOCK, ENABLED, ENABLED ^ bit, other] {
                let scale = Scaler::assists(
                    2560,
                    1440,
                    enabled & FEEDING != 0,
                    enabled & DIALOGUE != 0,
                    enabled & super::super::SKIP != 0,
                );
                let Area(left, top, right, bottom) = scale.crop;
                let mut raw = Vec::new();
                for y in top..bottom {
                    raw.extend_from_slice(&rgba[(y * 2560 + left) * 4..(y * 2560 + right) * 4]);
                }
                let mut frame = vec![0; 1280 * 720 * 4];
                scale.render(&raw, scale.crop, &mut frame);
                assert_eq!(vision::detect(&frame), icons);
                assert!(dialogue::detect(&frame).is_none() && !feed::detect(&frame));
                let state = Control::default();
                state.update(|_| enabled);
                let token = state.gate.load(SeqCst);
                let mut edges = Edges::default();
                let start = Instant::now();
                let mut events = vec![];
                for ms in [0, 49, 50, 99, 100] {
                    let now = start + Duration::from_millis(ms);
                    assert!(edges.usable(&frame, POLL));
                    let icons = vision::detect(&frame);
                    if enabled & bit == 0 {
                        assert_eq!(edges.observe(icons, token, now), None);
                        continue;
                    }
                    assert!(!can_feed(token, icons));
                    assert_eq!(edges.observe(icons, token, now), Some(Prompt::Pulse(pulse)));
                    if !edges.pulse.ready(now) {
                        continue;
                    }
                    let lease = state.reserve_action(token, false).unwrap();
                    assert_eq!(state.gate.load(SeqCst), token);
                    let t = Cell::new(now);
                    let sent = pulse_with(
                        pulse,
                        &lease,
                        now,
                        |down| {
                            let held =
                                |vk| vk == VK_W || vk == VK_RBUTTON || (down && vk == VK_LBUTTON);
                            if pulse_occupied(true, down, held) {
                                Err(OCCUPIED)
                            } else {
                                Ok(())
                            }
                        },
                        |flags| {
                            assert_eq!(flags.len(), 1);
                            events.push((flags[0], (t.get() - start).as_millis()));
                            1
                        },
                        || t.get(),
                        |dt| t.set(t.get() + dt),
                    )
                    .unwrap();
                    edges.pulse.finish(FeedResult::Handled, sent);
                    assert!(!state.down.load(SeqCst));
                }
                if enabled & bit == 0 {
                    assert!(events.is_empty());
                    let lease = state.reserve_action(token, false).unwrap();
                    assert_eq!(
                        pulse_with(
                            pulse,
                            &lease,
                            start,
                            |_| Ok(()),
                            |_| panic!("disabled pulse"),
                            || start,
                            |_| unreachable!()
                        ),
                        Err(CANCEL)
                    );
                    eprintln!("{name} flags={enabled} icons={icons:?} events={events:?}");
                    continue;
                }
                assert_eq!(
                    events,
                    [
                        (MOUSEEVENTF_LEFTDOWN, 0),
                        (MOUSEEVENTF_LEFTUP, 20),
                        (MOUSEEVENTF_LEFTDOWN, 50),
                        (MOUSEEVENTF_LEFTUP, 70),
                        (MOUSEEVENTF_LEFTDOWN, 100),
                        (MOUSEEVENTF_LEFTUP, 120)
                    ]
                );
                // Overwrite the previous target with a valid, empty grey frame.
                raw.fill(80);
                scale.render(&raw, scale.crop, &mut frame);
                assert!(edges.usable(&frame, POLL));
                assert_eq!(
                    edges.observe(
                        vision::detect(&frame),
                        token,
                        start + Duration::from_millis(150)
                    ),
                    None
                );
                eprintln!("{name} flags={enabled} icons={icons:?} events={events:?}");
            }
        }
    }

    #[test]
    fn reel_stage_distinguishes_inherited_color_from_unconfirmed_lift() {
        use super::super::reel::Signal::*;
        let start = Instant::now();
        for (color, label) in [
            (Unknown, "等待确认线色"),
            (White, "沿用白线 · 持续收线"),
            (Yellow, "沿用黄线 · 持续收线"),
            (Red, "沿用红线 · 调整拉力"),
        ] {
            let mut reel = Reel::new(start);
            for (seq, signal) in [(1, color), (2, Unknown)] {
                let captured = start + Duration::from_millis(seq * 40);
                reel.observe(
                    captured,
                    true,
                    Frame {
                        seq,
                        captured,
                        signal,
                    },
                );
            }
            assert_eq!(reel_stage(&reel), label);
        }
    }

    #[test]
    fn left_takeover_survives_both_lift_samples_and_resets_for_the_next_cast() {
        for during in 0..=2 {
            let input = ReelInput::default();
            for sample in 0..=2 {
                if sample == during {
                    input.record(WM_LBUTTONDOWN, 0, 0);
                    input.record(WM_LBUTTONUP, 0, 0);
                }
                if sample < 2 {
                    input.observe_prompt(true);
                }
            }
            assert_eq!(input.interruption(false, |_| false), Some("left_down"));
            input.observe_prompt(false);
            input.record(WM_RBUTTONDOWN, 0, 0);
            input.observe_prompt(true);
            input.record(WM_MOUSEWHEEL, 0, 0);
            input.observe_prompt(true);
            assert_eq!(input.interruption(false, |key| key != VK_LBUTTON), None);
            assert_eq!(
                input.interruption(false, |key| key == VK_LBUTTON),
                Some("left_held")
            );
        }
    }

    #[test]
    fn own_reel_input_survives_dword_hook_roundtrip() {
        for (flag, msg) in [
            (MOUSEEVENTF_LEFTDOWN, WM_LBUTTONDOWN),
            (MOUSEEVENTF_LEFTUP, WM_LBUTTONUP),
        ] {
            let event = mouse_input(flag);
            let sent = unsafe { event.Anonymous.mi };
            assert_eq!(sent.dwFlags, flag);
            for tag in [sent.dwExtraInfo, sent.dwExtraInfo as u32 as usize] {
                assert_eq!(mouse_stop(msg, LLMHF_INJECTED, tag), None);
                assert!(mouse_stop(msg, 0, tag).is_some());
            }
        }
        assert_eq!(
            mouse_stop(WM_LBUTTONDOWN, LLMHF_INJECTED, 0),
            Some("foreign_left_down")
        );
        let input = ReelInput::default();
        input.record(WM_LBUTTONDOWN, 0, 0);
        input.record(WM_LBUTTONUP, 0, 0);
        assert_eq!(input.interruption(false, |_| false), Some("left_down"));
    }

    #[test]
    fn reel_ignores_everything_but_external_left_transitions() {
        assert_eq!(mouse_stop(WM_MOUSEMOVE, 0, 0), None);
        assert_eq!(mouse_stop(WM_MOUSEMOVE, LLMHF_INJECTED, 0), None);
        for msg in [
            WM_LBUTTONDOWN,
            WM_LBUTTONUP,
            WM_RBUTTONDOWN,
            WM_RBUTTONUP,
            WM_MBUTTONDOWN,
            WM_MBUTTONUP,
            WM_XBUTTONDOWN,
            WM_XBUTTONUP,
            WM_MOUSEWHEEL,
            WM_MOUSEHWHEEL,
        ] {
            let left = matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP);
            assert_eq!(mouse_stop(msg, 0, 0).is_some(), left);
            assert_eq!(mouse_stop(msg, 0, MOUSE_TAG).is_some(), left);
            assert_eq!(mouse_stop(msg, LLMHF_INJECTED, 0).is_some(), left);
            assert_eq!(mouse_stop(msg, LLMHF_INJECTED, MOUSE_TAG), None);
        }
    }
    #[test]
    fn balance_down_without_touching_user_button() {
        for (hold, sent, expected) in [
            (true, 0, 0),
            (true, 1, 1),
            (false, 0, 0),
            (false, 1, 1),
            (false, 2, 0),
        ] {
            let mut releases = 0;
            let send = |flags: &[u32]| {
                if flags == [MOUSEEVENTF_LEFTUP] {
                    releases += 1;
                    1
                } else {
                    sent
                }
            };
            let state = Control::default();
            let mut button = Button {
                state: &state,
                send,
                down: false,
            };
            let result = button.press(hold);
            drop(button);
            assert_eq!(releases, expected);
            assert_eq!(result.is_ok(), sent == if hold { 1 } else { 2 });
        }
    }
    #[test]
    fn partial_click_retries_release() {
        let mut ups = 0;
        let send = |flags: &[u32]| {
            if flags == [MOUSEEVENTF_LEFTUP] {
                ups += 1;
                return u32::from(ups == 2);
            }
            1
        };
        let state = Control::default();
        let mut button = Button {
            state: &state,
            send,
            down: false,
        };
        assert!(button.press(false).is_err());
        drop(button);
        assert_eq!(ups, 2);
    }

    #[test]
    fn permanent_up_failure_is_bounded_and_blocks_all_automation() {
        let state = Control::default();
        state.update(|_| ENABLED);
        let mut ups = 0;
        let send = |flags: &[u32]| {
            if flags == [MOUSEEVENTF_LEFTUP] {
                ups += 1;
                return 0;
            }
            1
        };
        let mut button = Button {
            state: &state,
            send,
            down: false,
        };
        button.press(true).unwrap();
        drop(button);
        assert_eq!(ups, UP_ATTEMPTS);
        assert!(state.down.load(SeqCst));
        assert!(!state.pause());
        let status = state.status();
        assert!(!status.reel && !status.catching && !status.shell && !status.vault);
        assert!(status.message.contains("释放失败"));
    }

    #[test]
    fn feed_checks_only_z_even_when_other_keys_are_held() {
        let state = Control::default();
        state.update(|_| super::super::FEEDING);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        for z_down in [false, true, false] {
            let keys = key_state(ActionKey::Feed, |vk| {
                assert_eq!(vk, VK_Z);
                z_down
            });
            assert_eq!(can_press(&lease, ActionKey::Feed, keys), !z_down);
        }
    }
    #[test]
    fn both_actions_respect_held_keys_and_leases_but_only_vault_checks_modifiers() {
        for (key, vk, bit) in [
            (ActionKey::Feed, VK_Z, super::super::FEEDING),
            (ActionKey::Vault, VK_SPACE, super::super::VAULT),
        ] {
            let state = Control::default();
            state.update(|_| ENABLED);
            let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
            assert!(!can_press(&lease, key, key_state(key, |test| test == vk)));
            for held in [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN] {
                let keys = key_state(key, |test| test == held);
                assert_eq!(can_press(&lease, key, keys), key == ActionKey::Feed);
            }
            for held in [VK_W, VK_A, VK_S, VK_D, VK_UP, VK_LEFT, VK_DOWN, VK_RIGHT] {
                assert_eq!(key_state(key, |test| test == held), KeyState::Free);
            }
            assert_eq!(key_state(key, |_| key_pressed(1)), KeyState::Free);
            state.update(|v| v & !bit);
            assert!(!can_press(&lease, key, KeyState::Free));
            drop(lease);
            let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
            assert!(!can_press(&lease, key, KeyState::Free));
        }
    }
    #[test]
    fn backpack_does_not_grant_feed_or_vault_input() {
        let state = Control::default();
        state.update(|_| super::super::BACKPACK);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        assert!(!can_press(&lease, ActionKey::Feed, KeyState::Free));
        assert!(!can_press(&lease, ActionKey::Vault, KeyState::Free));
        assert!(!can_press(&lease, ActionKey::Feed, KeyState::Manual));
        assert!(!can_press(&lease, ActionKey::Feed, KeyState::Modified));
        state.update(|v| v & !super::super::BACKPACK);
        assert!(!can_press(&lease, ActionKey::Feed, KeyState::Free));
    }
    #[test]
    fn previous_injected_click_is_not_a_held_mouse_button() {
        assert!(!mouse_held(|_| key_pressed(1)));
        assert!(mouse_held(|vk| vk == VK_LBUTTON && key_pressed(i16::MIN)));
        assert!(mouse_held(
            |vk| vk == VK_LBUTTON && key_pressed(i16::MIN | 1)
        ));
    }
    #[test]
    fn feed_interval_includes_the_fifty_ms_hold() {
        let state = Control::default();
        state.update(|_| ENABLED);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        let start = Instant::now();
        let at = Cell::new(start);
        let mut events = vec![];
        let mut feed = super::super::Feeding::default();
        let result = press_feed(
            &lease,
            &mut feed.last_down,
            |vk, flags| {
                assert_eq!(vk, VK_Z);
                events.push((at.get().duration_since(start), flags.to_vec()));
                1
            },
            || true,
            || at.get(),
            |d| at.set(at.get() + d),
        );
        assert_eq!(result, FeedResult::Handled);
        assert_eq!(
            events,
            vec![
                (Duration::ZERO, vec![0]),
                (Duration::from_millis(50), vec![KEYEVENTF_KEYUP])
            ]
        );
        assert!(!state.z_down.load(SeqCst));
        assert_eq!(feed.last_down, Some(start));
        feed.finish(result);
        use super::super::FeedAction;
        let due = start + Duration::from_millis(200);
        for (ms, expected) in [
            (51, FeedAction::Cooldown(due)),
            (199, FeedAction::Cooldown(due)),
            (200, FeedAction::Press),
        ] {
            let captured = start + Duration::from_millis(ms);
            let next = feed
                .readiness
                .observe_sample(Default::default(), captured, true);
            assert_eq!(feed.decide(true, false, true, &next, captured), expected);
        }
    }
    #[test]
    fn invalidated_lease_defers_feed_before_key_down() {
        let state = Control::default();
        state.update(|_| ENABLED);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        state.update(|v| v & !ENABLED);
        assert_eq!(
            press_feed(
                &lease,
                &mut None,
                |_, _| panic!(),
                || true,
                Instant::now,
                |_| panic!()
            ),
            FeedResult::Deferred
        );
        assert!(!state.z_down.load(SeqCst));
    }
    #[test]
    fn lost_focus_releases_z_early() {
        let state = Control::default();
        state.update(|_| ENABLED);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        let start = Instant::now();
        let at = Cell::new(start);
        let mut events = vec![];
        let mut send = |_: u16, flags: &[u32]| {
            events.extend_from_slice(flags);
            1
        };
        assert_eq!(
            press_feed(
                &lease,
                &mut None,
                &mut send,
                || at.get() == start,
                || at.get(),
                |d| at.set(at.get() + d)
            ),
            FeedResult::Handled
        );
        assert_eq!(at.get(), start + POLL);
        assert_eq!(events, [0, KEYEVENTF_KEYUP]);
        assert!(!state.z_down.load(SeqCst));
    }
    #[test]
    fn feeding_balances_only_owned_z_and_never_retries_down() {
        check_key_release(ActionKey::Feed, VK_Z, "Z 键释放失败");
    }
    #[test]
    fn vault_balances_only_owned_space_and_never_retries_down() {
        check_key_release(ActionKey::Vault, VK_SPACE, "空格键释放失败");
    }
    fn check_key_release(key: ActionKey, expected_vk: u16, error: &str) {
        for (accepted, ups, expected) in [
            (2, 0, FeedResult::Handled),
            (0, 0, FeedResult::Failed),
            (1, 2, FeedResult::Handled),
            (1, UP_ATTEMPTS, FeedResult::Failed),
        ] {
            let state = Control::default();
            state.update(|_| ENABLED);
            let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
            let mut attempts = 0;
            if key == ActionKey::Feed && accepted == 2 {
                continue;
            }
            let send = |vk: u16, flags: &[u32]| {
                assert_eq!(vk, expected_vk);
                attempts += 1;
                if attempts == 1 {
                    if key == ActionKey::Feed {
                        assert_eq!(flags, [0]);
                    } else {
                        assert_eq!(flags, [0, KEYEVENTF_KEYUP]);
                    }
                    state.update(|v| v & !ENABLED);
                    return accepted;
                }
                assert_eq!(flags, [KEYEVENTF_KEYUP]);
                assert_eq!(state.z_down.load(SeqCst), expected_vk == VK_Z);
                assert_eq!(state.space_down.load(SeqCst), expected_vk == VK_SPACE);
                u32::from(attempts == 3 && ups == 2)
            };
            let result = match key {
                ActionKey::Feed => {
                    press_feed(&lease, &mut None, send, || true, Instant::now, |_| panic!())
                }
                ActionKey::Vault => press_vault(&lease, KeyState::Free, send),
            };
            assert_eq!(result, expected);
            assert_eq!(attempts, 1 + ups);
            assert!(!lease.valid());
            drop(lease);
            assert!(!state.down.load(SeqCst));
            assert_eq!(key.down(&state).load(SeqCst), ups == UP_ATTEMPTS);
            if ups == UP_ATTEMPTS {
                assert!(!state.pause());
                assert!(!state.status().feeding);
                assert!(!state.status().vault);
                assert!(state.status().message.contains(error));
            }
        }
    }
}
