use super::{input, vision, Action, Control, Session, Stage};
use crate::{
    codex::win,
    diagnostics::{self as diag, Feature, Reason},
    realtime::Source,
    timing::{
        self,
        cook::{self, MAX_AGE, POLL},
    },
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
pub(crate) const LOST: &str = "游戏已失焦或窗口已切换，请切回游戏后重试";
pub(crate) const POINT_BLOCKED: &str = "点击位置不属于游戏窗口，请移开鼠标附近的悬浮窗";
pub(crate) const POINTER_MOVED: &str = "鼠标未停在采集目标位置";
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
// Windows reports both VK_MENU and VK_LMENU for one left Alt press.
// Only the icon click may exclude them, after our own successful key-down.
fn alt_exclusive(mut pressed: impl FnMut(u16) -> bool) -> bool {
    pressed(VK_LMENU) && !occupied(|key| !matches!(key, VK_MENU | VK_LMENU) && pressed(key))
}
fn send_left_alt(down: bool) -> bool {
    let key = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_LMENU,
                wScan: 0x38,
                dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                dwExtraInfo: input::CLICK_TAG,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(1, &key, size_of::<INPUT>() as i32) == 1 }
}
struct AltGuard<'a, F: FnMut(bool) -> bool> {
    control: &'a Control,
    send: F,
    down: bool,
}
impl<F: FnMut(bool) -> bool> AltGuard<'_, F> {
    fn release(&mut self) -> Outcome {
        if !std::mem::take(&mut self.down) {
            return Ok(());
        }
        release_partial(self.control, || (self.send)(false))
            .map_err(|_| "左 Alt 释放失败，请手动按下再松开左 Alt 并重启工具箱")
    }
}
impl<F: FnMut(bool) -> bool> Drop for AltGuard<'_, F> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
fn with_left_alt(
    control: &Control,
    send: impl FnMut(bool) -> bool,
    click: impl FnOnce() -> Outcome<bool>,
) -> Outcome<bool> {
    let mut key = AltGuard {
        control,
        send,
        down: false,
    };
    if !(key.send)(true) {
        return Err("系统未接受左 Alt 按下，未移动鼠标");
    }
    key.down = true;
    let result = click();
    key.release()?;
    result
}
fn size_ok(w: usize, h: usize) -> bool {
    w >= 1280 && h >= 720 && (w as f64 / h as f64 - 16. / 9.).abs() <= 0.006
}

