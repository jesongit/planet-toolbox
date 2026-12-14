use super::{input, vision, Action, Control, Session, Stage};
use crate::{
    codex::win,
    diagnostics::{self as diag, Feature, Reason},
    realtime::Source,
};
use std::{
    mem::size_of,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

type Outcome<T = ()> = Result<T, &'static str>;
pub(super) const LOST: &str = "游戏失焦、被遮挡或窗口位置发生变化";
fn stage_feature(signal: vision::Signal) -> Option<Feature> {
    use vision::Signal::*;
    match signal {
        Start(..) => Some(Feature::CookStart),
        Skip(..) | Feast => Some(Feature::CookSkip),
        Reward(..) => Some(Feature::CookReward),
        Quality | Confirm(..) => Some(Feature::CookQuality),
        Wait | Conflict | Missing => None,
    }
}
fn held(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}
fn occupied(pressed: impl FnMut(u16) -> bool) -> bool {
    // Virtual-key codes include mouse buttons. Only the current high bit is
    // relevant; a completed tap must not cancel the session.
    (1..=254).any(pressed)
}
fn size_ok(w: usize, h: usize) -> bool {
    w >= 1280 && h >= 720 && (w as f64 / h as f64 - 16. / 9.).abs() <= 0.006
}

const MAX_AGE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(5);
const STALE: &str = "画面过期，已放弃点击";
fn interval(stage: Stage) -> Duration {
    Duration::from_millis(match stage {
        Stage::Menu => 200,
        Stage::Animation => 40,
        Stage::Result | Stage::AfterFeast => 80,
        Stage::Return => 125,
    })
}
fn deadline_check(now: Instant, deadline: Instant) -> Outcome {
    if now >= deadline {
        Err("单步等待超时，请检查游戏画面")
    } else {
        Ok(())
    }
}
fn fresh(now: Instant, captured: Instant, deadline: Instant) -> Outcome {
    deadline_check(now, deadline)?;
    if captured > now || now.duration_since(captured) > MAX_AGE {
        return Err(STALE);
    }
    Ok(())
}
// Per-session lower bounds: neither a repeated texture nor an old post-click readback
// may be counted as a second observation, even when its completion arrives later.
struct Schedule {
    due: Instant,
    after: Instant,
    seq: u64,
}
impl Schedule {
    fn new(now: Instant) -> Self {
        Self {
            due: now,
            after: now,
            seq: 0,
        }
    }
    fn accept(&mut self, seq: u64, captured: Instant, now: Instant) -> bool {
        if seq <= self.seq
            || captured <= self.after
            || captured > now
            || now.duration_since(captured) > MAX_AGE
        {
            return false;
        }
        self.seq = seq;
        self.after = captured;
        true
    }
    fn advance(&mut self, session: &Session, started: Instant, now: Instant) {
        // While tracking a click, the shared short-press cadence replaces the
        // slower stage interval. An early observation is never held for later.
        self.due = if session.repeating.is_some() || !session.pace.ready(now) {
            now + session.pace.wait(now, now.duration_since(started))
        } else {
            started + interval(session.stage)
        };
    }
    fn sent(&mut self, session: &mut Session, sent: Instant) {
        self.after = sent;
        session.sent(sent);
    }
}
fn release_partial(control: &Control, mut release: impl FnMut() -> bool) -> Outcome {
    for attempt in 0..4 {
        if attempt > 0 {
            thread::sleep(POLL);
        }
        if release() {
            return Ok(());
        }
    }
    control.0.lock().unwrap().input_fault = true;
    Err("左键释放失败，请手动按下再松开左键并重启工具箱")
}
fn black(frame: &[u8]) -> bool {
    frame
        .chunks_exact(4)
        .all(|p| p[0] < 8 && p[1] < 8 && p[2] < 8)
}
struct Game {
    dpi: u32,
    hwnd: HWND,
    pid: u32,
    rect: RECT,
    w: usize,
    h: usize,
}
impl Game {
    fn bind(id: usize, expected_pid: u32) -> Outcome<Self> {
        let (hwnd, pid) = unsafe { win::foreground_game() }.ok_or(LOST)?;
        if hwnd as usize != id || pid != expected_pid {
            return Err(LOST);
        }
        let rect = unsafe { win::visible_client(hwnd, pid) }.map_err(|_| LOST)?;
        let (w, h) = (
            (rect.right - rect.left) as usize,
            (rect.bottom - rect.top) as usize,
        );
        if !size_ok(w, h) {
            return Err("请使用至少 1280×720 的 16:9 游戏窗口");
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi == 0 {
            return Err(LOST);
        }
        Ok(Self {
            dpi,
            hwnd,
            pid,
            rect,
            w,
            h,
        })
    }
    fn check(&self) -> Outcome {
        input::check()?;
        let r = unsafe { win::visible_client(self.hwnd, self.pid) }.map_err(|_| LOST)?;
        if unsafe { GetDpiForWindow(self.hwnd) } != self.dpi
            || (r.left, r.top, r.right, r.bottom)
                != (
                    self.rect.left,
                    self.rect.top,
                    self.rect.right,
                    self.rect.bottom,
                )
        {
            return Err(LOST);
        }
        Ok(())
    }
    fn click(
        &self,
        control: &Control,
        x: i32,
        y: i32,
        captured: Instant,
        deadline: Instant,
        feature: Option<Feature>,
        authorized: impl Fn() -> bool,
    ) -> Outcome<bool> {
        let defer = |reason| {
            if let Some(feature) = feature {
                diag::blocked(feature, reason);
            }
            Ok(false)
        };
        if !(0..1280).contains(&x) || !(0..720).contains(&y) {
            return Err("按钮位置无效");
        }
        let point = POINT {
            x: self.rect.left + (x * self.w as i32 + 640) / 1280,
            y: self.rect.top + (y * self.h as i32 + 360) / 720,
        };
        let guard = || {
            self.check()?;
            if unsafe { WindowFromPoint(point) } != self.hwnd {
                return Err(LOST);
            }
            Ok(authorized() && !occupied(held))
        };
        if !guard()? {
            return defer(Reason::Input);
        }
        fresh(Instant::now(), captured, deadline)?;
        input::check()?;
        // Never accept coordinates from JS. Recheck the foreground and cursor after moving.
        unsafe {
            if SetCursorPos(point.x, point.y) == 0 {
                return Err("无法移动鼠标");
            }
            if !guard()? {
                return defer(Reason::Input);
            }
            let mut pos = POINT::default();
            if GetCursorPos(&mut pos) == 0 {
                return Err("无法检查鼠标位置");
            }
            if (pos.x, pos.y) != (point.x, point.y) {
                return defer(Reason::Pointer);
            }
            let mouse = |flags| INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: flags,
                        dwExtraInfo: input::CLICK_TAG,
                        ..Default::default()
                    },
                },
            };
            let pair = [mouse(MOUSEEVENTF_LEFTDOWN), mouse(MOUSEEVENTF_LEFTUP)];
            input::check()?;
            if GetForegroundWindow() != self.hwnd || WindowFromPoint(point) != self.hwnd {
                return Err(LOST);
            }
            fresh(Instant::now(), captured, deadline)?;
            input::check()?;
            if !authorized() {
                return defer(Reason::Cancelled);
            }
            let sent = SendInput(2, pair.as_ptr(), size_of::<INPUT>() as i32);
            if sent != 2 {
                if sent == 1 {
                    let released = release_partial(control, || {
                        SendInput(1, &pair[1], size_of::<INPUT>() as i32) == 1
                    });
                    diag::blocked(Feature::Cooking, Reason::Partial);
                    released?;
                }
                return Err("系统未接受点击，请检查游戏与工具箱的运行权限");
            }
        }
        Ok(true)
    }
    fn cook(
        &self,
        control: &Control,
        assists: &crate::experience::Control,
        rounds: u16,
        confirm_quality: bool,
        continue_on_ingredient_change: bool,
    ) -> Outcome {
        let mut session = Session::new(rounds, confirm_quality, continue_on_ingredient_change);
        {
            let mut job = control.0.lock().unwrap();
            job.status.message = session.message().into();
        }
        self.check()?;
        let mut source = Source::new(self.hwnd, self.rect)?;
        let mut schedule = Schedule::new(Instant::now());
        let mut visibility_due = Instant::now();
        let mut black_since = None;
        loop {
            // Always run this watchdog, including idle phases and empty readback polls.
            input::check()?;
            if unsafe { GetForegroundWindow() } != self.hwnd {
                return Err(LOST);
            }
            let now = Instant::now();
            let deadline = session.deadline;
            deadline_check(now, deadline)?;
            if now < schedule.due {
                if now >= visibility_due {
                    self.check()?;
                    visibility_due = now + Duration::from_millis(50);
                }
                thread::sleep(POLL.min(schedule.due - now));
                continue;
            }
            self.check()?;
            let started = Instant::now();
            let skip_token = assists.cooking_skip();
            let frame = source.next()?;
            self.check()?;
            let arrived = Instant::now();
            deadline_check(arrived, deadline)?;
            let Some(frame) = frame else {
                session.interrupt();
                thread::sleep(POLL);
                continue;
            };
            let previous = schedule.after;
            if !schedule.accept(frame.seq, frame.captured, arrived) {
                session.interrupt();
                thread::sleep(POLL);
                continue;
            }
            if frame.bgra.len() != 1280 * 720 * 4 {
                return Err("采集画面不完整");
            }
            if frame.captured.duration_since(previous) > MAX_AGE {
                session.interrupt();
            }
            if black(&frame.bgra) {
                let first = *black_since.get_or_insert(frame.captured);
                if frame.captured.duration_since(first) >= Duration::from_secs(2) {
                    return Err("持续采集到黑屏，已停止烹饪");
                }
                session.interrupt();
                schedule.advance(&session, started, Instant::now());
                continue;
            }
            black_since = None;
            let detect_start = diag::is_enabled().then(Instant::now);
            let signal = vision::detect(&frame.bgra);
            session.set_skip(skip_token.filter(|_| assists.cooking_skip() == skip_token));
            let feature = detect_start.and_then(|start| {
                diag::timing(Feature::Cooking, start.elapsed());
                stage_feature(signal)
            });
            if let Some(feature) = feature {
                diag::hit(feature);
            }
            self.check()?;
            // Use the old step's deadline through SendInput; step() starts the new one.
            let now = Instant::now();
            fresh(now, frame.captured, deadline)?;
            let action = session.try_step(&frame.bgra, signal, now, |x, y| {
                let attempt = self.click(control, x, y, frame.captured, deadline, feature, || {
                    !signal.is_skip()
                        || (skip_token.is_some() && assists.cooking_skip() == skip_token)
                });
                if let (true, Some(token)) = (signal.is_skip(), skip_token) {
                    match attempt {
                        Ok(false) => assists.skip_failed(token, "请松开按键和鼠标，并保持光标稳定"),
                        Err(error) if error != "已手动停止" => {
                            assists.skip_failed(token, error)
                        }
                        _ => (),
                    }
                }
                attempt
            });
            if let Some(feature) = feature {
                match action {
                    Ok(Action::Click(..)) => diag::sent(feature),
                    Err(error) => diag::blocked(feature, super::stop_reason(error)),
                    _ => (),
                }
            }
            {
                let mut job = control.0.lock().unwrap();
                job.status.done = session.done;
                if job.status.message != session.message() {
                    job.status.message = session.message().into();
                }
            }
            match action? {
                Action::Complete => return Ok(()),
                Action::Click(..) => schedule.sent(&mut session, Instant::now()),
                Action::Wait => (),
            }
            schedule.advance(&session, started, Instant::now());
            visibility_due = Instant::now() + Duration::from_millis(50);
        }
    }
}

