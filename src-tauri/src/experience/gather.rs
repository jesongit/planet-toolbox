//! One pass per arrival banner or friend summary, using only fresh foreground frames.
mod close;
mod feedback;
mod notice;
mod templates;
use templates::Templates;
#[cfg(test)]
mod tests;
mod vision;
use super::{
    diag, thread, win, AppHandle, AtomicU64, Control, Feature, Game, Instant, Manager, Reason,
    Reservation, SeqCst, Source,
};
use crate::{
    codex::win::island::Task, cooking, timing::visit as pace, tool_settings::GatherWhitelist, visit,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Request {
    Visitors,
    Summary,
}

#[derive(Default)]
struct Latch {
    previous: bool,
    latched: bool,
    absent: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Trigger {
    arrival: Latch,
    summary: Latch,
}
impl Trigger {
    pub(super) fn interrupt(&mut self) {
        self.arrival.interrupt();
        self.summary.interrupt();
    }
    pub(super) fn observe(&mut self, p: &[u8], at: Instant) -> Option<Request> {
        let started = diag::is_enabled().then(Instant::now);
        let result = self.detect(p, at);
        if let Some(start) = started {
            diag::timing(Feature::Gather, start.elapsed());
            if let Err(reason) = result {
                diag::blocked(Feature::Gather, reason);
            }
        }
        result.ok()
    }
    fn detect(&mut self, p: &[u8], at: Instant) -> Result<Request, Reason> {
        if vision::summary_title(p) {
            self.arrival.interrupt();
            if !vision::summary_button(p) {
                self.summary.interrupt();
                return Err(Reason::SummaryButton);
            }
            return if self.summary.update(true, at) {
                Ok(Request::Summary)
            } else if self.summary.latched {
                Err(Reason::SummarySuppressed)
            } else {
                Err(Reason::SummaryConfirm)
            };
        }
        // A covered title while the same close tab is still visible is
        // insufficient evidence to rearm an already handled summary.
        if self.summary.latched && vision::summary_button(p) {
            self.summary.interrupt();
        } else {
            self.summary.update(false, at);
        }
        let banner = vision::banner(p);
        if self.arrival.update(banner == vision::Banner::Arrival, at) {
            return Ok(Request::Visitors);
        }
        Err(match banner {
            vision::Banner::Absent => Reason::NoBanner,
            vision::Banner::Other => Reason::BannerText,
            vision::Banner::Arrival if self.arrival.latched => Reason::Suppressed,
            vision::Banner::Arrival => Reason::Confirm,
        })
    }
}
impl Latch {
    fn interrupt(&mut self) {
        self.previous = false;
        self.absent = None;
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
    Summary,
    SummaryClosed,
    Icon,
    List,
    Confirm,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    CloseSummary,
    Open(i32, i32),
    Switch(usize, i32),
    Allow,
    Limited,
    Close,
    Done,
}
impl Step {
    fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Summary => ("summary", "关闭好友互动总结", "timeout_summary"),
            Self::SummaryClosed => (
                "summary_closed",
                "核对总结是否关闭",
                "timeout_summary_close",
            ),
            Self::Icon => ("icon", "打开访客列表", "timeout_icon"),
            Self::List => ("list", "核对采集开关", "timeout_list"),
            Self::Confirm => ("confirm", "确认允许采集", "timeout_confirm_or_limit"),
            Self::Closed => ("closed", "关闭访客列表", "timeout_close"),
        }
    }
}

// Only observed gold switches count towards capacity. A sent request can
// remain gray until the visitor accepts. Track it separately for this pass.
#[derive(Default)]
struct Pass {
    attempted: Vec<(usize, Option<String>)>,
    pending: Option<i32>,
}

impl Pass {
    fn selected(&mut self, row: usize, y: i32, review: &Review) {
        self.pending = Some(y);
        let name = review
            .names
            .get(row - 1)
            .and_then(|s| s.as_ref().ok())
            .cloned();
        self.attempted.push((row - 1, name));
    }
}

#[derive(PartialEq, Eq)]
struct Review {
    action: Action,
    names: Vec<Result<String, &'static str>>,
    skipped: Vec<(usize, &'static str)>,
    enabled: Option<usize>,
}

impl Review {
    fn new(action: Action) -> Self {
        Self {
            action,
            names: vec![],
            skipped: vec![],
            enabled: None,
        }
    }
    fn observe(
        step: Step,
        p: &[u8],
        list: &GatherWhitelist,
        pass: &Pass,
        templates: &Templates,
    ) -> Option<Self> {
        match step {
            Step::Summary => {
                return (vision::summary_title(p) && vision::summary_button(p))
                    .then(|| Self::new(Action::CloseSummary))
            }
            Step::SummaryClosed => {
                return (!vision::summary_title(p)
                    && !vision::summary_button(p)
                    && (visit::multiplayer_icon(p).is_some() || vision::owner(p)))
                .then(|| Self::new(Action::Done))
            }
            Step::Icon => {
                return visit::multiplayer_icon(p).map(|(x, y)| Self::new(Action::Open(x, y)))
            }
            // Only close::Check can authorize a retry or confirm the return.
            Step::Closed => return None,
            Step::Confirm if vision::confirm(p) => return Some(Self::new(Action::Allow)),
            _ => {}
        }
        if notice::full(p) && vision::owner(p) {
            let mut result = Self::new(Action::Close);
            result.enabled = Some(3);
            return Some(result);
        }
        let rows = vision::panel(p)?;
        let toast = notice::limited(p);
        if let (true, Some(y), Some((i, _))) = (toast, pass.pending, pass.attempted.last()) {
            let row = rows.get(*i)?;
            if !row.enabled && row.y == y {
                return Some(Self::new(Action::Limited));
            }
        }
        if step == Step::Confirm && rows.iter().filter(|r| r.enabled).count() < 3 {
            return None;
        }
        let result = Self::filter(&rows, list, pass, |row| templates.identify(p, row))?;
        // Do not attribute a lingering notice to the next visitor.
        if toast && matches!(result.action, Action::Switch(..)) {
            return None;
        }
        Some(result)
    }

    fn filter(
        rows: &[vision::Row],
        list: &GatherWhitelist,
        pass: &Pass,
        read: impl Fn(&vision::Row) -> Result<String, &'static str>,
    ) -> Option<Self> {
        if rows.is_empty() {
            return None;
        }
        let mut review = Self::new(Action::Close);
        let enabled = rows.iter().filter(|r| r.enabled).count();
        review.enabled = Some(enabled);
        if enabled >= 3 {
            return Some(review);
        }
        if list.enabled && !list.names.is_empty() {
            review.names = rows.iter().map(read).collect();
        }
        for (i, row) in rows.iter().enumerate() {
            if row.enabled {
                continue;
            }
            let reason = match review.names.get(i) {
                _ if pass.attempted.iter().any(|(index, _)| *index == i) => "already_handled",
                _ if list.enabled && list.names.is_empty() => "empty_list",
                Some(Err(reason)) => *reason,
                None if list.enabled => "name_missing",
                Some(Ok(name)) if !list.names.contains(name) => {
                    let length = name.chars().count();
                    if list
                        .names
                        .iter()
                        .any(|entry| entry.chars().count() == length)
                    {
                        "name_text_mismatch"
                    } else {
                        "name_length_mismatch"
                    }
                }
                Some(Ok(name))
                    if pass
                        .attempted
                        .iter()
                        .any(|(_, old)| old.as_ref() == Some(name)) =>
                {
                    "already_handled"
                }
                Some(Ok(name))
                    if review
                        .names
                        .iter()
                        .filter(|v| v.as_ref().ok() == Some(name))
                        .count()
                        > 1 =>
                {
                    "duplicate_name"
                }
                _ => {
                    review.action = Action::Switch(i + 1, row.y);
                    break;
                }
            };
            review.skipped.push((i + 1, reason));
        }
        Some(review)
    }
}

struct Run {
    id: u64,
    start: Instant,
    step: Step,
    row: usize,
    feedback: feedback::Feedback,
}

// A pointer miss precedes SendInput. Only this condition permits one fresh
// attempt at the icon. Never repeat an icon click or a switch operation.
#[derive(Default)]
struct IconRetry {
    waiting: bool,
    stable: Option<((i32, i32), Instant)>,
}
impl IconRetry {
    fn begin(&mut self, step: Step, error: &str) -> bool {
        if self.waiting || step != Step::Icon || error != cooking::desktop::POINTER_MOVED {
            return false;
        }
        self.waiting = true;
        true
    }
    fn ready(&mut self, now: Instant, point: Option<(i32, i32)>) -> bool {
        if let (Some(pos), Some((last, since))) = (point, self.stable) {
            if pos == last {
                return now.duration_since(since) >= crate::timing::gather::POINTER_STABLE;
            }
        }
        self.stable = point.map(|p| (p, now));
        false
    }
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
        list: &GatherWhitelist,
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
        if list.enabled {
            Task::Gather.update("生成白名单模板".into(), "Esc 停止".into());
        }
        let templates = Templates::new(game.pid, list)?;
        if list.enabled {
            self.log(
                "templates_ready",
                templates.unsupported.then_some("unsupported_glyph"),
            );
            self.feedback.unsupported = templates.unsupported;
        }
        let mut after = Instant::now();
        let icon_deadline = after + pace::STEP;
        let mut retry = IconRetry::default();
        let mut closing: Option<close::Check> = None;
        let mut pass = Pass::default();
        loop {
            let (_, label, timeout) = self.step.info();
            let waiting = self.step == Step::Icon && retry.waiting;
            Task::Gather.update(
                if waiting { "等待鼠标停稳" } else { label }.into(),
                self.feedback.progress(self.step, self.row, list.enabled),
            );
            self.log("search", None);
            let deadline = if let Some(check) = &closing {
                check.deadline
            } else if self.step == Step::Icon {
                icon_deadline
            } else {
                after + pace::STEP
            };
            let mut previous = None;
            let (review, at) = loop {
                thread::sleep(pace::SAMPLE);
                cancel()?;
                if !lease.valid() {
                    return Err("interrupted");
                }
                if Instant::now() >= deadline {
                    return Err(if let Some(check) = &closing {
                        check.timeout()
                    } else if waiting
                        && !retry.stable.is_some_and(|(_, t)| {
                            t.elapsed() >= crate::timing::gather::POINTER_STABLE
                        })
                    {
                        "pointer_moved"
                    } else {
                        timeout
                    });
                }
                if waiting && !retry.ready(Instant::now(), input.idle_pointer().map_err(failure)?) {
                    previous = None;
                    after = Instant::now();
                    continue;
                }
                if Instant::now() <= after {
                    continue;
                }
                let Some(f) = source.next().map_err(failure)? else {
                    if let Some(check) = &mut closing {
                        check.observe(close::Signal::NoFrame, Instant::now(), |why| {
                            self.log("close_check", Some(why))
                        });
                    }
                    previous = None;
                    continue;
                };
                if f.captured <= after || f.captured.elapsed() > super::MAX_AGE {
                    if let Some(check) = &mut closing {
                        check.observe(close::Signal::Stale, f.captured, |why| {
                            self.log("close_check", Some(why))
                        });
                    }
                    previous = None;
                    continue;
                }
                let gap = f.captured - after;
                after = f.captured;
                if !matches!(self.step, Step::Summary | Step::SummaryClosed)
                    && vision::summary_title(f.bgra)
                {
                    // Yield to the monitor for a separate double-checked close.
                    return Err("summary_visible");
                }
                if let Some(check) = &mut closing {
                    let signal = close::Signal::read(f.bgra);
                    if let Some(action) =
                        check.observe(signal, f.captured, |why| self.log("close_check", Some(why)))
                    {
                        break (Review::new(action), f.captured);
                    }
                    continue;
                }
                let found = Review::observe(self.step, f.bgra, list, &pass, &templates);
                if self.step == Step::Summary && found.is_none() {
                    return Err("summary_uncertain");
                }
                if let Some(review) = found {
                    if previous.as_ref() == Some(&review) && gap <= pace::GAP {
                        break (review, f.captured);
                    }
                    previous = Some(review);
                } else {
                    previous = None;
                }
            };
            cancel()?;
            if !lease.valid() {
                return Err("interrupted");
            }
            if let Some(count) = review.enabled {
                self.feedback.review(count, &review.skipped);
                self.log(
                    "capacity",
                    Some(match count {
                        0 => "zero",
                        1 => "one",
                        2 => "two",
                        _ => "full",
                    }),
                );
                pass.pending = None;
            }
            for &(row, reason) in &review.skipped {
                diag::gather_event(
                    self.id,
                    "list",
                    "skip",
                    row,
                    self.start.elapsed(),
                    Some(reason),
                );
            }
            let (x, y, event, next) = match review.action {
                Action::CloseSummary => {
                    let (x, y) = vision::SUMMARY_CLOSE;
                    (x, y, "close_summary", Step::SummaryClosed)
                }
                Action::Open(x, y) => (x, y, "open", Step::List),
                Action::Switch(row, y) => {
                    self.row = row;
                    if list.enabled {
                        self.log("listed", None);
                    }
                    (323, y, "switch", Step::Confirm)
                }
                Action::Allow => (751, 450, "allow", Step::List),
                Action::Limited => {
                    self.feedback.limited += 1;
                    self.log("skip", Some("daily_limit"));
                    pass.pending = None;
                    self.step = Step::List;
                    after = Instant::now();
                    continue;
                }
                Action::Close => {
                    let (x, y) = vision::PANEL_CLOSE;
                    (
                        x,
                        y,
                        if closing.is_some() {
                            "retry_close"
                        } else {
                            "close"
                        },
                        Step::Closed,
                    )
                }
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
                    self.log(
                        if closing.is_some() {
                            "retry_close_clicked"
                        } else {
                            "clicked"
                        },
                        None,
                    );
                    if let Action::Switch(row, y) = review.action {
                        pass.selected(row, y, &review);
                    }
                    if review.action == Action::Allow {
                        self.feedback.confirmed += 1;
                        self.log("confirm_clicked", None);
                    }
                }
                _ if control.input_fault() => return Err("input_fault"),
                _ if !lease.valid() => return Err("interrupted"),
                Ok(false) => return Err("input_busy"),
                Err(e) if retry.begin(self.step, e) => {
                    self.log("retry_icon", Some("pointer_moved"));
                    after = Instant::now();
                    continue;
                }
                Err(e) => return Err(failure(e)),
            }
            let sent = Instant::now();
            if review.action == Action::Close {
                if let Some(check) = &mut closing {
                    check.sent(sent);
                } else {
                    closing = Some(close::Check::new(sent));
                }
            }
            after = sent + pace::SETTLE;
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
        cooking::desktop::POINTER_MOVED => "pointer_moved",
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

pub(super) fn start(state: &Control, token: u64, app: &AppHandle, game: &Game, request: Request) {
    static ID: AtomicU64 = AtomicU64::new(1);
    let mut run = Run {
        id: ID.fetch_add(1, SeqCst),
        start: Instant::now(),
        step: match request {
            Request::Visitors => Step::Icon,
            Request::Summary => Step::Summary,
        },
        row: 0,
        feedback: feedback::Feedback::default(),
    };
    diag::hit(Feature::Gather);
    run.log("start", None);
    let Some(lease) = state.reserve(token) else {
        run.log("stop", Some("busy"));
        run.notify(app, Some("busy"));
        return;
    };
    let list = match request {
        Request::Summary => GatherWhitelist::default(),
        Request::Visitors => {
            let Some(list) = state.whitelist.lock().unwrap().clone() else {
                run.log("stop", Some("settings_unavailable"));
                run.notify(app, Some("settings_unavailable"));
                return;
            };
            run.log(
                if list.enabled {
                    "whitelist_on"
                } else {
                    "whitelist_off"
                },
                None,
            );
            if list.enabled && list.names.is_empty() {
                run.log("complete", Some("empty_list"));
                run.notify(app, Some("empty_list"));
                return;
            }
            list
        }
    };
    let control = app.state::<cooking::Control>();
    let result = run.execute(&lease, game, &control, &list);
    drop(lease);
    match result {
        Ok(()) => run.log("complete", None),
        Err(reason) => run.log("stop", Some(reason)),
    }
    run.notify(app, result.err());
    if control.input_fault() {
        super::shutdown(app);
    }
}
