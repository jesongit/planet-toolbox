//! One multiplayer session per arrival banner, using only fresh foreground frames.
#[cfg(test)]
mod tests;
mod vision;
use super::{
    diag, thread, win, AppHandle, AtomicU64, Control, Feature, Game, Instant, Manager, Reason,
    Reservation, SeqCst, Source,
};
use crate::{codex::win::island::Task, cooking, timing::visit as pace, visit};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};

#[derive(Default)]
pub(super) struct Trigger {
    previous: bool,
    latched: bool,
    absent: Option<Instant>,
}
impl Trigger {
    pub(super) fn interrupt(&mut self) {
        self.previous = false;
        self.absent = None;
    }
    pub(super) fn observe(&mut self, p: &[u8], at: Instant) -> bool {
        let started = diag::is_enabled().then(Instant::now);
        let banner = vision::banner(p);
        let fire = self.update(banner == vision::Banner::Arrival, at);
        if let Some(start) = started {
            diag::timing(Feature::Gather, start.elapsed());
            if !fire {
                diag::blocked(
                    Feature::Gather,
                    match banner {
                        vision::Banner::Absent => Reason::NoBanner,
                        vision::Banner::Other => Reason::BannerText,
                        vision::Banner::Arrival if self.latched => Reason::Suppressed,
                        vision::Banner::Arrival => Reason::Confirm,
                    },
                );
            }
        }
        fire
    }
    fn update(&mut self, visible: bool, at: Instant) -> bool {
        if !visible {
            self.previous = false;
            if at.saturating_duration_since(*self.absent.get_or_insert(at)) >= super::ABSENCE {
                self.latched = false;
            }
            return false;
        }
        self.absent = None;
        let fire = self.previous && !self.latched;
        self.previous = true;
        self.latched |= fire;
        fire
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Icon,
    List,
    Confirm,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Open(i32, i32),
    Switch(usize, i32),
    Allow,
    Close,
    Done,
}
impl Step {
    fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Icon => ("icon", "打开访客列表", "timeout_icon"),
            Self::List => ("list", "核对采集开关", "timeout_list"),
            Self::Confirm => ("confirm", "确认允许采集", "timeout_confirm"),
            Self::Closed => ("closed", "关闭访客列表", "timeout_close"),
        }
    }
    fn detect(self, p: &[u8], row: usize) -> Option<Action> {
        match self {
            Self::Icon => visit::multiplayer_icon(p).map(|(x, y)| Action::Open(x, y)),
            Self::List => next_row(&vision::panel(p)?, row),
            Self::Confirm => vision::confirm(p).then_some(Action::Allow),
            Self::Closed => visit::multiplayer_icon(p).map(|_| Action::Done),
        }
    }
}

// A delayed response must never cause another click on the same switch.
// Only proceed once all previously handled rows visibly show gold.
fn next_row(rows: &[vision::Row], last: usize) -> Option<Action> {
    if rows.is_empty() || !rows.get(..last)?.iter().all(|r| r.enabled) {
        return None;
    }
    Some(match rows.iter().position(|r| !r.enabled) {
        Some(i) => Action::Switch(i + 1, rows[i].y),
        None => Action::Close,
    })
}

