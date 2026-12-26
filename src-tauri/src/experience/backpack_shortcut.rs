//! Alt+F owns the experience worker only while checking or processing the spare bag.
use super::*;
use crate::timing::{backpack as pace, SHORTCUT_POLL, SHORTCUT_TIMEOUT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

const STOP: &str = "一键丢东西已停止";
const LOST: &str = "一键丢东西已停止，请检查游戏窗口和鼠标位置";

pub(crate) fn stop_backpack(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<Arc<Control>>() else {
        return false;
    };
    let mut target = state.backpack_target.lock().unwrap();
    let Some((_, trace)) = target.take() else {
        return false;
    };
    if state.gate.load(SeqCst) & BACKPACK == 0 {
        return false;
    }
    state.update(|v| v & !BACKPACK);
    drop(target);
    trace.route("stop", "manual_stop");
    let _ = app.run_on_main_thread(|| win::island::Notice::General.notify(STOP, 1200));
    true
}

const BACKPACK_BLOCKED: u64 =
    COOKING | CLOSED | FAULT | UNAVAILABLE | BACKPACK | REEL_ACTIVE | CONTINUOUS;
fn request_backpack(state: &Control) -> u64 {
    state.update_unless(BACKPACK_BLOCKED, |v| v | BACKPACK)
}
pub(crate) fn start_backpack(app: &AppHandle, hwnd: usize, pid: u32) {
    let trace = diag::AltF::new();
    let Some(state) = app.try_state::<Arc<Control>>() else {
        trace.route("rejected", "unavailable");
        return;
    };
    let mut target = state.backpack_target.lock().unwrap();
    let prior = request_backpack(&state);
    let message = if prior & COOKING != 0 {
        trace.route("rejected", "cooking");
        "请先停止自动烹饪"
    } else if prior & BACKPACK_BLOCKED != 0 {
        trace.route(
            "rejected",
            if prior & REEL_ACTIVE != 0 {
                "reeling"
            } else {
                "busy_or_unavailable"
            },
        );
        "一键丢东西暂不可用"
    } else {
        trace.route("start", "alt_f");
        *target = Some(((hwnd, pid), trace));
        "正在确认备用背包"
    };
    drop(target);
    let _ = app.run_on_main_thread(move || win::island::Notice::General.notify(message, 1000));
}

fn identify(lease: &Reservation<'_>, game: &Game) -> Result<(), &'static str> {
    let mut source = Source::new(game.hwnd, game.rect)?;
    let start = Instant::now();
    let mut prior = None;
    while start.elapsed() < pace::FRAME {
        if !lease.valid() {
            return Err(backpack::CANCELLED);
        }
        if !game.valid() {
            return Err(if game.invalid_reason() == Reason::Focus {
                crate::codex::win::FOREGROUND
            } else {
                crate::codex::win::OBSCURED
            });
        }
        if !input::pointer_in_game(game) {
            return Err(input::OUTSIDE);
        }
        if let Some(f) = source.next()? {
            backpack::check(f.bgra)?;
            if f.captured.elapsed() > MAX_AGE {
                return Err("Alt+F 画面已过期，请重试");
            }
            if dialogue::detect(f.bgra).is_some() {
                return Err("请结束对话后再按 Alt+F");
            }
            if prior.is_some_and(|stamp| {
                f.captured > stamp && f.captured.duration_since(stamp) <= MAX_AGE
            }) {
                return Ok(());
            }
            prior = Some(f.captured);
            thread::sleep(pace::CONFIRM);
        } else {
            prior = None;
            thread::sleep(pace::POLL)
        }
    }
    Err(backpack::TIMEOUT)
}

fn session(
    state: &Control,
    token: u64,
    target: (usize, u32),
    trace: diag::AltF,
) -> Result<(), &'static str> {
    let Some(lease) = state.reserve(token) else {
        trace.route("rejected", "busy");
        return Err("其他自动操作正在运行");
    };
    let game = Game::bind(None).inspect_err(|e| {
        trace.route(
            "rejected",
            match *e {
                WAIT | win::FOREGROUND => "focus_lost",
                win::OBSCURED => "window_blocked",
                _ => "invalid_window",
            },
        );
    })?;
    if (game.hwnd as usize, game.pid) != target {
        trace.route("rejected", "window_changed");
        return Err(LOST);
    }
    let start = Instant::now();
    while input::pressed(VK_MENU) || input::pressed(VK_F) {
        if !lease.valid() {
            trace.route("rejected", "cancelled");
            return Ok(());
        }
        let valid = game.valid();
        if !valid || start.elapsed() > SHORTCUT_TIMEOUT {
            trace.route(
                "rejected",
                if valid {
                    "shortcut_timeout"
                } else if game.invalid_reason() == Reason::Focus {
                    "focus_lost"
                } else {
                    "window_blocked"
                },
            );
            return Err("请松开 Alt+F 后重试");
        }
        thread::park_timeout(SHORTCUT_POLL);
    }
    identify(&lease, &game).inspect_err(|e| trace.route("rejected", backpack::reason(e)))?;
    trace.route("selected", "backpack");
    backpack::run(&lease, &game, trace)
}

pub(super) fn run(state: &Control, token: u64, app: &AppHandle) {
    let Some((target, trace)) = *state.backpack_target.lock().unwrap() else {
        return;
    };
    let result = session(state, token, target, trace);
    // The input guard sees Alt before Windows delivers the second Alt+F.
    // Release inputs immediately, but keep the stop route until Alt is up.
    while state.gate.load(SeqCst) == token && input::pressed(VK_MENU) {
        thread::park_timeout(SHORTCUT_POLL);
    }
    let mut active = state.backpack_target.lock().unwrap();
    let current = state.gate.load(SeqCst);
    if current == token {
        active.take();
        state.update(|v| v & !BACKPACK);
        if let Err(reason) = result {
            let reason = win::explain(reason);
            let _ =
                app.run_on_main_thread(move || win::island::Notice::General.notify(&reason, 5500));
        }
    } else if current & BACKPACK == 0 {
        active.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn continuous_capture_excludes_actions_and_preserves_the_previous_switches() {
        let c = Control::default();
        c.update(|_| ENABLED);
        let initial = c.gate.load(SeqCst);
        let lease = c.reserve_action(initial, false).unwrap();
        assert!(!c.begin_capture());
        assert!(lease.valid());
        drop(lease);
        assert!(c.begin_capture());
        let paused = c.gate.load(SeqCst);
        assert_eq!(paused & ENABLED, ENABLED);
        assert!(!c.pause());
        assert!(c.cooking_skip().is_none());
        assert!(c.reserve_action(paused, false).is_none());
        assert!(c.reserve_reel(paused).is_none());
        assert_ne!(request_backpack(&c) & BACKPACK_BLOCKED, 0);
        assert_eq!(c.gate.load(SeqCst), paused);
        c.end_capture();
        let fresh = c.gate.load(SeqCst);
        assert_eq!(fresh & (EPOCH - 1), ENABLED);
        assert!(c.reserve(initial).is_none());
        assert!(c.reserve(fresh).is_some());
        for flag in [BACKPACK, COOKING, CLOSED, FAULT] {
            c.update(|_| flag | ENABLED);
            let before = c.gate.load(SeqCst);
            assert!(!c.begin_capture());
            assert_eq!(before, c.gate.load(SeqCst));
        }
    }
    #[test]
    fn backpack_shortcut_does_not_interrupt_a_reel_even_while_released() {
        let state = Control::default();
        state.update(|_| REEL | FEEDING);
        let token = state.gate.load(SeqCst);
        let lease = state.reserve_reel(token).unwrap();
        for down in [true, false] {
            state.down.store(down, SeqCst);
            assert_ne!(request_backpack(&state) & BACKPACK_BLOCKED, 0);
            assert!(lease.valid());
            assert_eq!(state.gate.load(SeqCst) & BACKPACK, 0);
        }
        drop(lease);
        assert_eq!(request_backpack(&state), token);
        assert_ne!(state.gate.load(SeqCst) & BACKPACK, 0);
        assert!(state.reserve_reel(token).is_none());
    }

    #[test]
    fn backpack_reserves_input_without_changing_switches_and_stop_invalidates_lease() {
        for selected in [0, REEL, ENABLED] {
            let state = Control::default();
            state.update(|_| selected | BACKPACK);
            let token = state.gate.load(SeqCst);
            let lease = state.reserve(token).unwrap();
            assert!(!state.pause());
            assert!(lease.valid());
            assert!(state.reserve_action(token, false).is_none());
            assert_eq!(state.status().feeding, selected & FEEDING != 0);
            state.update(|v| v & !BACKPACK);
            assert!(!lease.valid());
            drop(lease);
            assert_eq!(
                state.gate.load(SeqCst) & (ENABLED | BACKPACK | BUSY),
                selected
            );
            assert!(state.pause());
            assert!(state.reserve(state.gate.load(SeqCst)).is_none());
        }
    }
}
