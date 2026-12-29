//! Foreground Alt+B is the only entry point that may start a purchase.
mod masks;
mod session;
#[cfg(test)]
mod tests;
mod trace;
mod vision;

use crate::{
    codex::win::{self, island::Task},
    cooking::{self, desktop::Game},
    diagnostics::{Feature, ShopRun},
    experience,
    timing::{self, buy},
};
use session::{Action, Session};
use std::{
    cell::{Cell, RefCell},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::Instant,
};
use tauri::{AppHandle, Emitter, Manager, State};
use trace::Trace;
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
pub struct Config {
    meat: bool,
    egg: bool,
    milk: bool,
    count: u32,
}
impl Config {
    fn selected(self) -> [bool; 3] {
        [self.meat, self.egg, self.milk]
    }
}
#[derive(Clone, serde::Serialize)]
pub struct Status {
    ready: bool,
    running: bool,
    config: Config,
    message: String,
}
struct Job {
    status: Status,
    configured: bool,
    finished: Option<Instant>,
}
pub struct Control(Mutex<Job>);
impl Control {
    pub fn new(ready: bool) -> Self {
        Self(Mutex::new(Job {
            status: Status {
                ready,
                running: false,
                config: Config {
                    meat: true,
                    egg: false,
                    milk: false,
                    count: 1,
                },
                message: String::new(),
            },
            configured: false,
            finished: None,
        }))
    }
}
#[tauri::command]
pub fn shop_buy_status(state: State<'_, Control>) -> Status {
    state.0.lock().unwrap().status.clone()
}
#[tauri::command]
pub fn shop_buy_configure(
    state: State<'_, Control>,
    config: Config,
) -> Result<Status, &'static str> {
    let mut job = state.0.lock().unwrap();
    if job.status.running {
        return Err("购买中无法修改设置");
    }
    job.configured = false;
    if config.count > 999999 {
        return Err("请输入 0 至 999999 的整数");
    }
    if !config.selected().contains(&true) {
        return Err("请至少选择一种商品");
    }
    job.status.config = config;
    job.configured = true;
    job.status.message.clear();
    Ok(job.status.clone())
}
static STOP: AtomicBool = AtomicBool::new(true);
thread_local! {
    static EXITING:Cell<bool>=const{Cell::new(false)};
    static WORKER:RefCell<Option<thread::JoinHandle<()>>>=const{RefCell::new(None)};
}
fn check() -> Result<(), &'static str> {
    if STOP.load(Ordering::Acquire) {
        Err("已手动停止")
    } else {
        Ok(())
    }
}
pub fn stop_running(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<Control>() else {
        return false;
    };
    let job = state.0.lock().unwrap();
    if !job.status.running {
        return false;
    }
    STOP.store(true, Ordering::Release);
    true
}
pub fn interrupt() {
    EXITING.set(true);
    STOP.store(true, Ordering::Release);
}
pub fn join() {
    if let Some(worker) = WORKER.take() {
        let _ = win::capture_watch::finish_worker(worker, "wgc_shop");
    }
}
pub fn request_start(app: &AppHandle, id: usize, pid: u32) {
    let handle = app.clone();
    let log = ShopRun::new();
    if app
        .run_on_main_thread(move || start(handle, id, pid, log))
        .is_err()
    {
        log.reject("dispatch_failed");
    }
}
fn start(app: AppHandle, id: usize, pid: u32, log: ShopRun<'static>) {
    if EXITING.get() {
        return log.reject("exiting");
    }
    if unsafe { win::foreground_game() } != Some((id as HWND, pid)) {
        log.reject("focus_lost");
        return;
    }
    let state = app.state::<Control>();
    let status = {
        let mut job = state.0.lock().unwrap();
        if job.status.running {
            return log.reject("already_running");
        }
        if !job.status.ready {
            return log.reject("shortcut_unavailable");
        }
        if job
            .finished
            .is_some_and(|t| t.elapsed() < timing::START_DEBOUNCE)
        {
            return log.reject("debounce");
        }
        if !job.configured {
            drop(job);
            log.reject("not_configured");
            win::island::Notice::Shop.notify("请先在工具页设置自动购买", buy::START_NOTICE_MS);
            return;
        }
        if app.state::<cooking::Control>().input_fault() {
            drop(job);
            log.reject("input_disabled");
            win::island::Notice::Shop.notify("自动输入已停用，请重启工具箱", buy::START_NOTICE_MS);
            return;
        }
        if !experience::pause_for_cooking(&app) {
            drop(job);
            log.reject("busy");
            win::island::Notice::Shop
                .notify("其他自动操作正在运行，请稍后重试", buy::START_NOTICE_MS);
            return;
        }
        STOP.store(false, Ordering::Release);
        job.status.running = true;
        job.status.message = "正在核对杂货小物与余额".into();
        job.status.clone()
    };
    let _ = app.emit("shop-buy-status", &status);
    let anchor = win::notice_anchor();
    let hidden = win::hide_for_cooking(&app);
    let handle = app.clone();
    let worker = thread::Builder::new()
        .name("shop-buy".into())
        .spawn(move || {
            let mut session = Session::new(status.config.selected(), status.config.count);
            let mut trace = Trace::new(log);
            let result = {
                let _status = Task::Shop.begin();
                let (step, detail) = session.progress();
                Task::Shop.update(step, detail);
                run(&handle, id, pid, &mut session, &mut trace)
            };
            trace.finish(result);
            let [meat, egg, milk] = session.done;
            let message = format!(
                "{}\n已核对  肉 {meat}  蛋 {egg}  奶 {milk}",
                win::explain(result.err().unwrap_or("购买完成"))
            );
            let ui = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                if !EXITING.get() {
                    finish(&ui, anchor, hidden, message)
                }
            });
        });
    match worker {
        Ok(task) => {
            WORKER.replace(Some(task));
        }
        Err(_) => {
            log.reject("spawn_failed");
            finish(&app, anchor, hidden, "无法启动购买任务".into())
        }
    }
}
fn finish(app: &AppHandle, anchor: win::NoticeAnchor, hidden: bool, message: String) {
    STOP.store(true, Ordering::Release);
    let status = {
        let state = app.state::<Control>();
        let mut job = state.0.lock().unwrap();
        job.status.running = false;
        job.status.message = message;
        job.finished = Some(Instant::now());
        job.status.clone()
    };
    if hidden {
        win::restore_after_cooking(app)
    }
    if app.state::<cooking::Control>().input_fault() {
        experience::shutdown(app)
    } else {
        experience::resume_after_cooking(app)
    }
    let _ = app.emit("shop-buy-status", &status);
    win::island::Notice::Shop.show(anchor, &status.message, buy::FINISH_NOTICE_MS);
}
fn run(
    app: &AppHandle,
    id: usize,
    pid: u32,
    session: &mut Session,
    trace: &mut Trace<'_>,
) -> Result<(), &'static str> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_B, VK_MENU};
    let started = Instant::now();
    while [VK_MENU, VK_B]
        .into_iter()
        .any(|key| unsafe { GetAsyncKeyState(key as i32) } < 0)
    {
        check()?;
        if unsafe { GetForegroundWindow() } as usize != id {
            return Err("游戏已失焦");
        }
        if started.elapsed() > timing::SHORTCUT_TIMEOUT {
            return Err("请松开 Alt+B 后重试");
        }
        thread::sleep(timing::SHORTCUT_POLL);
    }
    trace.begin(session);
    if !win::capture_watch::flush_compositor() {
        return Err("无法确认游戏画面");
    }
    let control = app.state::<cooking::Control>();
    let game = Game::bind(id, pid, check)?;
    let mut source = game.shop_source()?;
    let mut after = Instant::now();

    let mut deadline = after + buy::STEP_TIMEOUT;
    let mut seq = 0;
    loop {
        check()?;
        if unsafe { GetForegroundWindow() } as usize != id {
            return Err("游戏已失焦");
        }
        if Instant::now() >= deadline {
            return Err(session.timeout());
        }
        game.check()?;
        let Some(frame) = source.next()? else {
            trace.wait("no_frame");
            session.reset();
            thread::sleep(buy::RETRY_INTERVAL);
            continue;
        };
        game.check()?;
        let now = Instant::now();
        if frame.seq <= seq
            || frame.captured <= after
            || frame.captured > now
            || now.duration_since(frame.captured) > buy::MAX_FRAME_AGE
        {
            trace.wait("stale_frame");
            session.reset();
            thread::sleep(buy::RETRY_INTERVAL);
            continue;
        }
        if frame.captured.duration_since(after) > buy::MAX_FRAME_GAP {
            session.reset()
        }
        seq = frame.seq;
        after = frame.captured;
        match trace.observe_frame(session, frame.bgra, frame.captured)? {
            Action::Wait => (),
            Action::Complete => return Ok(()),
            Action::ClearHover(x, y) => {
                let moved = game.clear_shop_hover(x, y, frame.captured, deadline)?;
                trace.hover_result(moved);
                session.reset();
                after = Instant::now();
            }
            Action::Click(x, y) => {
                let feature = session.opening_dialog().then_some(Feature::ShopItem);
                if !game.click(&control, x, y, frame.captured, deadline, feature, || {
                    check().is_ok()
                })? {
                    check()?;
                    return Err("点击已取消，请松开按键并保持光标稳定");
                }
                after = Instant::now();
                session.click_sent((x, y), after, &mut deadline);
                trace.accepted(session);
                let status = {
                    let state = app.state::<Control>();
                    let mut job = state.0.lock().unwrap();
                    if job.status.message == session.message() {
                        None
                    } else {
                        job.status.message = session.message().into();
                        Some(job.status.clone())
                    }
                };
                if let Some(status) = status {
                    let _ = app.emit("shop-buy-status", status);
                }
                let (step, detail) = session.progress();
                Task::Shop.update(step, detail);
            }
        }
        thread::sleep(session.sample_interval());
    }
}
