use super::*;
use crate::{diagnostics::capture_event, experience::Control, timing::capture as pace};
use std::sync::Arc;

type Game = (usize, u32);

#[derive(Clone, Copy)]
pub(super) struct Run {
    id: u32,
    pub game: Game,
    start: Instant,
    pressed: Option<Instant>,
    last: Instant,
    pub continuous: bool,
    round: u32,
    pub previous: Option<&'static str>,
}

impl Run {
    fn new(id: u32, game: Game, now: Instant) -> Self {
        Self {
            id,
            game,
            start: now,
            pressed: Some(now),
            last: now,
            continuous: false,
            round: 1,
            previous: None,
        }
    }
    pub fn log(self, event: &'static str, reason: &'static str) {
        capture_event(self.id, self.round, self.start.elapsed(), event, reason);
    }
    pub(super) fn capture_trace(self, request: &CaptureRequest) -> win::CaptureTrace {
        win::CaptureTrace::recording(self.id, self.round, request.start, request.focus)
    }
    fn double_press(self, game: Game, now: Instant) -> bool {
        self.game == game
            && self
                .pressed
                .is_some_and(|t| now.saturating_duration_since(t) <= pace::DOUBLE_PRESS)
    }
}

pub(super) fn foreground() -> Option<Game> {
    unsafe { win::foreground_game() }.map(|(hwnd, pid)| (hwnd as usize, pid))
}

#[derive(Debug, PartialEq, Eq)]
enum Press {
    Single(u32),
    Start(u32),
    Stop,
    Busy,
    Rejected,
}

impl CaptureSlot {
    // A fast first press can finish saving before the second press starts the mode.
    pub(super) fn remember(&mut self, delta: SavedScan) -> bool {
        let valid =
            |v: &str| !v.trim().is_empty() && v.len() <= 192 && !v.chars().any(char::is_control);
        if delta.entries.len() + delta.removed.len() > 256
            || delta.entries.iter().any(|e| {
                !valid(&e.key)
                    || !valid(&e.name)
                    || !valid(&e.detail)
                    || !(1..=4).contains(&e.value)
            })
        {
            return false;
        }
        let mut entries = self.history.to_vec();
        entries.retain(|e| !delta.removed.contains(&e.key));
        for entry in delta.entries.into_iter().rev() {
            if let Some(index) = entries.iter().position(|e| e.key == entry.key) {
                if entries[index].value >= entry.value {
                    continue;
                }
                entries.remove(index);
            }
            entries.insert(0, entry);
        }
        if entries.as_slice() == &*self.history {
            return false;
        }
        self.history = entries.into();
        true
    }
    fn on_press(&mut self, game: Game, now: Instant, control: &Control) -> Press {
        if self.active().is_some() {
            return Press::Stop;
        }
        if let Some(run) = self.run.as_mut().filter(|r| r.double_press(game, now)) {
            run.pressed = None;
            if !control.begin_capture() {
                run.log("rejected", "automation_busy");
                return Press::Rejected;
            }
            run.continuous = true;
            run.log("start", "double_press");
            return Press::Start(run.id);
        }
        let Some(token) = self.begin(now) else {
            if let Some(run) = self.run.as_mut() {
                // Even during a slow single scan, two new presses can take it over.
                run.pressed = (run.game == game).then_some(now);
                run.log("rejected", "capture_busy");
            }
            return Press::Busy;
        };
        let run = Run::new(token, game, now);
        self.history = Arc::default();
        self.run = Some(run);
        run.log("route", "single_press");
        Press::Single(token)
    }
    fn end(&mut self) -> Option<(Run, Option<u32>, bool)> {
        let run = self.active()?;
        self.run = None;
        self.history = Arc::default();
        let token = self.token;
        let pending = self.finish(token);
        let publishing = pending.as_ref().is_some_and(|r| r.publishing);
        Some((run, pending.map(|_| token), publishing))
    }
    fn active(&self) -> Option<Run> {
        self.run.filter(|r| r.continuous)
    }
    fn next(&mut self, now: Instant) -> Option<(u32, u32)> {
        let mut run = self.active()?;
        if self.request.is_some()
            || now.saturating_duration_since(run.last) < pace::CONTINUOUS_INTERVAL
        {
            return None;
        }
        let token = self.begin(now)?;
        run.last = now;
        run.round += 1;
        self.run = Some(run);
        Some((token, run.id))
    }
    fn timeout(&self, now: Instant) -> Option<&'static str> {
        let request = self.request.as_ref()?;
        if !request.claimed && now.saturating_duration_since(request.start) > Duration::from_secs(5)
        {
            Some("claim_timeout")
        } else if now.saturating_duration_since(request.start) >= pace::REQUEST_TIMEOUT {
            Some("result_timeout")
        } else {
            None
        }
    }
}

