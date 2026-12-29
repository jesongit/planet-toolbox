//! Fixed-recipe cooking. Only the foreground game hotkey can start a session.
pub(crate) mod desktop;
mod ingredients;
mod input;
pub(crate) mod vision;
use crate::{
    codex::win::{self, island::Task},
    diagnostics::{self as diag, Feature, Reason},
    repeat::Repeat,
    timing::{self, cook},
    tool_settings::{self, Cooking},
    tool_startup::Persistence,
};
use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
    thread,
    time::Instant,
};
use tauri::{AppHandle, Manager, State};
use vision::Signal;
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, Default)]
#[serde(rename_all = "lowercase")]
enum Phase {
    #[default]
    Idle,
    Running,
    Finished,
}
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    persistence: Persistence,
    confirm_quality: bool,
    continue_on_ingredient_change: bool,
    rounds: u16,
    ready: bool,
    phase: Phase,
    done: u64,
    message: String,
}
impl Default for Status {
    fn default() -> Self {
        Self {
            persistence: Persistence::default(),
            rounds: 1,
            confirm_quality: false,
            continue_on_ingredient_change: false,
            ready: false,
            phase: Phase::Idle,
            done: 0,
            message: String::new(),
        }
    }
}
#[derive(Default)]
struct Job {
    input_fault: bool,
    status: Status,
    finished: Option<Instant>,
}
impl Job {
    fn configure(
        &mut self,
        rounds: u16,
        confirm_quality: bool,
        continue_on_ingredient_change: Option<bool>,
    ) -> Result<Status, &'static str> {
        if rounds > tool_settings::MAX_ROUNDS {
            return Err("请输入 0 至 999 的整数，0 表示无限");
        }
        if self.status.phase == Phase::Running {
            return Err("烹饪中无法修改设置");
        }
        self.status.rounds = rounds;
        self.status.confirm_quality = confirm_quality;
        self.status.continue_on_ingredient_change = continue_on_ingredient_change.unwrap_or(false);
        Ok(self.status.clone())
    }
    fn begin(&mut self) -> Option<(u16, bool, bool)> {
        if self.input_fault
            || !self.status.ready
            || self.status.phase == Phase::Running
            || self
                .finished
                .is_some_and(|t| t.elapsed() < timing::START_DEBOUNCE)
        {
            return None;
        }
        self.status.phase = Phase::Running;
        self.status.done = 0;
        self.status.message.clear();
        Some((
            self.status.rounds,
            self.status.confirm_quality,
            self.status.continue_on_ingredient_change,
        ))
    }
}
#[derive(Default)]
pub struct Control(Mutex<Job>);
impl Control {
    pub fn new(ready: bool) -> Self {
        let mut job = Job::default();
        job.status.ready = ready;
        Self(Mutex::new(job))
    }
    pub(crate) fn restore(&self, persistence: Persistence, settings: Option<Cooking>) {
        let mut job = self.0.lock().unwrap();
        if let Some(value) = settings {
            job.status.rounds = value.rounds;
            job.status.confirm_quality = value.confirm_quality;
            job.status.continue_on_ingredient_change = value.continue_on_ingredient_change;
        }
        job.status.persistence = persistence;
    }
    pub(crate) fn input_fault(&self) -> bool {
        self.0.lock().unwrap().input_fault
    }
    fn stop_if_running(&self, stop: impl FnOnce()) -> bool {
        let job = self.0.lock().unwrap();
        if job.status.phase != Phase::Running {
            return false;
        }
        stop();
        true
    }
}
#[tauri::command]
pub fn cooking_status(state: State<'_, Control>) -> Status {
    state.0.lock().unwrap().status.clone()
}
#[tauri::command]
pub fn cooking_configure(
    app: AppHandle,
    state: State<'_, Control>,
    rounds: u16,
    confirm_quality: bool,
    continue_on_ingredient_change: Option<bool>,
) -> Result<Status, &'static str> {
    let mut job = state.0.lock().unwrap();
    if !job.status.persistence.settings_ready {
        return Err("工具设置尚未就绪");
    }
    let status = job.configure(rounds, confirm_quality, continue_on_ingredient_change)?;
    let settings = Cooking {
        rounds,
        confirm_quality,
        continue_on_ingredient_change: status.continue_on_ingredient_change,
    };
    job.status
        .persistence
        .saved(tool_settings::save_cooking(&app, settings));
    Ok(job.status.clone())
}
pub fn stop_running(app: &AppHandle) -> bool {
    app.try_state::<Control>()
        .is_some_and(|control| control.stop_if_running(input::stop))
}
pub fn request_start(app: &AppHandle, id: usize, pid: u32) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || start(handle, id, pid));
}
// The timer belongs to the UI thread. The worker never waits on the UI.
type CookResult = Result<(), (&'static str, std::borrow::Cow<'static, str>)>;
fn failure(reason: &'static str) -> (&'static str, std::borrow::Cow<'static, str>) {
    (reason, win::explain(reason))
}
struct Worker {
    timer: usize,
    app: AppHandle,
    hidden: bool,
    anchor: win::NoticeAnchor,
    task: thread::JoinHandle<CookResult>,
}
thread_local! {
    static ACTIVE:RefCell<Option<Worker>>=const{RefCell::new(None)};
    static EXITING:Cell<bool>=const{Cell::new(false)};
}
pub fn interrupt() {
    EXITING.set(true);
    input::stop();
}
pub fn join() {
    if let Some(worker) = ACTIVE.take() {
        unsafe {
            KillTimer(std::ptr::null_mut(), worker.timer);
        }
        if let Some(result) = win::capture_watch::finish_worker(worker.task, "wgc_cooking") {
            record_outcome(
                result
                    .unwrap_or_else(|_| Err(failure("烹饪线程异常退出")))
                    .map_err(|e| e.0),
            );
        }
    }
}
unsafe extern "system" fn completed(_: HWND, _: u32, timer: usize, _: u32) {
    let ready = ACTIVE.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|worker| worker.timer == timer && worker.task.is_finished())
    });
    if ready && !EXITING.get() {
        if let Some(worker) = ACTIVE.take() {
            KillTimer(std::ptr::null_mut(), timer);
            let outcome = worker
                .task
                .join()
                .unwrap_or_else(|_| Err(failure("烹饪线程异常退出")));
            finish(&worker.app, worker.anchor, worker.hidden, true, outcome);
        }
    }
}
fn start(app: AppHandle, id: usize, pid: u32) {
    if EXITING.get() || unsafe { win::foreground_game() } != Some((id as HWND, pid)) {
        return;
    }
    let state = app.state::<Control>();
    let settings = {
        let mut job = state.0.lock().unwrap();
        if !job.status.persistence.settings_ready {
            return;
        }
        if job.input_fault {
            drop(job);
            win::island::Notice::Cooking.notify(
                "自动输入已停用\n请手动按下再松开左键并重启工具箱",
                cook::FAULT_NOTICE_MS,
            );
            return;
        }
        let settings = job.begin();
        if settings.is_some() {
            // Publish Running and reset cancellation under the same lock.
            input::start();
        }
        settings
    };
    let Some((rounds, confirm_quality, continue_on_ingredient_change)) = settings else {
        return;
    };
    diag::enabled(Feature::Cooking, true);
    diag::hit(Feature::Cooking);
    let anchor = win::notice_anchor();
    if !crate::experience::pause_for_cooking(&app) {
        finish(
            &app,
            anchor,
            false,
            false,
            Err(failure("体验优化正在释放输入，请稍后重试")),
        );
        return;
    }
    let timer = unsafe {
        SetTimer(
            std::ptr::null_mut(),
            0,
            cook::COMPLETION_POLL_MS,
            Some(completed),
        )
    };
    if timer == 0 {
        finish(
            &app,
            anchor,
            false,
            true,
            Err(failure("无法启动烹饪计时器")),
        );
        return;
    }
    let hidden = win::hide_for_cooking(&app);
    let handle = app.clone();
    match thread::Builder::new()
        .name("cooking".into())
        .spawn(move || {
            let _status = Task::Cooking.begin();
            Task::Cooking.update(
                "准备中 · 核对游戏窗口".into(),
                ingredient_settings(confirm_quality, continue_on_ingredient_change),
            );
            desktop::run(
                &handle.state::<Control>(),
                &handle.state::<std::sync::Arc<crate::experience::Control>>(),
                rounds,
                confirm_quality,
                continue_on_ingredient_change,
                id,
                pid,
            )
            .map_err(failure)
        }) {
        Ok(task) => {
            ACTIVE.replace(Some(Worker {
                app,
                hidden,
                anchor,
                timer,
                task,
            }));
        }
        Err(_) => {
            unsafe {
                KillTimer(std::ptr::null_mut(), timer);
            }
            finish(&app, anchor, hidden, true, Err(failure("无法启动烹饪任务")));
        }
    }
}
fn stop_reason(error: &str) -> Reason {
    match error {
        "已手动停止" => Reason::Cancelled,
        "体验优化正在释放输入，请稍后重试" => Reason::Busy,
        "单步等待超时，请检查游戏画面" | "请松开 Alt+C 后重试" => {
            Reason::Timeout
        }
        "画面信号冲突，已停止" => Reason::Conflict,
        "食材不足或出现探索按钮" => Reason::NoFood,
        "画面过期，已放弃点击" => Reason::Stale,
        "持续采集到黑屏，已停止烹饪" => Reason::Black,
        desktop::LOST | win::FOREGROUND => Reason::Focus,
        desktop::POINT_BLOCKED => Reason::PointCovered,
        win::MOVED => Reason::WindowMoved,
        win::OFFSCREEN => Reason::Offscreen,
        win::OBSCURED => Reason::Obscured,
        "食材区发生变化，请重新核对" => Reason::Ingredients,
        "已返回菜单，未确认领奖" => Reason::RewardMissing,
        "按钮位置无效"
        | "无法移动鼠标"
        | "无法检查鼠标位置"
        | "系统未接受点击，请检查游戏与工具箱的运行权限" => {
            Reason::ClickFailed
        }
        "食材画面不完整" | "采集画面不完整" => Reason::Incomplete,
        "WGC 采集中断，已停止当前操作，请稍后重试"
        | "WGC 采集失败，GDI 备用已关闭，请重试"
        | "GDI 备用设置已变化，已停止当前采集，请重试" => Reason::CaptureFailed,
        "画面采集超时，已丢弃过期帧" => Reason::Stale,
        "遇到高品质食材确认，请手动处理" | "未能定位高品质确认按钮，请手动处理" => {
            Reason::Confirm
        }
        _ => Reason::Failed,
    }
}
fn record_outcome(result: Result<(), &str>) {
    diag::enabled(Feature::Cooking, false);
    match result {
        Ok(()) => diag::sent(Feature::Cooking),
        Err(error) => diag::blocked(Feature::Cooking, stop_reason(error)),
    }
}
fn finish(
    app: &AppHandle,
    anchor: win::NoticeAnchor,
    hidden: bool,
    paused: bool,
    result: CookResult,
) {
    input::stop();
    record_outcome(result.as_ref().map(|_| ()).map_err(|e| e.0));
    let (message, input_fault) = {
        let state = app.state::<Control>();
        let mut job = state.0.lock().unwrap();
        job.finished = Some(Instant::now());
        let status = &mut job.status;
        status.phase = Phase::Finished;
        status.message = match result {
            Ok(()) => "已完成".into(),
            Err((_, message)) => message.into_owned(),
        };
        let limit = if status.rounds == 0 {
            "不限".into()
        } else {
            status.rounds.to_string()
        };
        (
            format!("已确认 {}/{} 轮\n{}", status.done, limit, status.message),
            job.input_fault,
        )
    };
    if hidden {
        win::restore_after_cooking(app)
    }
    if input_fault {
        crate::experience::shutdown(app);
    } else if paused {
        crate::experience::resume_after_cooking(app);
    }
    win::island::Notice::Cooking.show(anchor, &message, cook::FINISH_NOTICE_MS);
}

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
enum Stage {
    Menu,
    Animation,
    Result,
    AfterFeast,
    Return,
}
struct Session {
    confirm_quality: bool,
    continue_on_ingredient_change: bool,
    confirmed: bool,
    rounds: u16,
    done: u64,
    stage: Stage,
    previous: Signal,
    repeating: Option<Signal>,
    skip_token: Option<u64>,
    skip_retry: Option<(Signal, Instant)>,
    pace: Repeat,
    ingredients: ingredients::Guard,
    deadline: Instant,
}
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Wait,
    Click(i32, i32),
    Complete,
}
fn ingredient_settings(confirm_quality: bool, continue_on_change: bool) -> String {
    let quality = if confirm_quality { "开" } else { "关" };
    let change = if continue_on_change {
        "继续"
    } else {
        "停止"
    };
    format!("高品质{quality} · 换料{change}")
}
impl Session {
    fn new(rounds: u16, confirm_quality: bool, continue_on_ingredient_change: bool) -> Self {
        Self {
            rounds,
            confirm_quality,
            continue_on_ingredient_change,
            confirmed: false,
            done: 0,
            stage: Stage::Menu,
            previous: Signal::Wait,
            repeating: None,
            skip_token: None,
            skip_retry: None,
            pace: Repeat::default(),
            ingredients: ingredients::Guard::default(),
            deadline: Instant::now() + cook::STEP_TIMEOUT,
        }
    }
    fn show_progress(&self) {
        // done advances only after the menu reappears. Show the active round until then.
        let current = self.done.saturating_add(1);
        let rounds = if self.rounds == 0 {
            format!("第 {current} 轮 · 不限")
        } else {
            format!("{current}/{} 轮", self.rounds)
        };
        let stage = match self.stage {
            Stage::Menu => "等待开火",
            Stage::Animation if self.confirmed => "已点高品质确认",
            Stage::Animation => "等待出锅",
            Stage::Result => "等待展示或领奖",
            Stage::AfterFeast => "等待领奖",
            Stage::Return => "等待返回菜单",
        };
        Task::Cooking.update(
            format!("{rounds} · {stage}"),
            ingredient_settings(self.confirm_quality, self.continue_on_ingredient_change),
        );
    }
    fn message(&self) -> &'static str {
        match self.stage {
            Stage::Menu => "等待识别开火按钮",
            Stage::Animation => "已识别开火，等待播放结束或领奖",
            Stage::Result => "等待展示或领奖",
            Stage::AfterFeast => "已尝试跳过烹饪展示，等待领奖",
            Stage::Return => "已识别领奖，等待返回菜单",
        }
    }
    // The session progresses exactly once for a first click. Only a successfully
    // sent action can authorize a repeat. A gap always breaks frame confirmation.
    fn sent(&mut self, now: Instant) {
        // Re-arm from the actual send time. Keep the original target and
        // step deadline so retries cannot drift or prolong a stuck step.
        if self.previous.is_skip() {
            let anchor = self.skip_retry.map_or(self.previous, |(anchor, _)| anchor);
            self.skip_retry = Some((anchor, now + timing::SKIP_RETRY));
        } else {
            self.repeating.get_or_insert(self.previous);
            self.skip_retry = None;
        }
        self.pace.sent(now);
    }
    fn same_target(anchor: Signal, current: Signal) -> bool {
        use Signal::*;
        match (anchor, current) {
            (Feast, Feast) => true,
            (Start(x, y), Start(a, b))
            | (Confirm(x, y), Confirm(a, b))
            | (Skip(x, y), Skip(a, b))
            | (Reward(x, y), Reward(a, b)) => x.abs_diff(a) <= 2 && y.abs_diff(b) <= 2,
            _ => false,
        }
    }
    // A toggle revokes all prior skip evidence, even across a rapid off/on.
    fn set_skip(&mut self, token: Option<u64>) {
        if self.skip_token != token && (self.previous.is_skip() || self.skip_retry.is_some()) {
            self.interrupt();
        }
        self.skip_token = token;
    }
    fn interrupt(&mut self) {
        self.skip_retry = None;
        self.capture_gap();
    }
    // A missing observation cannot confirm a click. Keep only the fixed target
    // and cooldown from a successful skip; require two new matching frames.
    fn capture_gap(&mut self) {
        self.ingredients.interrupt();
        self.previous = Signal::Wait;
        self.repeating = None;
    }
    fn check_ingredients(&mut self, frame: &[u8], now: Instant) -> Result<bool, &'static str> {
        if frame.len() != 1280 * 720 * 4 {
            return Err("食材画面不完整");
        }
        if self.continue_on_ingredient_change {
            return Ok(true);
        }
        self.ingredients.check(frame, now)
    }
    // Recognition can propose a transition just as the user starts dragging.
    // A deferred click must not consume a round, confirmation or deadline.
    fn try_step(
        &mut self,
        frame: &[u8],
        signal: Signal,
        now: Instant,
        click: impl FnOnce(i32, i32) -> Result<bool, &'static str>,
    ) -> Result<Action, &'static str> {
        let before = (self.stage, self.done, self.confirmed, self.deadline);
        let action = self.step(frame, signal, now)?;
        if let Action::Click(x, y) = action {
            if !click(x, y)? {
                (self.stage, self.done, self.confirmed, self.deadline) = before;
                // A manual drag can veto a retry. Do not move the cursor again
                // immediately or turn a deferred first click into a sent one.
                if let Some((_, due)) = &mut self.skip_retry {
                    *due = now + timing::SKIP_RETRY;
                }
                self.previous = Signal::Wait;
                return Ok(Action::Wait);
            }
        }
        Ok(action)
    }
    fn step(&mut self, frame: &[u8], signal: Signal, now: Instant) -> Result<Action, &'static str> {
        if now >= self.deadline {
            return Err("单步等待超时，请检查游戏画面");
        }
        if signal.is_skip() && self.skip_token.is_none() {
            self.interrupt();
            return Ok(Action::Wait);
        }
        // Wait resets consecutive evidence below, but says nothing about a
        // transition. Any different recognized target revokes the old retry.
        if signal != Signal::Wait
            && self
                .skip_retry
                .is_some_and(|(anchor, _)| !Self::same_target(anchor, signal))
        {
            self.skip_retry = None;
        }
        let stable = self.previous == signal
            || (signal.is_skip() && Self::same_target(self.previous, signal));
        self.previous = signal;
        if self
            .repeating
            .is_some_and(|anchor| !Self::same_target(anchor, signal))
        {
            self.repeating = None;
        }
        match signal {
            Signal::Quality | Signal::Confirm(..)
                if !self.confirm_quality || self.stage != Stage::Animation =>
            {
                return Err("遇到高品质食材确认，请手动处理")
            }
            Signal::Quality if stable && !self.confirmed => {
                return Err("未能定位高品质确认按钮，请手动处理")
            }
            Signal::Missing => return Err("食材不足或出现探索按钮"),
            Signal::Conflict => return Err("画面信号冲突，已停止"),
            Signal::Start(..) if matches!(self.stage, Stage::Result | Stage::AfterFeast) => {
                return Err("已返回菜单，未确认领奖")
            }
            _ => (),
        }
        let returning = self.stage == Stage::Return;
        let final_return =
            returning && self.rounds != 0 && self.done.saturating_add(1) == u64::from(self.rounds);
        let start = matches!(signal, Signal::Start(..));
        if !start {
            self.ingredients.interrupt();
        }
        if start
            && !final_return
            && (matches!(self.stage, Stage::Menu | Stage::Return) || self.repeating.is_some())
        {
            match self.check_ingredients(frame, now) {
                Ok(true) => (),
                Ok(false) => return Ok(Action::Wait),
                Err(e) => {
                    if returning && stable && e == "食材区发生变化，请重新核对" {
                        self.done = self.done.saturating_add(1);
                    }
                    return Err(e);
                }
            }
        }
        let ready = self.pace.ready(now);
        if self.repeating.is_some() {
            // Keep the first anchor fixed even as matching jitters slightly.
            // Only the current frame supplies the coordinates for this click.
            let (x, y) = match signal {
                Signal::Start(x, y) => (x, y),
                Signal::Confirm(x, y) | Signal::Skip(x, y) | Signal::Reward(x, y) => (x, y),
                _ => return Ok(Action::Wait),
            };
            return Ok(if ready {
                Action::Click(x, y)
            } else {
                Action::Wait
            });
        }
        // Another action may already be visible inside the previous click's
        // interval. Keep evidence but don't advance the stage until eligible.
        if !ready {
            return Ok(Action::Wait);
        }
        let (x, y) = match signal {
            Signal::Confirm(x, y) if stable && !self.confirmed => {
                self.confirmed = true;
                (x, y)
            }
            Signal::Skip(..) | Signal::Feast if stable => {
                let (x, y) = match signal {
                    Signal::Skip(x, y) => (x, y),
                    _ => (vision::FEAST_X, vision::FEAST_Y),
                };
                match (signal, self.stage) {
                    (Signal::Skip(..), Stage::Animation) => self.stage = Stage::Result,
                    (Signal::Feast, Stage::Animation | Stage::Result) => {
                        self.stage = Stage::AfterFeast
                    }
                    (Signal::Skip(..), Stage::Result) | (Signal::Feast, Stage::AfterFeast)
                        if self.skip_retry.is_some_and(|(anchor, due)| {
                            now >= due && Self::same_target(anchor, signal)
                        }) =>
                    {
                        return Ok(Action::Click(x, y))
                    }
                    _ => return Ok(Action::Wait),
                }
                (x, y)
            }
            Signal::Start(x, y) if stable && matches!(self.stage, Stage::Menu | Stage::Return) => {
                if self.stage == Stage::Return {
                    self.done = self.done.saturating_add(1);
                    if self.rounds != 0 && self.done == u64::from(self.rounds) {
                        return Ok(Action::Complete);
                    }
                }
                self.confirmed = false;
                self.stage = Stage::Animation;
                (x, y)
            }
            Signal::Reward(x, y)
                if stable
                    && matches!(
                        self.stage,
                        Stage::Animation | Stage::Result | Stage::AfterFeast
                    ) =>
            {
                self.stage = Stage::Return;
                (x, y)
            }
            _ => return Ok(Action::Wait),
        };
        self.deadline = now + cook::STEP_TIMEOUT;
        Ok(Action::Click(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use Signal::*;
    const START: Signal = Start(1150, 660);
    const REWARD: Signal = Reward(640, 680);
    const SKIP: Signal = Skip(1218, 49);
    #[test]
    fn deferred_click_revalidates_target_without_advancing_or_counting() {
        let frame = vec![0; 1280 * 720 * 4];
        for (stage, signal) in [
            (Stage::Return, START),
            (Stage::Animation, Confirm(750, 580)),
            (Stage::Animation, SKIP),
            (Stage::Result, REWARD),
        ] {
            let mut session = Session::new(2, true, false);
            session.set_skip(Some(1));
            session.stage = stage;
            assert_eq!(
                session.step(&frame, signal, Instant::now()),
                Ok(Action::Wait)
            );
            let deadline = session.deadline;
            let now = Instant::now() + Duration::from_secs(1);
            assert_eq!(
                session.try_step(&frame, signal, now, |_, _| Ok(false)),
                Ok(Action::Wait)
            );
            assert_eq!(
                (
                    session.stage,
                    session.done,
                    session.confirmed,
                    session.deadline
                ),
                (stage, 0, false, deadline)
            );
            {
                assert_eq!(
                    session.try_step(&frame, signal, now, |_, _| panic!()),
                    Ok(Action::Wait)
                );
            }
            assert!(matches!(
                session.try_step(&frame, signal, now, |_, _| Ok(true)),
                Ok(Action::Click(..))
            ));
        }
    }
    // A simulated successful input after each decision. No desktop or sleeps.
    struct Script {
        session: Session,
        start: Instant,
        ms: u64,
    }
    impl Script {
        fn new(rounds: u16, confirm: bool) -> Self {
            let start = Instant::now();
            Self {
                session: {
                    let mut s = Session::new(rounds, confirm, false);
                    s.set_skip(Some(1));
                    s
                },
                start,
                ms: 0,
            }
        }
        fn at(&mut self, frame: &[u8], signal: Signal, ms: u64) -> Result<Action, &'static str> {
            let now = self.start + Duration::from_millis(ms);
            let action = self.session.step(frame, signal, now)?;
            if matches!(action, Action::Click(..)) {
                self.session.sent(now);
            }
            self.ms = ms;
            Ok(action)
        }
        fn step(&mut self, frame: &[u8], signal: Signal) -> Result<Action, &'static str> {
            self.at(frame, signal, self.ms + 50)
        }
    }
    const PROMPT: Signal = Confirm(753, 588);
    fn burst(frame: &[u8], target: Signal) -> Script {
        let mut script = Script::new(1, true);
        for signal in [START, START, PROMPT, PROMPT, SKIP, SKIP, REWARD, REWARD] {
            let action = script.step(frame, signal).unwrap();
            if target == signal && matches!(action, Action::Click(..)) {
                return script;
            }
        }
        panic!("no first click for {target:?}")
    }
    #[test]
    fn missed_capture_requires_two_new_reward_frames_without_extending_deadline() {
        let frame = vec![0; 1280 * 720 * 4];
        let mut s = burst(&frame, SKIP);
        let deadline = s.session.deadline;
        assert_eq!(s.step(&frame, REWARD), Ok(Action::Wait));
        s.session.interrupt();
        let resumed = s.ms + 160;
        assert_eq!(s.at(&frame, REWARD, resumed), Ok(Action::Wait));
        assert_eq!(s.session.deadline, deadline);
        assert_eq!(s.step(&frame, REWARD), Ok(Action::Click(640, 680)));
        assert_eq!(s.step(&frame, START), Ok(Action::Wait));
        assert_eq!(s.step(&frame, START), Ok(Action::Complete));
    }
    #[test]
    fn cooking_without_skip_waits_for_playback_and_still_claims_rewards() {
        let frame = vec![0; 1280 * 720 * 4];
        let mut s = Script::new(1, true);
        s.session.set_skip(None);
        for signal in [START, START, PROMPT, PROMPT] {
            s.step(&frame, signal).unwrap();
        }
        let deadline = s.session.deadline;
        for signal in [SKIP, SKIP, Wait, Feast, Feast, Feast] {
            assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
        }
        assert_eq!(s.session.stage, Stage::Animation);
        assert_eq!(s.session.deadline, deadline);
        assert_eq!(s.step(&frame, REWARD), Ok(Action::Wait));
        assert_eq!(s.step(&frame, REWARD), Ok(Action::Click(640, 680)));
        assert_eq!(s.step(&frame, START), Ok(Action::Wait));
        assert_eq!(s.step(&frame, START), Ok(Action::Complete));
    }
    #[test]
    fn changing_skip_cancels_repeats_and_pending_feast_evidence() {
        let frame = vec![0; 1280 * 720 * 4];
        let mut s = burst(&frame, SKIP);
        s.session.set_skip(None);
        for signal in [SKIP, Feast, Feast] {
            assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
        }
        s.session.set_skip(Some(2));
        assert_eq!(s.step(&frame, Feast), Ok(Action::Wait));
        s.session.set_skip(Some(3));
        assert_eq!(s.step(&frame, Feast), Ok(Action::Wait));
        assert_eq!(s.step(&frame, Feast), Ok(Action::Click(600, 660)));
        s.session.set_skip(None);
        assert_eq!(s.at(&frame, Feast, s.ms + 650), Ok(Action::Wait));
        s.session.set_skip(Some(4));
        for _ in 0..3 {
            assert_eq!(s.step(&frame, Feast), Ok(Action::Wait));
        }
    }
    #[test]
    fn feast_requires_our_start_and_two_frames_then_real_reward_and_menu() {
        let frame = vec![0; 1280 * 720 * 4];
        let mut menu = Script::new(1, false);
        for _ in 0..3 {
            assert_eq!(menu.step(&frame, Feast), Ok(Action::Wait));
        }
        for target in [START, SKIP] {
            let mut s = burst(&frame, target);
            for signal in [Feast, Wait, Feast] {
                assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            }
            assert_eq!(s.step(&frame, Feast), Ok(Action::Click(600, 660)));
            let t = s.ms;
            let deadline = s.session.deadline;
            assert_eq!(s.at(&frame, Feast, t + 599), Ok(Action::Wait));
            assert_eq!(s.at(&frame, Feast, t + 600), Ok(Action::Click(600, 660)));
            for signal in [Feast, SKIP, Wait, Feast, Feast, REWARD] {
                assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            }
            assert_eq!(s.session.deadline, deadline);
            assert_eq!(s.step(&frame, REWARD), Ok(Action::Click(640, 680)));
            for signal in [Feast, Feast, START] {
                assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            }
            assert_eq!(s.session.done, 0);
            assert_eq!(s.step(&frame, START), Ok(Action::Complete));
            assert_eq!(s.session.done, 1);
        }
    }
    #[test]
    fn feast_interruption_disarms_retry_but_one_miss_allows_reconfirmation() {
        let frame = vec![0; 1280 * 720 * 4];
        for stop in [START, Quality, PROMPT, Conflict, Missing] {
            let mut s = burst(&frame, SKIP);
            let deadline = s.session.deadline;
            assert_eq!(s.step(&frame, Feast), Ok(Action::Wait));
            let now = s.start + Duration::from_millis(s.ms + 1);
            assert_eq!(
                s.session.try_step(&frame, Feast, now, |_, _| Ok(false)),
                Ok(Action::Wait)
            );
            assert_eq!(s.session.stage, Stage::Result);
            assert_eq!(s.session.deadline, deadline);
            assert_eq!(s.step(&frame, Feast), Ok(Action::Wait));
            assert_eq!(s.step(&frame, Feast), Ok(Action::Click(600, 660)));
            if stop == START {
                s.session.interrupt();
            } else {
                assert_eq!(s.step(&frame, Wait), Ok(Action::Wait));
            }
            assert_eq!(s.at(&frame, Feast, s.ms + 700), Ok(Action::Wait));
            assert_eq!(
                s.step(&frame, Feast),
                if stop == START {
                    Ok(Action::Wait)
                } else {
                    Ok(Action::Click(600, 660))
                }
            );
            assert!(s.step(&frame, stop).is_err());
            assert_eq!(s.session.done, 0);
        }
    }
    #[test]
    fn persistent_skip_and_feast_retry_until_reward_or_original_timeout() {
        let frame = vec![0; 1280 * 720 * 4];
        for (signal, x, y) in [(SKIP, 1218, 49), (Feast, 600, 660)] {
            let mut s = burst(&frame, START);
            assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            assert_eq!(s.step(&frame, signal), Ok(Action::Click(x, y)));
            let first = s.ms;
            let deadline = s.session.deadline;
            for i in 1..=74 {
                let due = first + i * 600;
                assert_eq!(s.at(&frame, signal, due - 1), Ok(Action::Wait));
                assert_eq!(s.at(&frame, signal, due), Ok(Action::Click(x, y)));
                assert_eq!(s.session.deadline, deadline);
                assert_eq!(s.session.done, 0);
            }
            assert!(s
                .at(&frame, signal, first + 45000)
                .unwrap_err()
                .contains("超时"));
        }
    }
    #[test]
    fn skip_rechecks_after_one_miss_without_moving_anchor_or_extending_deadline() {
        let frame = vec![0; 1280 * 720 * 4];
        for pause in [Wait, Skip(1221, 49), SKIP] {
            let mut s = burst(&frame, START);
            assert_eq!(s.step(&frame, SKIP), Ok(Action::Wait));
            assert_eq!(s.step(&frame, Skip(1219, 49)), Ok(Action::Click(1219, 49)));
            let t = s.ms;
            let deadline = s.session.deadline;
            assert_eq!(s.at(&frame, pause, t + 570), Ok(Action::Wait));
            assert_eq!(s.at(&frame, SKIP, t + 599), Ok(Action::Wait));
            assert_eq!(s.at(&frame, SKIP, t + 600), Ok(Action::Click(1218, 49)));
            // Still inside the original 1219 ± 2 anchor, even after clicking 1218.
            let edge = Skip(1220, 49);
            assert_eq!(s.at(&frame, edge, t + 1199), Ok(Action::Wait));
            assert_eq!(s.at(&frame, edge, t + 1220), Ok(Action::Click(1220, 49)));
            assert_eq!(s.at(&frame, edge, t + 1800), Ok(Action::Wait));
            assert_eq!(s.at(&frame, edge, t + 1820), Ok(Action::Click(1220, 49)));
            // Drifting beyond the first anchor revokes the retry.
            for _ in 0..3 {
                assert_eq!(s.at(&frame, Skip(1222, 49), s.ms + 650), Ok(Action::Wait));
            }
            assert_eq!(s.step(&frame, REWARD), Ok(Action::Wait));
            assert_eq!(s.session.deadline, deadline);
            assert_eq!(s.step(&frame, REWARD), Ok(Action::Click(640, 680)));
            assert_eq!(s.step(&frame, START), Ok(Action::Wait));
            assert_eq!(s.step(&frame, START), Ok(Action::Complete));
            assert_eq!(s.session.done, 1);
        }
        for signal in [Skip(1221, 49), REWARD] {
            let mut s = burst(&frame, SKIP);
            for v in [signal, Wait, SKIP, SKIP, SKIP] {
                assert_eq!(s.at(&frame, v, s.ms + 650), Ok(Action::Wait));
            }
        }
    }
    #[test]
    fn skip_and_feast_recover_after_waits_or_capture_gaps_only_with_two_fresh_frames() {
        let frame = vec![0; 1280 * 720 * 4];
        for (signal, target) in [
            (SKIP, Action::Click(1218, 49)),
            (Feast, Action::Click(600, 660)),
        ] {
            let mut s = burst(&frame, START);
            assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            assert_eq!(s.step(&frame, signal).unwrap(), target);
            let first = s.ms;
            let deadline = s.session.deadline;
            for delay in [80, 160, 240, 320] {
                assert_eq!(s.at(&frame, Wait, first + delay), Ok(Action::Wait));
            }
            assert_eq!(s.at(&frame, signal, first + 520), Ok(Action::Wait));
            assert_eq!(s.at(&frame, signal, first + 599), Ok(Action::Wait));
            assert_eq!(s.at(&frame, signal, first + 600).unwrap(), target);
            s.session.capture_gap();
            s.session.capture_gap();
            assert_eq!(s.at(&frame, signal, first + 1300), Ok(Action::Wait));
            s.session.capture_gap();
            assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            assert_eq!(s.step(&frame, signal).unwrap(), target);
            for delay in [2000, 2650, 3300] {
                assert_eq!(s.at(&frame, Wait, first + delay), Ok(Action::Wait));
            }
            assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            assert_eq!(s.step(&frame, signal).unwrap(), target);
            assert_eq!(s.session.deadline, deadline);
            assert_eq!(s.session.done, 0);
            assert_eq!(s.at(&frame, Wait, first + 44800), Ok(Action::Wait));
            assert_eq!(s.at(&frame, signal, first + 44920), Ok(Action::Wait));
            assert!(s
                .at(&frame, signal, first + 45000)
                .unwrap_err()
                .contains("超时"));
        }
    }
    #[test]
    fn deferred_skip_retry_waits_again_and_does_not_follow_a_new_target() {
        let frame = vec![0; 1280 * 720 * 4];
        for (signal, moved) in [(SKIP, Skip(1221, 49)), (Feast, SKIP)] {
            let mut s = burst(&frame, START);
            assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
            let target = s.step(&frame, signal).unwrap();
            assert!(matches!(target, Action::Click(..)));
            let deadline = s.session.deadline;
            let denied = s.ms + 600;
            assert_eq!(
                s.session.try_step(
                    &frame,
                    signal,
                    s.start + Duration::from_millis(denied),
                    |_, _| Ok(false)
                ),
                Ok(Action::Wait)
            );
            assert_eq!(s.session.previous, Wait);
            assert_eq!(s.at(&frame, signal, denied + 500), Ok(Action::Wait));
            assert_eq!(s.at(&frame, signal, denied + 599), Ok(Action::Wait));
            assert_eq!(s.at(&frame, signal, denied + 600).unwrap(), target);
            for v in [Wait, Wait, moved, Wait, signal, signal, signal] {
                assert_eq!(s.at(&frame, v, s.ms + 650), Ok(Action::Wait));
            }
            assert_eq!(s.session.deadline, deadline);
            assert_eq!(s.session.done, 0);
        }
    }
    #[test]
    fn lost_frames_do_not_rearm_skip_after_revocation() {
        let frame = vec![0; 1280 * 720 * 4];
        for signal in [SKIP, Feast] {
            for toggle in [false, true] {
                let mut s = burst(&frame, START);
                assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
                assert!(matches!(s.step(&frame, signal), Ok(Action::Click(..))));
                s.session.capture_gap();
                if toggle {
                    s.session.set_skip(Some(2));
                } else {
                    s.session.interrupt();
                }
                s.session.capture_gap();
                for v in [Wait, Wait, signal, signal, signal] {
                    assert_eq!(s.at(&frame, v, s.ms + 650), Ok(Action::Wait));
                }
                assert!(s.step(&frame, Conflict).is_err());
            }
        }
    }
    #[test]
    #[ignore = "local only: one normalized 1280x720 BGRA feast frame on stdin"]
    fn replay_feast_retry_stdin() {
        use std::io::Read;
        let mut frame = vec![0; 1280 * 720 * 4];
        std::io::stdin().lock().read_exact(&mut frame).unwrap();
        let mut s = burst(&frame, SKIP);
        let feast = || {
            let signal = vision::detect(&frame);
            assert_eq!(signal, Feast);
            signal
        };
        assert_eq!(s.step(&frame, feast()), Ok(Action::Wait));
        assert_eq!(s.step(&frame, feast()), Ok(Action::Click(600, 660)));
        let deadline = s.session.deadline;
        let first = s.ms;
        for _ in 0..4 {
            s.session.capture_gap();
            assert_eq!(s.step(&frame, Wait), Ok(Action::Wait));
        }
        assert_eq!(s.at(&frame, feast(), first + 700), Ok(Action::Wait));
        assert_eq!(s.step(&frame, feast()), Ok(Action::Click(600, 660)));
        assert_eq!(s.session.deadline, deadline);
        assert_eq!(s.step(&frame, REWARD), Ok(Action::Wait));
        assert_eq!(s.step(&frame, REWARD), Ok(Action::Click(640, 680)));
        assert_eq!(s.step(&frame, START), Ok(Action::Wait));
        assert_eq!(s.step(&frame, START), Ok(Action::Complete));
        assert_eq!(s.session.done, 1);
    }
    #[test]
    fn cadence_never_extends_the_step_deadline_or_advances_a_round() {
        let frame = vec![0; 1280 * 720 * 4];
        for target in [START, PROMPT, REWARD] {
            let mut s = burst(&frame, target);
            let first = s.ms;
            let phase = s.session.stage;
            let deadline = s.session.deadline;
            for (elapsed, should_click) in [
                (49, false),
                (50, true),
                (291, true),
                (292, false),
                (341, true),
                (44999, true),
            ] {
                let action = s.at(&frame, target, first + elapsed).unwrap();
                assert_eq!(matches!(action, Action::Click(..)), should_click);
                assert_eq!(s.session.stage, phase);
                assert_eq!(s.session.deadline, deadline);
                assert_eq!(s.session.done, 0);
            }
            assert!(s
                .at(&frame, target, first + 45000)
                .unwrap_err()
                .contains("超时"));
        }
    }
    #[test]
    fn repeats_follow_fresh_centres_but_never_walk_the_anchor() {
        let frame = vec![0; 1280 * 720 * 4];
        let buttons: [fn(i32, i32) -> Signal; 3] = [Start, Confirm, Reward];
        for (button, (x, y)) in buttons
            .into_iter()
            .zip([(1150, 660), (753, 588), (640, 680)])
        {
            let target = button(x, y);
            for other in buttons {
                assert_eq!(
                    Session::same_target(target, other(x, y)),
                    other(x, y) == target
                );
            }
            for direction in [-1, 1] {
                let mut s = burst(&frame, target);
                for delta in [1, 2] {
                    let (a, b) = (x + delta * direction, y - delta * direction);
                    assert_eq!(s.step(&frame, button(a, b)), Ok(Action::Click(a, b)));
                    assert_eq!(s.session.repeating, Some(target));
                }
                assert!(!Session::same_target(target, button(x, y + direction * 3)));
                assert_eq!(
                    s.step(&frame, button(x + direction * 3, y)),
                    Ok(Action::Wait)
                );
                assert_eq!(s.step(&frame, target), Ok(Action::Wait));
            }
        }
    }
    #[test]
    fn interrupted_or_displaced_target_never_rearms_in_the_same_step() {
        let frame = vec![0; 1280 * 720 * 4];
        for (target, moved) in [
            (START, Start(1153, 660)),
            (PROMPT, Confirm(756, 588)),
            (SKIP, Skip(1221, 49)),
            (REWARD, Reward(643, 680)),
        ] {
            for break_signal in [None, Some(Wait), Some(moved)] {
                let mut s = burst(&frame, target);
                if let Some(signal) = break_signal {
                    assert_eq!(s.step(&frame, signal), Ok(Action::Wait));
                } else {
                    s.session.interrupt();
                }
                for _ in 0..3 {
                    assert_eq!(s.step(&frame, target), Ok(Action::Wait));
                }
            }
            for bad in [Conflict, Missing] {
                assert!(burst(&frame, target).step(&frame, bad).is_err());
            }
        }
        let mut s = burst(&frame, PROMPT);
        for next in [Quality, PROMPT, PROMPT, START, START] {
            assert_eq!(s.step(&frame, next), Ok(Action::Wait));
        }
    }
    #[test]
    fn earliest_transition_requires_new_pixels_after_cadence_and_rechecks_ingredients() {
        let mut frame = vec![0; 1280 * 720 * 4];
        let mut s = burst(&frame, START);
        let t = s.ms;
        assert_eq!(s.at(&frame, SKIP, t + 10), Ok(Action::Wait));
        assert_eq!(s.session.stage, Stage::Animation);
        assert_eq!(s.at(&frame, Wait, t + 50), Ok(Action::Wait));
        assert_eq!(s.at(&frame, START, t + 100), Ok(Action::Wait));
        assert_eq!(s.at(&frame, SKIP, t + 105), Ok(Action::Wait));
        assert_eq!(s.at(&frame, SKIP, t + 110), Ok(Action::Click(1218, 49)));
        assert_eq!(s.at(&frame, REWARD, t + 120), Ok(Action::Wait));
        assert_eq!(s.at(&frame, REWARD, t + 140), Ok(Action::Wait));
        assert_eq!(s.at(&frame, REWARD, t + 160), Ok(Action::Click(640, 680)));
        let mut s = burst(&frame, START);
        frame[155 * 1280 * 4..210 * 1280 * 4].fill(255);
        for _ in 0..4 {
            assert_eq!(s.step(&frame, START), Ok(Action::Wait));
        }
        assert!(s.step(&frame, START).unwrap_err().contains("食材区"));
    }
    #[test]
    fn two_rounds_count_only_returned_menus_even_with_repeats() {
        let mut session = Script::new(2, false);
        let frame = vec![0; 1280 * 720 * 4];
        let mut actions = Vec::new();
        for signal in [
            SKIP, REWARD, REWARD, START, Wait, START, START, START, SKIP, SKIP, REWARD, REWARD,
            REWARD, START, START, START, REWARD, REWARD, START, START,
        ] {
            let action = session.step(&frame, signal).unwrap();
            if action != Action::Wait {
                actions.push(action)
            }
        }
        assert_eq!(session.session.done, 2);
        assert_eq!(
            actions,
            [
                Action::Click(1150, 660),
                Action::Click(1150, 660),
                Action::Click(1218, 49),
                Action::Click(640, 680),
                Action::Click(640, 680),
                Action::Click(1150, 660),
                Action::Click(1150, 660),
                Action::Click(640, 680),
                Action::Complete
            ]
        );
    }
    #[test]
    fn stops_on_popup_timeout_or_ingredient_change() {
        let mut session = Script::new(2, false);
        let mut frame = vec![0; 1280 * 720 * 4];
        for signal in [Quality, Missing, Conflict] {
            assert!(Script::new(1, false).step(&frame, signal).is_err());
        }
        for signal in [START, START, REWARD, REWARD, START] {
            session.step(&frame, signal).unwrap();
        }
        for row in frame.chunks_exact_mut(1280 * 4).skip(170).take(60) {
            row[1150 * 4..1200 * 4].fill(255)
        }
        for _ in 0..4 {
            assert_eq!(session.step(&frame, START), Ok(Action::Wait));
            assert_eq!(session.session.done, 0);
        }
        assert!(session.step(&frame, START).unwrap_err().contains("食材区"));
        assert_eq!(session.session.done, 1);
        session.session.deadline = session.start;
        assert!(session.step(&frame, START).is_err());
    }
    #[test]
    fn restored_preferences_never_start_a_job_or_change_hotkey_availability() {
        for available in [true, false] {
            let control = Control::new(available);
            let mut ready = Persistence::default();
            ready.settings_ready = true;
            control.restore(
                ready,
                Some(Cooking {
                    rounds: 0,
                    confirm_quality: true,
                    continue_on_ingredient_change: true,
                }),
            );
            let job = control.0.lock().unwrap();
            let json = serde_json::to_value(&job.status).unwrap();
            assert_eq!(json["rounds"], 0);
            assert_eq!(json["confirmQuality"], true);
            assert_eq!(json["continueOnIngredientChange"], true);
            assert_eq!(json["settingsReady"], true);
            assert_eq!(json["ready"], available);
            assert_eq!(json["phase"], "idle");
            assert_eq!(json["done"], 0);
            assert!(job.finished.is_none());
        }
    }
    #[test]
    fn ingredient_change_only_bypasses_panel_differences() {
        let frame = vec![0; 1280 * 720 * 4];
        let mut changed = frame.clone();
        changed[155 * 1280 * 4..210 * 1280 * 4].fill(255);
        for confirm in [false, true] {
            let mut s = Script::new(2, confirm);
            s.session = Session::new(2, confirm, true);
            assert_eq!(s.step(&frame, START), Ok(Action::Wait));
            assert_eq!(s.step(&frame, START), Ok(Action::Click(1150, 660)));
            assert_eq!(s.step(&changed, START), Ok(Action::Click(1150, 660)));
            for signal in [REWARD, REWARD, START] {
                s.step(&changed, signal).unwrap();
            }
            assert_eq!(s.step(&changed, START), Ok(Action::Click(1150, 660)));
            assert_eq!(s.session.done, 1);
            if confirm {
                assert_eq!(s.step(&changed, PROMPT), Ok(Action::Wait));
                assert_eq!(s.step(&changed, PROMPT), Ok(Action::Click(753, 588)));
            } else {
                assert!(s.step(&changed, PROMPT).unwrap_err().contains("高品质"));
            }
        }
        for signal in [Missing, Conflict, Quality] {
            let mut s = Session::new(1, false, true);
            assert!(s.step(&frame, signal, Instant::now()).is_err());
        }
        let mut s = Session::new(1, false, true);
        s.previous = START;
        assert_eq!(s.step(&[], START, Instant::now()), Err("食材画面不完整"));
        s.repeating = Some(START);
        assert_eq!(s.step(&[], START, Instant::now()), Err("食材画面不完整"));
    }
    #[test]
    fn ingredient_setting_is_opt_in_and_locked_while_running() {
        let mut job = Job::default();
        job.status.ready = true;
        assert!(!job.status.continue_on_ingredient_change);
        let status = job.configure(2, false, Some(true)).unwrap();
        assert!(status.continue_on_ingredient_change && !status.confirm_quality);
        assert_eq!(job.begin(), Some((2, false, true)));
        assert!(job.configure(1, true, Some(false)).is_err());
        job.status.phase = Phase::Finished;
        assert_eq!(job.begin(), Some((2, false, true)));
        job.status.phase = Phase::Finished;
        let legacy = job.configure(3, true, None).unwrap();
        assert!(!legacy.continue_on_ingredient_change && legacy.confirm_quality);
        assert_eq!(job.begin(), Some((3, true, false)));
    }
    #[test]
    fn second_alt_c_cancels_only_the_active_job_without_exiting() {
        let control = Control::new(true);
        assert!(!control.stop_if_running(|| panic!()));
        assert!(control.0.lock().unwrap().begin().is_some());
        let mut stopped = false;
        assert!(control.stop_if_running(|| stopped = true));
        assert!(stopped);
        control.0.lock().unwrap().status.phase = Phase::Finished;
        assert!(!control.stop_if_running(|| panic!()));
        assert!(control.0.lock().unwrap().begin().is_some());
    }
    #[test]
    fn cooking_shortcut_registration_gates_cooking_and_repeated_presses() {
        for ready in [false, true] {
            let control = Control::new(ready);
            let mut job = control.0.lock().unwrap();
            assert_eq!(job.configure(2, false, None).unwrap().ready, ready);
            assert_eq!(job.begin().is_some(), ready);
            assert!(job.begin().is_none());
        }
    }
    #[test]
    fn no_overlapping_or_unbounded_jobs() {
        let mut job = Job::default();
        assert!(job.begin().is_none());
        job.status.ready = true;
        assert_eq!(job.status.rounds, 1);
        assert!(!job.status.confirm_quality);
        assert!(job.configure(0, true, None).unwrap().confirm_quality);
        for rounds in [1000, u16::MAX] {
            assert!(job.configure(rounds, false, None).is_err())
        }
        for rounds in [1, 5, 6, 255, 256, 999] {
            assert_eq!(job.configure(rounds, false, None).unwrap().rounds, rounds);
        }
        assert_eq!(job.begin(), Some((999, false, false)));
        assert!(job.begin().is_none());
        assert!(job.configure(1, true, None).is_err());
        job.status.phase = Phase::Finished;
        job.finished = Some(Instant::now());
        assert!(job.begin().is_none());
    }

    #[test]
    fn quality_requires_opt_in_own_start_and_two_frames_before_repeating() {
        let frame = vec![0; 1280 * 720 * 4];
        let prompt = Confirm(753, 588);
        assert!(Script::new(0, true).step(&frame, prompt).is_err());
        let mut off = Script::new(1, false);
        for signal in [START, START] {
            off.step(&frame, signal).unwrap();
        }
        assert!(off.step(&frame, prompt).is_err());
        let mut on = Script::new(0, true);
        for _ in 0..2 {
            for signal in [START, START] {
                on.step(&frame, signal).unwrap();
            }
            assert_eq!(on.step(&frame, prompt), Ok(Action::Wait));
            assert_eq!(on.step(&frame, prompt), Ok(Action::Click(753, 588)));
            assert_eq!(on.step(&frame, prompt), Ok(Action::Click(753, 588)));
            for signal in [SKIP, REWARD, REWARD] {
                on.step(&frame, signal).unwrap();
            }
        }
        assert!(on.step(&frame, Missing).is_err());
    }
    #[test]
    fn unlimited_survives_old_counter_boundary() {
        let frame = vec![0; 1280 * 720 * 4];
        let mut s = Script::new(0, false);
        s.session.done = 255;
        for signal in [START, START, REWARD, REWARD, START] {
            s.step(&frame, signal).unwrap();
        }
        assert_eq!(s.step(&frame, START), Ok(Action::Click(1150, 660)));
        assert_eq!(s.session.done, 256);
    }
}