struct Run {
    id: u64,
    start: Instant,
    step: Step,
    row: usize,
}
impl Run {
    fn log(&self, event: &'static str, reason: Option<&'static str>) {
        diag::gather_event(
            self.id,
            self.step.info().0,
            event,
            self.row,
            self.start.elapsed(),
            reason,
        );
    }
    fn execute(
        &mut self,
        lease: &Reservation<'_>,
        game: &Game,
        control: &cooking::Control,
    ) -> Result<(), &'static str> {
        if control.input_fault() {
            return Err("input_fault");
        }
        let _task = Task::Gather.begin();
        // Discard old taps, but honor an Esc held at the trigger.
        if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } < 0 {
            return Err("manual_stop");
        }
        let input =
            cooking::desktop::Game::bind(game.hwnd as usize, game.pid, cancel).map_err(failure)?;
        let mut source = Source::new(game.hwnd, game.rect).map_err(failure)?;
        let mut after = Instant::now();
        loop {
            let (_, label, timeout) = self.step.info();
            Task::Gather.update(label.into(), "Esc 停止".into());
            self.log("search", None);
            let deadline = after + pace::STEP;
            let mut previous = None;
            let (action, at) = loop {
                thread::sleep(pace::SAMPLE);
                cancel()?;
                if !lease.valid() {
                    return Err("interrupted");
                }
                if Instant::now() >= deadline {
                    return Err(if self.step == Step::List && self.row != 0 {
                        "timeout_enabled"
                    } else {
                        timeout
                    });
                }
                if Instant::now() <= after {
                    continue;
                }
                let Some(f) = source.next().map_err(failure)? else {
                    previous = None;
                    continue;
                };
                if f.captured <= after || f.captured.elapsed() > super::MAX_AGE {
                    previous = None;
                    continue;
                }
                let gap = f.captured - after;
                after = f.captured;
                let found = self.step.detect(f.bgra, self.row);
                if let Some(action) = found {
                    if previous == found && gap <= pace::GAP {
                        break (action, f.captured);
                    }
                }
                previous = found;
            };
            if self.step == Step::List && self.row > 0 {
                self.log("enabled", None);
            }
            let (x, y, event, next) = match action {
                Action::Open(x, y) => (x, y, "open", Step::List),
                Action::Switch(row, y) => {
                    self.row = row;
                    (323, y, "switch", Step::Confirm)
                }
                Action::Allow => (751, 450, "allow", Step::List),
                Action::Close => (408, 94, "close", Step::Closed),
                Action::Done => return Ok(()),
            };
            self.log(event, None);
            // The bound desktop input rechecks foreground, window geometry and
            // occlusion at the target. Recheck ownership before every send.
            let valid = || lease.valid();
            let result = if self.step == Step::Icon {
                input.multiplayer_icon(control, x, y, at, deadline, Feature::Gather, valid)
            } else {
                input.click(control, x, y, at, deadline, Some(Feature::Gather), valid)
            };
            match result {
                Ok(true) => {
                    diag::sent(Feature::Gather);
                    self.log("clicked", None);
                }
                _ if control.input_fault() => return Err("input_fault"),
                _ if !lease.valid() => return Err("interrupted"),
                Ok(false) => return Err("input_busy"),
                Err(e) => return Err(failure(e)),
            }
            after = Instant::now() + pace::SETTLE;
            self.step = next;
        }
    }
}

fn cancel() -> Result<(), &'static str> {
    if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } != 0 {
        Err("manual_stop")
    } else {
        Ok(())
    }
}
fn failure(error: &str) -> &'static str {
    match error {
        "manual_stop" => "manual_stop",
        win::FOREGROUND | cooking::desktop::LOST => "focus",
        win::OBSCURED | win::OFFSCREEN | cooking::desktop::POINT_BLOCKED => "blocked",
        win::MOVED => "moved",
        "检测到鼠标或按键占用，未按下左 Alt" => "input_busy",
        "画面过期，已放弃点击" => "stale",
        "单步等待超时，请检查游戏画面" => "timeout_input",
        "系统未接受点击，请检查游戏与工具箱的运行权限"
        | "系统未接受左 Alt 按下，未移动鼠标"
        | "无法移动鼠标"
        | "无法检查鼠标位置"
        | "左 Alt 释放失败，请手动按下再松开左 Alt 并重启工具箱" => {
            "input_failed"
        }
        _ => "capture_failed",
    }
}

pub(super) fn start(state: &Control, token: u64, app: &AppHandle, game: &Game) {
    static ID: AtomicU64 = AtomicU64::new(1);
    let mut run = Run {
        id: ID.fetch_add(1, SeqCst),
        start: Instant::now(),
        step: Step::Icon,
        row: 0,
    };
    diag::hit(Feature::Gather);
    run.log("start", None);
    let Some(lease) = state.reserve(token) else {
        run.log("stop", Some("busy"));
        return;
    };
    let control = app.state::<cooking::Control>();
    let result = run.execute(&lease, game, &control);
    drop(lease);
    match result {
        Ok(()) => run.log("complete", None),
        Err(reason) => run.log("stop", Some(reason)),
    }
    if control.input_fault() {
        super::shutdown(app);
    }
}
