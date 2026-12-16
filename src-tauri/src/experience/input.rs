//! Only the capture worker calls these functions. The two low-level hooks are
//! installed for the entire reel, including its brief release intervals.
use super::reel::{Action, Camera, Frame, Reel};
use super::{
    Control, Game, Pulse, Reservation, SeqCst, CLOSED, ENABLED, FAULT, FEED_HOLD_MS, MAX_AGE,
};
use crate::diagnostics::{self as diag, Feature, Reason};
use std::{
    cell::Cell,
    mem::size_of,
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::PtInRect,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const TAG: usize = 0x584A455850;
// Keep the mouse marker intact even if a hook forwards only the low DWORD.
// Use a positive 32-bit value so sign extension cannot change the comparison.
const MOUSE_TAG: usize = 0x4A455850;
const CANCEL: &str = "";
pub(super) const OUTSIDE: &str = "请将鼠标移到游戏窗口内";
pub(super) const OCCUPIED: &str = "请松开鼠标或组合键";
const UP_ATTEMPTS: usize = 12;
pub(super) fn emergency_up() {
    let _ = send(&[MOUSEEVENTF_LEFTUP]);
}
pub(super) const FAILED: &str = "系统未接受鼠标输入";
thread_local! {static STOP:Cell<Option<&'static str>>=const{Cell::new(None)};}

fn stop_reel(reason: &'static str) {
    // Keep the first cause. Do not log key codes or perform I/O in a hook.
    if STOP.get().is_none() {
        STOP.set(Some(reason));
    }
}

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
        WM_MOUSEMOVE => None,
        WM_LBUTTONDOWN | WM_LBUTTONUP if injected && tag == MOUSE_TAG => None,
        WM_LBUTTONDOWN if injected => Some("foreign_left_down"),
        WM_LBUTTONUP if injected => Some("foreign_left_up"),
        WM_LBUTTONDOWN => Some("left_down"),
        WM_LBUTTONUP => Some("left_up"),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => Some("wheel"),
        _ => Some("mouse_button"),
    }
}
unsafe extern "system" fn mouse(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let e = &*(data as *const MSLLHOOKSTRUCT);
        if let Some(reason) = mouse_stop(msg as u32, e.flags, e.dwExtraInfo) {
            stop_reel(reason);
        }
    }
    CallNextHookEx(null_mut(), code, msg, data)
}
unsafe extern "system" fn keyboard(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        stop_reel("keyboard");
    }
    CallNextHookEx(null_mut(), code, msg, data)
}
struct Hooks(HHOOK, HHOOK);
impl Hooks {
    fn new() -> Result<Self, &'static str> {
        unsafe {
            let err = "无法监听手动操作，未按住鼠标";
            STOP.set(None);
            let module = GetModuleHandleW(null_mut());
            let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
            if keys.is_null() {
                return Err(err);
            }
            let pointer = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
            if pointer.is_null() {
                UnhookWindowsHookEx(keys);
                return Err(err);
            }
            Ok(Self(keys, pointer))
        }
    }
    fn interruption(&self) -> Option<&'static str> {
        // LL callbacks are delivered as sent messages, not queued WM_INPUT.
        let mut msg = MSG::default();
        if unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0
            && msg.message == WM_QUIT
        {
            stop_reel("quit");
        }
        STOP.get()
    }
}
impl Drop for Hooks {
    fn drop(&mut self) {
        unsafe {
            UnhookWindowsHookEx(self.0);
            UnhookWindowsHookEx(self.1);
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
            Self::Feed => super::FEEDING | super::TREE,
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
    } else if [VK_MENU, VK_SHIFT, VK_CONTROL, VK_LWIN, VK_RWIN]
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
            if keys == KeyState::Free {
                Reason::Cancelled
            } else {
                Reason::Input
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
    mut send: impl FnMut(u16, &[u32]) -> u32,
    valid: impl Fn() -> bool,
    now: impl Fn() -> Instant,
    wait: impl Fn(Duration),
) -> FeedResult {
    let debug = diag::is_enabled();
    let interval = lease.0.feed_interval();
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
                interval_ms: interval,
                actual_hold_ms: None,
                up_attempts: 0,
                interrupted: false,
            });
        }
        return FeedResult::Failed;
    }
    let mut key = HeldKey::new(lease.0, ActionKey::Feed, send);
    let start = now();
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
            interval_ms: interval,
            actual_hold_ms: released.then(|| now().duration_since(start).as_millis() as u64),
            up_attempts: key.attempts,
            interrupted,
        });
    }
    result
}