pub(crate) fn blocks(app: &AppHandle, shortcut: &'static str) -> bool {
    let Some(state) = app.try_state::<CaptureState>() else {
        return false;
    };
    let Some(run) = state.request.lock().unwrap().active() else {
        return false;
    };
    run.log("blocked", shortcut);
    true
}

pub(crate) fn stop(app: &AppHandle, reason: &'static str, message: &str) {
    let Some(state) = app.try_state::<CaptureState>() else {
        return;
    };
    let Some((run, pending, publishing)) = state.request.lock().unwrap().end() else {
        return;
    };
    run.log("stop", reason);
    if let Some(token) = pending {
        let _ = app.emit_to("main", "codex-cancel", token);
    }
    app.state::<Arc<Control>>().end_capture();
    win::island::continuous(false);
    if !message.is_empty() {
        if publishing {
            win::island::Notice::Continuous
                .notify(&format!("{message}\n上架结果未确认，请到市场核对"), 5500);
        } else {
            win::island::Notice::Continuous.notify(message, 5500);
        }
    }
}

pub(crate) fn focus_changed(app: &AppHandle, hwnd: usize) {
    let Some(state) = app.try_state::<CaptureState>() else {
        return;
    };
    let lost = {
        let mut slot = state.request.lock().unwrap();
        let Some(run) = slot.run.as_mut() else { return };
        if run.game.0 == hwnd {
            return;
        }
        run.pressed = None;
        run.continuous
    };
    if lost {
        stop(app, "focus_lost", "游戏失焦，已停止");
    }
}

fn dispatch(app: &AppHandle, token: u32, run_id: u32) {
    let state = app.state::<CaptureState>();
    let trace = {
        let slot = state.request.lock().unwrap();
        let (Some(run), Some(pending)) = (slot.run, slot.request.as_ref()) else {
            return;
        };
        run.capture_trace(pending)
    };
    trace.log("start", "manual_request");
    crate::experience::unlock::manual_request(app);
    trace.log("progress", "dispatch_webview");
    if app
        .emit_to("main", "codex-capture", (token, run_id))
        .is_err()
    {
        trace.log("failed", "dispatch_failed");
        let mut slot = state.request.lock().unwrap();
        if slot.finish(token).is_some() {
            if slot.active().is_some() {
                drop(slot);
                stop(app, "dispatch_failed", "无法发送录入请求，已停止");
            } else if let Some(run) = slot.run.take() {
                run.log("stop", "dispatch_failed");
            }
        }
    } else {
        trace.log("progress", "dispatched");
    }
}

// Only the UI thread advances a session. Each wake schedules at most one successor.
// A slow scan, save or market request cannot build up a queue of stale screenshots.
fn schedule(app: &AppHandle, id: u32) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(pace::CONTINUOUS_POLL).await;
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || tick(&app, id));
    });
}

fn tick(app: &AppHandle, id: u32) {
    let state = app.state::<CaptureState>();
    let Some(run) = state
        .request
        .lock()
        .unwrap()
        .active()
        .filter(|r| r.id == id)
    else {
        return;
    };
    if foreground() != Some(run.game) {
        return stop(app, "focus_lost", "游戏失焦，已停止");
    }
    let now = Instant::now();
    let mut slot = state.request.lock().unwrap();
    if let Some(reason) = slot.timeout(now) {
        drop(slot);
        return stop(app, reason, "等待录入结果超时，已停止");
    }
    let next = slot.next(now);
    drop(slot);
    if let Some((token, run_id)) = next {
        dispatch(app, token, run_id);
    }
    schedule(app, id);
}