fn shortcut_held(is_down: impl Fn(u16) -> bool) -> bool {
    is_down(VK_MENU) || is_down(VK_E)
}

pub(super) fn run(
    control: &Control,
    assists: &crate::experience::Control,
    rounds: u16,
    confirm_quality: bool,
    continue_on_ingredient_change: bool,
    id: usize,
    pid: u32,
) -> Outcome {
    // The initiating key-up events are harmless. Never send an Alt-modified click.
    let start = Instant::now();
    while shortcut_held(held) {
        input::check()?;
        if unsafe { GetForegroundWindow() } as usize != id {
            return Err(LOST);
        }
        if start.elapsed() > Duration::from_secs(3) {
            return Err("请松开 Alt+E 后重试");
        }
        thread::sleep(Duration::from_millis(8));
    }
    input::check()?;
    if unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() } < 0 {
        return Err(LOST);
    }
    let game = Game::bind(id, pid)?;
    game.cook(
        control,
        assists,
        rounds,
        confirm_quality,
        continue_on_ingredient_change,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_stage_and_stop_are_fixed_categories() {
        use vision::Signal::*;
        assert_eq!(stage_feature(Start(10, 5)), Some(Feature::CookStart));
        assert_eq!(stage_feature(Skip(0, 0)), Some(Feature::CookSkip));
        assert_eq!(stage_feature(Feast), Some(Feature::CookSkip));
        assert_eq!(stage_feature(Confirm(1, 2)), Some(Feature::CookQuality));
        assert_eq!(stage_feature(Reward(4, 7)), Some(Feature::CookReward));
        assert_eq!(stage_feature(Wait), None);
        assert_eq!(super::super::stop_reason("已手动停止"), Reason::Cancelled);
        assert_eq!(super::super::stop_reason("unknown"), Reason::Failed);
    }
    #[test]
    fn keyboard_and_drag_only_defer_clicks_until_release() {
        for held in [
            VK_E,
            VK_MENU,
            VK_A,
            VK_LBUTTON,
            VK_RBUTTON,
            VK_SHIFT,
            VK_XBUTTON1,
            VK_LWIN,
        ] {
            assert!(occupied(|vk| vk == held));
        }
        assert!(!occupied(|_| false));
    }
    #[test]
    fn waits_for_both_alt_and_e_to_be_released() {
        assert!(shortcut_held(|vk| matches!(vk, VK_MENU | VK_E)));
        assert!(shortcut_held(|vk| vk == VK_MENU));
        assert!(shortcut_held(|vk| vk == VK_E));
        assert!(!shortcut_held(|vk| vk == VK_Q));
        assert!(!shortcut_held(|_| false));
        assert!(!shortcut_held(|vk| vk == VK_1));
    }
    #[test]
    fn supported_resolutions_and_periods() {
        assert!(!size_ok(1024, 576));
        assert!(!size_ok(1920, 1200));
        for (w, h) in [
            (1280, 720),
            (1461, 820),
            (1920, 1080),
            (2244, 1264),
            (2560, 1440),
            (3840, 2160),
        ] {
            assert!(size_ok(w, h));
        }
        let now = Instant::now();
        let mut schedule = Schedule::new(now);
        for (stage, ms) in [
            (Stage::Menu, 200),
            (Stage::Animation, 40),
            (Stage::Result, 80),
            (Stage::Return, 125),
        ] {
            let mut session = Session::new(1, false, false);
            session.stage = stage;
            schedule.advance(&session, now, now);
            assert_eq!(schedule.due, now + Duration::from_millis(ms));
        }
    }
    #[test]
    fn rejects_repeats_delayed_frames_and_pre_action_pixels() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut s = Schedule::new(t);
        assert!(!s.accept(1, t, at(1)));
        assert!(s.accept(1, at(1), at(10)));
        assert!(!s.accept(1, at(2), at(10)));
        assert!(!s.accept(2, at(1), at(10)));
        let mut session = Session::new(1, false, false);
        session.stage = Stage::Return;
        session.previous = vision::Signal::Reward(640, 680);
        s.sent(&mut session, at(20));
        s.advance(&session, at(1), at(20));
        assert_eq!(s.due, at(51)); // 20 + 50 - 19, not the 125 ms Return period.
        assert!(!session.pace.ready(at(69)));
        assert!(session.pace.ready(at(70)));
        assert!(!s.accept(2, at(19), at(50)));
        assert!(!s.accept(3, at(20), at(50)));
        assert!(!s.accept(4, at(55), at(50)));
        assert!(s.accept(5, at(51), at(60)));
        assert!(!s.accept(6, at(75), at(576)));
    }
    #[test]
    fn deadline_independent_of_frames_and_rechecked_before_input() {
        let start = Instant::now();
        let end = start + super::super::STEP_TIMEOUT;
        assert!(deadline_check(end, end).is_err());
        assert!(fresh(end, end - POLL, end).is_err());
        assert!(fresh(start + MAX_AGE, start, end).is_ok());
        assert_eq!(fresh(start + MAX_AGE + POLL, start, end), Err(STALE));
    }

    #[test]
    fn incomplete_input_retries_release_only_and_is_bounded() {
        let control = &Control::default();
        let mut attempts = 0;
        assert!(release_partial(control, || {
            attempts += 1;
            attempts == 2
        })
        .is_ok());
        assert_eq!(attempts, 2);
        assert!(!control.0.lock().unwrap().input_fault);
        attempts = 0;
        assert!(release_partial(control, || {
            attempts += 1;
            false
        })
        .is_err());
        assert_eq!(attempts, 4);
        let mut job = control.0.lock().unwrap();
        assert!(job.input_fault);
        job.status.ready = true;
        assert!(job.begin().is_none());
        assert!(black(&[0, 0, 0, 255]));
        assert!(!black(&[0, 0, 255, 0]));
    }
}