pub(super) fn perform_feed(lease: &Reservation<'_>, game: &Game, captured: Instant) -> FeedResult {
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
    before: Option<u32>,
) -> Result<(), &'static str> {
    let listener = Hooks::new()?;
    let mut button = Button {
        state: lease.0,
        send,
        down: false,
    };
    if !game.valid() || !lease.valid() {
        return Err(CANCEL);
    }
    if !pointer_in_game(game) {
        return Err(OUTSIDE);
    }
    if before.is_none() || before != last_input() || listener.interruption().is_some() {
        return Err(CANCEL);
    }
    if !pointer_in_game(game) {
        return Err(OUTSIDE);
    }
    if occupied() {
        return Err(OCCUPIED);
    }
    if lease.1 & super::REEL == 0 || captured.elapsed() > MAX_AGE || !lease.valid() {
        return Err(CANCEL);
    }
    button.press(true)?;
    let start = Instant::now();
    diag::sent(Feature::Reel);
    diag::reel_event("down", "lift", Duration::ZERO, captured.elapsed());
    let mut camera = Camera::start(game, start)?;
    use crate::codex::win::island::Task;
    let _status = Task::Reel.begin();
    Task::Reel.update("提竿控线".into(), "白黄按住 · 红线拉扯".into());
    let mut shown = super::reel::Signal::Lift;
    control_reel(
        &mut button,
        start,
        |now| {
            let frame = camera.poll(now)?;
            if let Some(frame) = &frame {
                use super::reel::Signal;
                if shown != frame.signal {
                    shown = frame.signal;
                    let stage = match shown {
                        Signal::White => "白线 · 持续收线",
                        Signal::Yellow => "黄线 · 持续收线",
                        Signal::Red => "红线 · 调整拉力",
                        Signal::Unknown => "等待确认线色",
                        Signal::Lift => "提竿控线",
                        Signal::Caught | Signal::Idle => "核对收杆结果",
                        Signal::Dialogue | Signal::Blocked => "画面已切换",
                    };
                    Task::Reel.update(stage.into(), "白黄按住 · 红线拉扯".into());
                }
            }
            Ok(frame)
        },
        |down| {
            if !lease.valid() {
                Some("cancelled")
            } else if let Some(reason) = listener.interruption() {
                Some(reason)
            } else if !game.valid() || !pointer_in_game(game) {
                Some("window")
            } else if !down && occupied() {
                Some("occupied")
            } else if !down && !lease.valid() {
                Some("cancelled")
            } else if !down {
                listener.interruption()
            } else {
                None
            }
        },
        Instant::now,
        thread::park_timeout,
    )
}

fn control_reel(
    button: &mut Button<'_, impl FnMut(&[u32]) -> u32>,
    start: Instant,
    mut poll: impl FnMut(Instant) -> Result<Option<Frame>, &'static str>,
    mut interrupt: impl FnMut(bool) -> Option<&'static str>,
    now: impl Fn() -> Instant,
    wait: impl Fn(Duration),
) -> Result<(), &'static str> {
    let mut reel = Reel::new(start);
    let reason = loop {
        if let Some(reason) = interrupt(button.down).or_else(|| reel.expired(now())) {
            break reason;
        }
        let frame = match poll(now()) {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                wait(REEL_POLL);
                continue;
            }
            Err(reason) => break reason,
        };
        let previous = reel.signal;
        let action = reel.observe(now(), button.down, frame);
        let label = reel.signal.label();
        if previous != reel.signal {
            diag::reel_event(
                "signal",
                label,
                now().duration_since(reel.changed),
                now().duration_since(reel.latest),
            );
        }
        let event = match action {
            Action::End(reason) => break reason,
            Action::Keep => continue,
            Action::Up => {
                button.release()?;
                "up"
            }
            Action::Down => {
                if let Some(reason) = interrupt(false).or_else(|| reel.expired(now())) {
                    break reason;
                }
                button.press(true)?;
                "down"
            }
        };
        let changed = now();
        diag::reel_event(
            event,
            label,
            changed.duration_since(reel.changed),
            changed.duration_since(reel.latest),
        );
        reel.changed = changed;
    };
    button.release()?;
    diag::reel_event(
        "end",
        reason,
        now().duration_since(reel.changed),
        now().duration_since(reel.latest),
    );
    Ok(())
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
    fn own_reel_input_survives_dword_hook_roundtrip() {
        STOP.set(None);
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
        stop_reel("keyboard");
        stop_reel("wheel");
        assert_eq!(STOP.replace(None), Some("keyboard"));
    }

    #[test]
    fn reel_ignores_motion_but_stops_on_buttons_and_wheels() {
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
            assert!(mouse_stop(msg, 0, 0).is_some());
            assert!(mouse_stop(msg, 0, MOUSE_TAG).is_some());
            assert!(mouse_stop(msg, LLMHF_INJECTED, 0).is_some());
            assert_eq!(
                mouse_stop(msg, LLMHF_INJECTED, MOUSE_TAG).is_none(),
                matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP)
            );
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
    fn key_guards_block_manual_or_modified_input_and_invalid_leases() {
        for (key, vk, bit) in [
            (ActionKey::Feed, VK_Z, super::super::FEEDING),
            (ActionKey::Vault, VK_SPACE, super::super::VAULT),
        ] {
            let state = Control::default();
            state.update(|_| ENABLED);
            let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
            for held in [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, vk] {
                let keys = key_state(key, |test| test == held);
                assert!(!can_press(&lease, key, keys));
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
    fn tree_can_feed_without_enabling_vault_or_overriding_manual_input() {
        let state = Control::default();
        state.update(|_| super::super::TREE);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        assert!(can_press(&lease, ActionKey::Feed, KeyState::Free));
        assert!(!can_press(&lease, ActionKey::Vault, KeyState::Free));
        assert!(!can_press(&lease, ActionKey::Feed, KeyState::Manual));
        assert!(!can_press(&lease, ActionKey::Feed, KeyState::Modified));
        state.update(|v| v & !super::super::TREE);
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
    fn feed_waits_once_then_counts_interval_from_release() {
        let state = Control::default();
        state.update(|_| ENABLED);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        let start = Instant::now();
        let at = Cell::new(start);
        let mut events = vec![];
        let result = press_feed(
            &lease,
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
        let mut feed = super::super::Feeding::default();
        feed.finish(result, at.get());
        assert!(!feed.repeat.ready(at.get() + Duration::from_millis(999)));
        assert!(feed.repeat.ready(at.get() + Duration::from_millis(1000)));
    }
    #[test]
    fn invalidated_lease_defers_feed_before_key_down() {
        let state = Control::default();
        state.update(|_| ENABLED);
        let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
        state.update(|v| v & !ENABLED);
        assert_eq!(
            press_feed(&lease, |_, _| panic!(), || true, Instant::now, |_| panic!()),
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
                ActionKey::Feed => press_feed(&lease, send, || true, Instant::now, |_| panic!()),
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