pub(super) fn press(app: &AppHandle, game: Game, now: Instant) {
    let state = app.state::<CaptureState>();
    let action = state
        .request
        .lock()
        .unwrap()
        .on_press(game, now, &app.state::<Arc<Control>>());
    match action {
        Press::Single(token) => dispatch(app, token, token),
        Press::Start(id) => {
            if !win::island::continuous(true) {
                return stop(app, "overlay_failed", "浮窗不可用，已停止");
            }
            let history = state.request.lock().unwrap().history.clone();
            if !history.is_empty() {
                win::island::capture_history(history);
            }
            schedule(app, id);
        }
        Press::Stop => stop(app, "manual_stop", "已退出"),
        Press::Busy => (),
        Press::Rejected => {
            win::island::Notice::Continuous.notify("其他自动操作进行中，未启动", 5500)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Press::*;
    const GAME: Game = (42, 7);

    #[test]
    fn history_promotes_first_frame_deduplicates_by_key_and_resets_on_exit() {
        let c = Control::default();
        let mut slot = CaptureSlot::default();
        let t = Instant::now();
        assert_eq!(slot.on_press(GAME, t, &c), Single(1));
        let item = |key: &str, value| Recorded {
            key: key.into(),
            name: "同名".into(),
            value,
            detail: format!("生物 · {value}星"),
        };
        let delta = |entries| SavedScan {
            entries,
            removed: vec![],
        };
        slot.finish(1);
        assert!(slot.remember(delta(vec![item("a", 1), item("b", 2)])));
        assert_eq!(slot.on_press(GAME, t, &c), Start(1));
        assert!(!slot.remember(delta(vec![item("a", 1), item("b", 1)])));
        assert!(slot.remember(delta(vec![item("b", 4), item("b", 3)])));
        assert_eq!(&*slot.history, &[item("b", 4), item("a", 1)]);
        assert!(slot.remember(SavedScan {
            entries: vec![],
            removed: vec!["a".into()]
        }));
        assert_eq!(&*slot.history, &[item("b", 4)]);
        assert!(slot.end().is_some());
        c.end_capture();
        assert!(slot.history.is_empty());
        assert_eq!(slot.on_press(GAME, t, &c), Single(2));
        assert!(slot.history.is_empty());
    }

    #[test]
    fn immediate_single_promotes_in_flight_frame_and_stop_revokes_it() {
        let control = Control::default();
        let mut slot = CaptureSlot::default();
        let t = Instant::now();
        assert_eq!(slot.on_press(GAME, t, &control), Single(1));
        assert!(slot.claim(1, t).is_some());
        assert_eq!(
            slot.on_press(GAME, t + pace::DOUBLE_PRESS, &control),
            Start(1)
        );
        assert!(slot.next(t + pace::CONTINUOUS_INTERVAL).is_none());
        assert_eq!(
            slot.on_press(GAME, t + pace::CONTINUOUS_INTERVAL, &control),
            Stop
        );
        assert_eq!(slot.end().unwrap().1, Some(1));
        control.end_capture();
        assert!(slot.next(t + pace::REQUEST_TIMEOUT).is_none());
        assert!(slot.end().is_none());
        assert_eq!(
            slot.on_press(GAME, t + Duration::from_secs(1), &control),
            Single(2)
        );
        assert!(slot.finish(1).is_none());
        assert!(slot.claim(2, t + Duration::from_secs(1)).is_some());
    }

    #[test]
    fn completed_first_frame_stays_in_same_run_and_never_builds_a_backlog() {
        let mut slot = CaptureSlot::default();
        let c = Control::default();
        let t = Instant::now();
        assert_eq!(slot.on_press(GAME, t, &c), Single(1));
        slot.finish(1).unwrap();
        assert_eq!(
            slot.on_press(GAME, t + Duration::from_millis(120), &c),
            Start(1)
        );
        assert!(slot.next(t + pace::DOUBLE_PRESS).is_none());
        let due = t + pace::CONTINUOUS_INTERVAL;
        assert_eq!(slot.next(due), Some((2, 1)));
        assert_eq!(
            slot.timeout(due + Duration::from_secs(6)),
            Some("claim_timeout")
        );
        slot.claim(2, due).unwrap();
        assert_eq!(
            slot.timeout(due + pace::REQUEST_TIMEOUT),
            Some("result_timeout")
        );
        let late = due + pace::CONTINUOUS_INTERVAL * 4;
        assert_eq!(slot.next(late), None);
        slot.finish(2).unwrap();
        assert_eq!(slot.next(late), Some((3, 1)));
        slot.finish(3).unwrap();
        assert_eq!(slot.next(late), None);
        assert_eq!(slot.end().unwrap().1, None);
        c.end_capture();
    }

    #[test]
    fn double_press_requires_same_target_short_interval_and_free_input() {
        let mut slot = CaptureSlot::default();
        let c = Control::default();
        let t = Instant::now();
        assert_eq!(slot.on_press((42, 8), t, &c), Single(1));
        slot.finish(1);
        assert_eq!(slot.on_press(GAME, t, &c), Single(2));
        slot.finish(2);
        let later = t + pace::DOUBLE_PRESS + Duration::from_millis(1);
        assert_eq!(slot.on_press(GAME, later, &c), Single(3));
        assert!(c.begin_capture());
        assert_eq!(slot.on_press(GAME, later, &c), Rejected);
        assert!(slot.active().is_none());
        c.end_capture();
        assert_eq!(
            slot.on_press(GAME, later + Duration::from_secs(1), &c),
            Busy
        );
        assert_eq!(
            slot.on_press(GAME, later + Duration::from_millis(1100), &c),
            Start(3)
        );
        assert_eq!(slot.end().unwrap().1, Some(3));
        c.end_capture();
    }
}
