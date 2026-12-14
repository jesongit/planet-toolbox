//! Only the capture worker calls these functions. The two low-level hooks are
//! installed for the lifetime of a reel hold, never during capture or sleep.
use super::{Control, Game, Pulse, Reservation, SeqCst, CLOSED, ENABLED, FAULT, MAX_AGE};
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
const CANCEL: &str = "";
pub(super) const OUTSIDE: &str = "请将鼠标移到游戏窗口内";
pub(super) const OCCUPIED: &str = "请松开鼠标或组合键";
const UP_ATTEMPTS: usize = 12;
pub(super) fn emergency_up() {
    let _ = send(&[MOUSEEVENTF_LEFTUP]);
}
pub(super) const FAILED: &str = "系统未接受鼠标输入";
thread_local! {static STOP:Cell<bool>=const{Cell::new(false)};}

pub(super) fn last_input() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    (unsafe { GetLastInputInfo(&mut info) } != 0).then_some(info.dwTime)
}
fn manual_mouse(flags: u32, tag: usize) -> bool {
    flags & LLMHF_INJECTED == 0 || tag != TAG
}
unsafe extern "system" fn mouse(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let e = &*(data as *const MSLLHOOKSTRUCT);
        if manual_mouse(e.flags, e.dwExtraInfo) {
            STOP.set(true)
        }
    }
    CallNextHookEx(null_mut(), code, msg, data)
}
unsafe extern "system" fn keyboard(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        STOP.set(true)
    }
    CallNextHookEx(null_mut(), code, msg, data)
}
struct Hooks(HHOOK, HHOOK);
impl Hooks {
    fn new() -> Result<Self, &'static str> {
        unsafe {
            let err = "无法监听手动操作，未按住鼠标";
            STOP.set(false);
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
    fn interrupted(&self) -> bool {
        // LL callbacks are delivered as sent messages, not queued WM_INPUT.
        let mut msg = MSG::default();
        if unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0
            && msg.message == WM_QUIT
        {
            STOP.set(true)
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

fn send(flags: &[u32]) -> u32 {
    let mut batch = [INPUT::default(); 2];
    for (event, &flag) in batch.iter_mut().zip(flags) {
        event.r#type = INPUT_MOUSE;
        event.Anonymous.mi = MOUSEINPUT {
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
// SendInput can accept only the first event of a click. Preserve ownership
// through retries, even when the window went away or the reservation expired.
pub(super) struct Button<'a, F: FnMut(&[u32]) -> u32> {
    pub(super) state: &'a Control,
    pub(super) send: F,
    pub(super) down: bool,
}
impl<F: FnMut(&[u32]) -> u32> Button<'_, F> {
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
            if (self.send)(&[MOUSEEVENTF_LEFTUP]) == 1 {
                self.state.down.store(false, SeqCst);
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
fn pressed(vk: u16) -> bool {
    key_pressed(unsafe { GetAsyncKeyState(vk as i32) })
}
fn send_key(vk: u16, flags: &[u32]) -> u32 {
    let mut batch = [INPUT::default(); 2];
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
fn press_key(
    lease: &Reservation<'_>,
    key: ActionKey,
    keys: KeyState,
    mut send: impl FnMut(u16, &[u32]) -> u32,
) -> FeedResult {
    if !lease.valid() || lease.1 & key.enabled() == 0 || keys != KeyState::Free {
        diag::blocked(
            key.feature(),
            if keys == KeyState::Free {
                Reason::Cancelled
            } else {
                Reason::Input
            },
        );
        return FeedResult::Deferred;
    }
    match send(key.vk(), &[0, KEYEVENTF_KEYUP]) {
        2 => {
            diag::sent(key.feature());
            FeedResult::Handled
        }
        1 => {
            // Only a partial SendInput grants ownership. Release that same key
            // even after cancellation, without ever retrying the DOWN event.
            let state = lease.0;
            let down = key.down(state);
            down.store(true, SeqCst);
            for _ in 0..UP_ATTEMPTS {
                if send(key.vk(), &[KEYEVENTF_KEYUP]) == 1 {
                    down.store(false, SeqCst);
                    diag::blocked(key.feature(), Reason::Partial);
                    diag::sent(key.feature());
                    return FeedResult::Handled;
                }
                thread::sleep(Duration::from_millis(8));
            }
            state.update(|v| (v & !ENABLED) | FAULT | CLOSED);
            diag::blocked(key.feature(), Reason::Partial);
            FeedResult::Failed
        }
        _ => {
            diag::blocked(key.feature(), Reason::Failed);
            FeedResult::Failed
        }
    }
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
    press_key(
        lease,
        ActionKey::Feed,
        key_state(ActionKey::Feed, pressed),
        send_key,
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
    press_key(lease, ActionKey::Vault, keys, send_key)
}

fn pointer_in_game(game: &Game) -> bool {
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
const PULSE_DURATION: Duration = Duration::from_millis(20);
const POLL: Duration = Duration::from_millis(4);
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
    if before.is_none() || before != last_input() || listener.interrupted() {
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
    diag::sent(Feature::Reel);
    // No capture, vision, UI callbacks or frame waits between DOWN and UP.
    while lease.valid() && !listener.interrupted() && game.valid() && pointer_in_game(game) {
        thread::park_timeout(Duration::from_millis(8));
    }
    drop(listener);
    Ok(())
}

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
    fn ignores_only_own_injected_mouse() {
        assert!(!manual_mouse(LLMHF_INJECTED, TAG));
        assert!(manual_mouse(0, TAG));
        assert!(manual_mouse(LLMHF_INJECTED, 0));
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
        let never = |_: u16, _: &[u32]| -> u32 { panic!("must not send input") };
        for (key, vk, bit) in [
            (ActionKey::Feed, VK_Z, super::super::FEEDING),
            (ActionKey::Vault, VK_SPACE, super::super::VAULT),
        ] {
            let state = Control::default();
            state.update(|_| ENABLED);
            let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
            for held in [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, vk] {
                let keys = key_state(key, |test| test == held);
                assert_eq!(press_key(&lease, key, keys, never), FeedResult::Deferred);
            }
            for held in [VK_W, VK_A, VK_S, VK_D, VK_UP, VK_LEFT, VK_DOWN, VK_RIGHT] {
                assert_eq!(key_state(key, |test| test == held), KeyState::Free);
            }
            assert_eq!(key_state(key, |_| key_pressed(1)), KeyState::Free);
            state.update(|v| v & !bit);
            assert_eq!(
                press_key(&lease, key, KeyState::Free, never),
                FeedResult::Deferred
            );
            drop(lease);
            let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
            assert_eq!(
                press_key(&lease, key, KeyState::Free, never),
                FeedResult::Deferred
            );
        }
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
            let result = press_key(&lease, key, KeyState::Free, |vk, flags| {
                assert_eq!(vk, expected_vk);
                attempts += 1;
                if attempts == 1 {
                    assert_eq!(flags, [0, KEYEVENTF_KEYUP]);
                    state.update(|v| v & !ENABLED);
                    return accepted;
                }
                assert_eq!(flags, [KEYEVENTF_KEYUP]);
                assert_eq!(state.z_down.load(SeqCst), expected_vk == VK_Z);
                assert_eq!(state.space_down.load(SeqCst), expected_vk == VK_SPACE);
                u32::from(attempts == 3 && ups == 2)
            });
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