const STALE: &str = "画面过期，已放弃点击";
fn interval(session: &Session) -> Duration {
    use vision::Signal::*;
    match (session.stage, session.previous) {
        (Stage::Menu | Stage::Return, Start(..))
        | (Stage::Result | Stage::AfterFeast, Reward(..))
        | (Stage::Result, Feast) => cook::VERIFY,
        (Stage::Menu, _) => cook::MENU,
        (Stage::Animation, _) => cook::ANIMATION,
        (Stage::Result | Stage::AfterFeast, _) => cook::RESULT,
        (Stage::Return, _) => cook::RETURN,
    }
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
            started + interval(session)
        }
        // An overdue capture or deferred repeat must still yield the CPU.
        .max(now + POLL);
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
pub(crate) struct Game {
    check_cancel: fn() -> Outcome,
    dpi: u32,
    hwnd: HWND,
    pid: u32,
    rect: RECT,
    w: usize,
    h: usize,
}
impl Game {
    pub(crate) fn bind(
        id: usize,
        expected_pid: u32,
        check_cancel: fn() -> Outcome,
    ) -> Outcome<Self> {
        let (hwnd, pid) = unsafe { win::foreground_game() }.ok_or(LOST)?;
        if hwnd as usize != id || pid != expected_pid {
            return Err(LOST);
        }
        let rect = unsafe { win::visible_client(hwnd, pid) }?;
        let (w, h) = (
            (rect.right - rect.left) as usize,
            (rect.bottom - rect.top) as usize,
        );
        if !size_ok(w, h) {
            return Err("请使用至少 1280×720 的 16:9 游戏窗口");
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi == 0 {
            return Err("无法获取游戏窗口缩放比例");
        }
        Ok(Self {
            check_cancel,
            dpi,
            hwnd,
            pid,
            rect,
            w,
            h,
        })
    }
    pub(crate) fn shop_source(&self) -> Outcome<Source> {
        self.check()?;
        Source::shop(self.hwnd, self.rect)
    }
    pub(crate) fn check(&self) -> Outcome {
        (self.check_cancel)()?;
        let r = unsafe { win::visible_client(self.hwnd, self.pid) }?;
        if unsafe { GetDpiForWindow(self.hwnd) } != self.dpi
            || (r.left, r.top, r.right, r.bottom)
                != (
                    self.rect.left,
                    self.rect.top,
                    self.rect.right,
                    self.rect.bottom,
                )
        {
            return Err(win::MOVED);
        }
        Ok(())
    }
    pub(crate) fn click(
        &self,
        control: &Control,
        x: i32,
        y: i32,
        captured: Instant,
        deadline: Instant,
        feature: Option<Feature>,
        authorized: impl Fn() -> bool,
    ) -> Outcome<bool> {
        self.click_inner(
            control, x, y, captured, deadline, feature, authorized, false,
        )
    }
    pub(crate) fn idle_pointer(&self) -> Outcome<Option<(i32, i32)>> {
        self.check()?;
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) } == 0 {
            return Err("无法检查鼠标位置");
        }
        Ok((!occupied(held) && unsafe { WindowFromPoint(p) } == self.hwnd).then_some((p.x, p.y)))
    }
    fn client_point(&self, x: i32, y: i32) -> Outcome<POINT> {
        if !(0..1280).contains(&x) || !(0..720).contains(&y) {
            return Err("按钮位置无效");
        }
        Ok(POINT {
            x: self.rect.left + (x * self.w as i32 + 640) / 1280,
            y: self.rect.top + (y * self.h as i32 + 360) / 720,
        })
    }
    // Only move our own idle cursor off a shop tile. No button input here.
    pub(crate) fn clear_shop_hover(
        &self,
        x: i32,
        y: i32,
        captured: Instant,
        deadline: Instant,
    ) -> Outcome<bool> {
        let tile = self.client_point(x, y)?;
        let away = self.client_point(480, 100)?;
        if self.idle_pointer()? != Some((tile.x, tile.y)) {
            return Ok(false);
        }
        unsafe {
            if WindowFromPoint(away) != self.hwnd {
                return Err(POINT_BLOCKED);
            }
            if GetForegroundWindow() != self.hwnd {
                return Err(LOST);
            }
            fresh(Instant::now(), captured, deadline)?;
            (self.check_cancel)()?;
            if SetCursorPos(away.x, away.y) == 0 {
                return Err("无法移动鼠标");
            }
        }
        Ok(true)
    }
    pub(crate) fn multiplayer_icon(
        &self,
        control: &Control,
        x: i32,
        y: i32,
        captured: Instant,
        deadline: Instant,
        feature: Feature,
        authorized: impl Fn() -> bool,
    ) -> Outcome<bool> {
        self.check()?;
        if occupied(held) {
            return Err("检测到鼠标或按键占用，未按下左 Alt");
        }
        if !authorized() {
            return if feature == Feature::Visit {
                Err("剪贴板已变化，拜访已停止")
            } else {
                Ok(false)
            };
        }
        fresh(Instant::now(), captured, deadline)?;
        (self.check_cancel)()?;
        if unsafe { GetForegroundWindow() } != self.hwnd {
            return Err(LOST);
        }
        with_left_alt(control, send_left_alt, || {
            thread::sleep(timing::visit::ALT_UNLOCK);
            self.click_inner(
                control,
                x,
                y,
                captured,
                deadline,
                Some(feature),
                authorized,
                true,
            )
        })
    }
    fn click_inner(
        &self,
        control: &Control,
        x: i32,
        y: i32,
        captured: Instant,
        deadline: Instant,
        feature: Option<Feature>,
        authorized: impl Fn() -> bool,
        own_alt: bool,
    ) -> Outcome<bool> {
        let visit = matches!(feature, Some(Feature::Visit));
        let defer = |reason| {
            if let Some(feature) = feature {
                diag::blocked(feature, reason);
            }
            if matches!(feature, Some(Feature::Gather)) && matches!(reason, Reason::Pointer) {
                return Err(POINTER_MOVED);
            }
            if visit {
                return Err(match reason {
                    Reason::Pointer => "鼠标未停在目标位置，已停止拜访",
                    Reason::Cancelled => "剪贴板已变化，拜访已停止",
                    _ => "检测到鼠标或按键占用，已停止拜访",
                });
            }
            Ok(false)
        };
        let point = self.client_point(x, y)?;
        let guard = || {
            self.check()?;
            if unsafe { WindowFromPoint(point) } != self.hwnd {
                return Err(POINT_BLOCKED);
            }
            let allowed = authorized();
            if visit && !allowed {
                return Err("剪贴板已变化，拜访已停止");
            }
            if own_alt {
                if !alt_exclusive(held) {
                    return if visit {
                        Err("左 Alt 已松开或检测到其他输入，已停止拜访")
                    } else {
                        Ok(false)
                    };
                }
                return Ok(allowed);
            }
            Ok(allowed && !occupied(held))
        };
        if !guard()? {
            return defer(Reason::Input);
        }
        fresh(Instant::now(), captured, deadline)?;
        (self.check_cancel)()?;
        // Never accept coordinates from JS. Recheck the foreground and cursor after moving.
        unsafe {
            if SetCursorPos(point.x, point.y) == 0 {
                return Err("无法移动鼠标");
            }
            // Let the game process the pointer move before sending the pair.
            // Never reposition over a manual movement or repeat a sent click.
            match feature {
                Some(Feature::Visit | Feature::Gather) => thread::sleep(timing::visit::HOVER),
                Some(Feature::ShopItem) => thread::sleep(timing::buy::ITEM_HOVER),
                _ => {}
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
            (self.check_cancel)()?;
            if WindowFromPoint(point) != self.hwnd {
                return Err(POINT_BLOCKED);
            }
            if GetForegroundWindow() != self.hwnd {
                return Err(LOST);
            }
            fresh(Instant::now(), captured, deadline)?;
            (self.check_cancel)()?;
            if !authorized() {
                return defer(Reason::Cancelled);
            }
            if own_alt && !alt_exclusive(held) {
                return defer(Reason::Input);
            }
            let sent = SendInput(2, pair.as_ptr(), size_of::<INPUT>() as i32);
            if sent != 2 {
                if sent == 1 {
                    let released = release_partial(control, || {
                        SendInput(1, &pair[1], size_of::<INPUT>() as i32) == 1
                    });
                    diag::blocked(feature.unwrap_or(Feature::Cooking), Reason::Partial);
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
        session.show_progress();
        let mut displayed = (session.stage, session.confirmed, session.done);
        {
            let mut job = control.0.lock().unwrap();
            job.status.message = session.message().into();
        }
        self.check()?;
        let mut source = Source::cooking(self.hwnd, self.rect)?;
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
                    visibility_due = now + cook::VISIBILITY;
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
                session.capture_gap();
                thread::sleep(POLL);
                continue;
            };
            let previous = schedule.after;
            if !schedule.accept(frame.seq, frame.captured, arrived) {
                session.capture_gap();
                thread::sleep(POLL);
                continue;
            }
            if frame.bgra.len() != 1280 * 720 * 4 {
                return Err("采集画面不完整");
            }
            if frame.captured.duration_since(previous) > MAX_AGE {
                session.capture_gap();
            }
            if black(&frame.bgra) {
                let first = *black_since.get_or_insert(frame.captured);
                if frame.captured.duration_since(first) >= cook::BLACK_TIMEOUT {
                    return Err("持续采集到黑屏，已停止烹饪");
                }
                session.capture_gap();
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
            visibility_due = Instant::now() + cook::VISIBILITY;
            let progress = (session.stage, session.confirmed, session.done);
            if progress != displayed {
                displayed = progress;
                session.show_progress();
            }
        }
    }
}

fn shortcut_held(is_down: impl Fn(u16) -> bool) -> bool {
    is_down(VK_MENU) || is_down(VK_C)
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
        if start.elapsed() > timing::SHORTCUT_TIMEOUT {
            return Err("请松开 Alt+C 后重试");
        }
        thread::sleep(timing::SHORTCUT_POLL);
    }
    input::check()?;
    if unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() } < 0 {
        return Err("无法确认游戏画面，请稍后重试");
    }
    let game = Game::bind(id, pid, input::check)?;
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
        for (text, reason) in [
            ("食材区发生变化，请重新核对", Reason::Ingredients),
            ("已返回菜单，未确认领奖", Reason::RewardMissing),
            ("无法移动鼠标", Reason::ClickFailed),
            (POINT_BLOCKED, Reason::PointCovered),
            (win::OBSCURED, Reason::Obscured),
            (win::MOVED, Reason::WindowMoved),
        ] {
            assert_eq!(super::super::stop_reason(text), reason);
        }
    }
    #[test]
    fn keyboard_and_drag_only_defer_clicks_until_release() {
        for held in [
            VK_C,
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
    fn waits_for_both_alt_and_c_to_be_released() {
        assert!(shortcut_held(|vk| matches!(vk, VK_MENU | VK_C)));
        assert!(shortcut_held(|vk| vk == VK_MENU));
        assert!(shortcut_held(|vk| vk == VK_C));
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
    fn only_actionable_candidates_accelerate_confirmation() {
        use vision::Signal::*;
        let t = Instant::now();
        let mut schedule = Schedule::new(t);
        let frame = vec![0; 1280 * 720 * 4];
        for (stage, signal, idle_ms) in [
            (Stage::Menu, Start(1150, 660), 200),
            (Stage::Return, Start(1150, 660), 125),
            (Stage::Result, Reward(640, 680), 80),
            (Stage::AfterFeast, Reward(640, 680), 80),
            (Stage::Result, Feast, 80),
        ] {
            let mut session = Session::new(2, false, false);
            session.stage = stage;
            session.set_skip(Some(1));
            assert_eq!(session.step(&frame, signal, t), Ok(Action::Wait));
            schedule.advance(&session, t, t + Duration::from_millis(10));
            assert_eq!(schedule.due, t + Duration::from_millis(40));
            session.interrupt();
            schedule.advance(&session, t, t);
            assert_eq!(schedule.due, t + Duration::from_millis(idle_ms));
            assert_eq!(session.step(&frame, signal, t), Ok(Action::Wait));
        }
    }
    #[test]
    fn faster_start_still_checks_ingredients_before_next_round() {
        let t = Instant::now();
        let mut session = Session::new(2, false, false);
        let mut frame = vec![0; 1280 * 720 * 4];
        assert!(!session.check_ingredients(&frame, t).unwrap());
        assert!(session.check_ingredients(&frame, t).unwrap());
        session.stage = Stage::Return;
        let start = vision::Signal::Start(1150, 660);
        assert_eq!(session.step(&frame, start, t), Ok(Action::Wait));
        let mut schedule = Schedule::new(t);
        schedule.advance(&session, t, t);
        frame.fill(255);
        for delay in [0, 80, 159] {
            assert_eq!(
                session.try_step(
                    &frame,
                    start,
                    schedule.due + Duration::from_millis(delay),
                    |_, _| panic!()
                ),
                Ok(Action::Wait)
            );
        }
        assert_eq!(
            session.try_step(
                &frame,
                start,
                schedule.due + Duration::from_millis(160),
                |_, _| panic!()
            ),
            Err("食材区发生变化，请重新核对")
        );
    }
    #[test]
    fn slow_capture_and_overdue_repeat_do_not_spin() {
        let t = Instant::now();
        let now = t + Duration::from_millis(250);
        let mut schedule = Schedule::new(t);
        let mut session = Session::new(1, false, false);
        schedule.advance(&session, t, now);
        assert_eq!(schedule.due, now + POLL);
        session.previous = vision::Signal::Start(1150, 660);
        session.sent(t);
        schedule.advance(&session, t, now);
        assert_eq!(schedule.due, now + POLL);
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
        let end = start + cook::STEP_TIMEOUT;
        assert!(deadline_check(end, end).is_err());
        assert!(fresh(end, end - POLL, end).is_err());
        assert!(fresh(start + MAX_AGE, start, end).is_ok());
        assert_eq!(fresh(start + MAX_AGE + POLL, start, end), Err(STALE));
    }

    #[test]
    fn visit_alt_brackets_move_and_click_even_on_interruption() {
        let control = Control::default();
        for result in [Ok(true), Ok(false), Err(LOST)] {
            let events = std::cell::RefCell::new(Vec::new());
            let outcome = with_left_alt(
                &control,
                |down| {
                    events.borrow_mut().push(if down { "down" } else { "up" });
                    true
                },
                || {
                    events.borrow_mut().push("move");
                    if result == Ok(true) {
                        events.borrow_mut().push("click");
                    }
                    result
                },
            );
            assert_eq!(outcome, result);
            let expected: &[&str] = if result == Ok(true) {
                &["down", "move", "click", "up"]
            } else {
                &["down", "move", "up"]
            };
            assert_eq!(events.into_inner(), expected);
        }
    }
    #[test]
    fn visit_alt_never_releases_unowned_key_or_replays_click() {
        let control = Control::default();
        let mut sent = vec![];
        assert!(with_left_alt(
            &control,
            |down| {
                sent.push(down);
                false
            },
            || panic!("no click")
        )
        .is_err());
        assert_eq!(sent, [true]);
        sent.clear();
        let mut clicks = 0;
        assert!(with_left_alt(
            &control,
            |down| {
                sent.push(down);
                down
            },
            || {
                clicks += 1;
                Ok(true)
            }
        )
        .is_err());
        assert_eq!(sent, [true, false, false, false, false]);
        assert_eq!(clicks, 1);
        assert!(control.input_fault());
    }
    #[test]
    fn visit_exempts_only_held_left_alt_and_its_alias() {
        assert!(alt_exclusive(|key| matches!(key, VK_MENU | VK_LMENU)));
        assert!(!alt_exclusive(|key| key == VK_MENU));
        assert!(!alt_exclusive(|_| false));
        for extra in [
            VK_RMENU, VK_ESCAPE, VK_LBUTTON, VK_CONTROL, VK_SHIFT, VK_TAB,
        ] {
            assert!(!alt_exclusive(|key| key == VK_LMENU || key == extra));
        }
        assert!(occupied(|key| key == VK_LMENU));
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
