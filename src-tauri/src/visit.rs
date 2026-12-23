//! One explicit click on a market code authorizes one visit. The webview
//! supplies only the copied value. All five click positions come from frames.
mod vision;

pub(crate) fn multiplayer_icon(bgra: &[u8]) -> Option<(i32, i32)> {
    vision::locate(bgra, 1280, 720, 0)
}

use crate::{
    codex::win::{
        self,
        island::{self, Notice, Task},
    },
    cooking::{self, desktop::Game},
    diagnostics::{self as diag, Feature},
    experience,
    timing::{self, visit as pace},
};
use std::{
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    thread,
    time::Instant,
};
use tauri::{AppHandle, Manager, WebviewWindow};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    Graphics::Dwm::DwmFlush,
    System::{
        DataExchange::*,
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    },
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

type Outcome<T = ()> = Result<T, &'static str>;
static EXIT: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
const CHANGED: &str = "剪贴板已变化，拜访已停止";
const STAGES: [(&str, &str); 5] = [
    ("打开联机面板", "未找到联机图标或星空码按钮，请核对游戏画面"),
    ("打开星空码", "未找到联机面板的星空码按钮"),
    ("选中第一格", "请确认使用星空码页面已打开，且输入框为空"),
    ("粘贴星空码", "未确认空白输入框和粘贴按钮"),
    ("前往拜访", "未找到可用的「前往拜访」按钮"),
];

// During shutdown, wait only for a currently held modifier, never for capture.
static ICON_INPUT: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub(crate) fn interrupt() {
    EXIT.store(true, SeqCst);
    drop(ICON_INPUT.lock().unwrap_or_else(|e| e.into_inner()));
}
pub(crate) fn running() -> bool {
    ACTIVE.load(SeqCst)
}
fn check() -> Outcome {
    if EXIT.load(SeqCst) || unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } != 0 {
        return Err("已停止拜访");
    }
    Ok(())
}
fn valid(code: &str) -> bool {
    code.len() == 8 && code.bytes().all(|c| c.is_ascii_alphanumeric())
}

// Only compare the eight expected UTF-16 units and their terminator. Never
// retain clipboard contents, and reject changes after the comparison.
fn copied(code: &str) -> Outcome<u32> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return Err("无法核对剪贴板，请重新点击星空码");
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let seq = GetClipboardSequenceNumber();
        let matches = if !handle.is_null() && GlobalSize(handle) >= 18 {
            let text = GlobalLock(handle).cast::<u16>();
            if text.is_null() {
                false
            } else {
                let same = std::slice::from_raw_parts(text, 9)
                    .iter()
                    .copied()
                    .eq(code.encode_utf16().chain([0]));
                GlobalUnlock(handle);
                same
            }
        } else {
            false
        };
        CloseClipboard();
        if !matches || seq == 0 {
            return Err(CHANGED);
        }
        Ok(seq)
    }
}

fn target() -> Outcome<(HWND, u32)> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
        if island::game_screen(hwnd).is_some() {
            let games = &mut *(data as *mut Vec<HWND>);
            games.push(hwnd);
            return (games.len() < 2) as i32;
        }
        1
    }
    unsafe {
        let mut games: Vec<HWND> = Vec::new();
        let ok = EnumWindows(Some(collect), (&mut games as *mut Vec<HWND>) as LPARAM);
        if games.len() > 1 {
            return Err("检测到多个游戏窗口，无法确定拜访目标");
        }
        let mut pid = 0;
        if ok == 0
            || games.is_empty()
            || GetWindowThreadProcessId(games[0], &mut pid) == 0
            || island::game_screen(games[0]).is_none()
        {
            return Err("未找到可见的游戏窗口，请先打开游戏主界面");
        }
        Ok((games[0], pid))
    }
}

struct Lease<'a>(&'a AppHandle);
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        ACTIVE.store(false, SeqCst);
        if self.0.state::<cooking::Control>().input_fault() {
            experience::shutdown(self.0);
        } else {
            experience::resume_after_cooking(self.0);
        }
    }
}

#[tauri::command]
pub async fn visit_planet(window: WebviewWindow, code: String) -> Outcome {
    if window.label() != "main" || !valid(&code) {
        return Err("自动拜访需要 8 位字母或数字");
    }
    let panel = window.hwnd().map_err(|_| "工具箱窗口不可用")?.0 as usize;
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut trace = Progress::new();
        let result = (|| {
            trace.log("request", None);
            if EXIT.load(SeqCst) || running() {
                return Err("暂时无法开始新的拜访");
            }
            if app.state::<cooking::Control>().input_fault() {
                return Err("自动输入已停用，请重启工具箱");
            }
            if !experience::pause_for_cooking(&app) {
                return Err("其他自动操作正在运行，请稍后重试");
            }
            let _lease = Lease(&app);
            ACTIVE.store(true, SeqCst);
            // Ignore a past tap before this visit. During the visit, also heed a
            // short press reported between two observations, even if released.
            if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } < 0 {
                return Err("已停止拜访");
            }
            let seq = copied(&code)?;
            let (hwnd, pid) = target()?;
            check()?;
            unsafe {
                if GetForegroundWindow() as usize != panel || SetForegroundWindow(hwnd) == 0 {
                    return Err("无法切换到游戏，请重新点击星空码");
                }
            }
            trace.activated = true;
            trace.log("activate", None);
            run(&app, panel, hwnd, pid, seq, &mut trace)
        })();
        trace.log(
            if result.is_ok() { "complete" } else { "stop" },
            result.err(),
        );
        if trace.activated {
            let message = match result {
                Ok(()) => "已点击前往拜访".to_owned(),
                Err(e) => format!("{} · {}", trace.stage(), win::explain(e)),
            };
            let _ = app.run_on_main_thread(move || Notice::Visit.notify(&message, pace::NOTICE_MS));
        }
        result
    })
    .await
    .map_err(|_| "无法执行自动拜访")?
}

// Keep stage timeouts distinct from a rejected click or a manual stop.
fn stop_code(reason: &'static str) -> &'static str {
    match reason {
        "已停止拜访" => "manual_stop",
        CHANGED => "clipboard_changed",
        "等待工具箱收起或游戏前台就绪超时" => "timeout_focus",
        "游戏未保持前台，已停止拜访"
        | win::FOREGROUND
        | "游戏已失焦或窗口已切换，请切回游戏后重试" => "focus_lost",
        win::OBSCURED => "window_blocked",
        "系统未接受点击，请检查游戏与工具箱的运行权限" => "input_failed",
        "其他自动操作正在运行，请稍后重试" | "暂时无法开始新的拜访" => {
            "busy"
        }
        _ if reason == STAGES[0].1 => "timeout_entry",
        _ if reason == STAGES[1].1 => "timeout_button",
        _ if reason == STAGES[2].1 => "timeout_slots",
        _ if reason == STAGES[3].1 => "timeout_paste",
        _ if reason == STAGES[4].1 => "timeout_visit_button",
        // Other native failures are fixed static diagnostics with no user data.
        _ => reason,
    }
}

struct Progress {
    run_id: u64,
    started: Instant,
    activated: bool,
    step: usize,
    frames: usize,
    hits: usize,
}
impl Progress {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            run_id: NEXT.fetch_add(1, SeqCst),
            started: Instant::now(),
            activated: false,
            step: 0,
            frames: 0,
            hits: 0,
        }
    }
    fn stage(&self) -> &'static str {
        if self.step == 0 {
            "切换游戏"
        } else {
            STAGES[self.step - 1].0
        }
    }
    fn log(&self, event: &'static str, reason: Option<&'static str>) {
        diag::visit_event(
            self.run_id,
            self.step,
            event,
            self.frames,
            self.hits,
            self.started.elapsed(),
            reason.map(stop_code),
        );
    }
    fn begin(&mut self, index: usize) {
        self.step = index + 1;
        self.frames = 0;
        self.hits = 0;
        self.log("search", None);
    }
}

// A later observation must be a fresh, distinct capture of a stationary button.
#[derive(Default)]
struct Evidence(Option<(Instant, i32, i32)>);
impl Evidence {
    fn observe(&mut self, at: Instant, point: Option<(i32, i32)>) -> Option<(i32, i32)> {
        let previous = self.0.take();
        let (x, y) = point?;
        self.0 = Some((at, x, y));
        let (prev, px, py) = previous?;
        (at > prev && at - prev <= pace::GAP && px.abs_diff(x) <= 2 && py.abs_diff(y) <= 2)
            .then_some((x, y))
    }
}

// During handoff Windows may briefly report the old foreground window or
// none at all. Once the game has taken focus, never reacquire it automatically.
#[derive(Default)]
struct Handoff {
    focused: bool,
    stable: Option<Instant>,
}
impl Handoff {
    fn ready(&mut self, now: Instant, game: bool, pending: bool, visible: bool) -> Outcome<bool> {
        if !game {
            if self.focused || !pending {
                return Err("游戏未保持前台，已停止拜访");
            }
            return Ok(false);
        }
        self.focused = true;
        if visible {
            self.stable = None;
            return Ok(false);
        }
        Ok(now.duration_since(*self.stable.get_or_insert(now)) >= pace::READY)
    }
}

fn run(
    app: &AppHandle,
    panel: usize,
    hwnd: HWND,
    pid: u32,
    seq: u32,
    trace: &mut Progress,
) -> Outcome {
    let _task = Task::Visit.begin();
    Task::Visit.update("等待游戏前台稳定".into(), "Esc 停止".into());
    let until = Instant::now() + pace::FOCUS;
    let mut handoff = Handoff::default();
    loop {
        check()?;
        if unsafe { GetClipboardSequenceNumber() } != seq {
            return Err(CHANGED);
        }
        let fg = unsafe { GetForegroundWindow() };
        let now = Instant::now();
        if now >= until {
            return Err("等待工具箱收起或游戏前台就绪超时");
        }
        if handoff.ready(
            now,
            fg == hwnd,
            fg.is_null() || fg as usize == panel,
            crate::PANEL_VISIBLE.load(SeqCst),
        )? {
            break;
        }
        thread::sleep(timing::SHORTCUT_POLL);
    }
    if unsafe { DwmFlush() } < 0 {
        return Err("无法确认游戏画面");
    }
    let control = app.state::<cooking::Control>();
    let game = Game::bind(hwnd as usize, pid, check)?;
    let rect = unsafe { win::visible_client(hwnd, pid) }?;
    let (w, h) = (
        (rect.right - rect.left) as usize,
        (rect.bottom - rect.top) as usize,
    );
    trace.log("ready", None);
    let mut reader = win::WindowReader::default();
    let unchanged = || unsafe { GetClipboardSequenceNumber() == seq };
    for (step, (name, timeout)) in STAGES.into_iter().enumerate() {
        trace.begin(step);
        Task::Visit.update(format!("{} / 5  {name}", step + 1), "Esc 停止".into());
        let mut after = Instant::now() + pace::SETTLE;
        let deadline = after + pace::STEP;
        let mut evidence = Evidence::default();
        let mut panel_open = Evidence::default();
        loop {
            game.check()?;
            if !unchanged() {
                return Err(CHANGED);
            }
            if Instant::now() >= deadline {
                return Err(timeout);
            }
            thread::sleep(pace::SAMPLE);
            if Instant::now() <= after {
                continue;
            }
            let Some((pixels, at)) = (unsafe {
                reader.poll_frame(
                    hwnd,
                    rect,
                    rect,
                    win::CaptureUse::Realtime,
                    || game.check(),
                    None,
                )
            })?
            else {
                evidence = Evidence::default();
                panel_open = Evidence::default();
                continue;
            };
            if at <= after || at > Instant::now() || at.elapsed() > timing::cook::MAX_AGE {
                evidence = Evidence::default();
                panel_open = Evidence::default();
                continue;
            }
            after = at;
            trace.frames += 1;
            let started = Instant::now();
            let point = vision::locate(pixels, w, h, step);
            // A visit can start in an already open multiplayer panel. Never
            // pass its button coordinates to the Alt-click path. Stage 2
            // independently checks the label twice before sending any input.
            let panel_button = if step == 0 && point.is_none() {
                vision::locate(pixels, w, h, 1)
            } else {
                None
            };
            diag::timing(Feature::Visit, started.elapsed());
            if point.is_some() || panel_button.is_some() {
                diag::hit(Feature::Visit);
                trace.hits += 1;
                if trace.hits == 1 {
                    trace.log("matched", None);
                }
            }
            if panel_open.observe(at, panel_button).is_some() {
                trace.log("panel_already_open", None);
                break;
            }
            let Some((x, y)) = evidence.observe(at, point) else {
                continue;
            };
            if !unchanged() {
                return Err(CHANGED);
            }
            let x = (x * 1280 + w as i32 / 2) / w as i32;
            let y = (y * 720 + h as i32 / 2) / h as i32;
            trace.log("confirmed", None);
            let clicked = if step == 0 {
                let _input = ICON_INPUT.lock().unwrap_or_else(|e| e.into_inner());
                check()?;
                trace.log("alt_unlock", None);
                let result =
                    game.multiplayer_icon(&control, x, y, at, deadline, Feature::Visit, unchanged);
                trace.log("alt_click_end", result.as_ref().err().copied());
                result?
            } else {
                game.click(
                    &control,
                    x,
                    y,
                    at,
                    deadline,
                    Some(Feature::Visit),
                    unchanged,
                )?
            };
            if !clicked {
                return Err("拜访操作已中断，请检查剪贴板、鼠标和按键");
            }
            diag::sent(Feature::Visit);
            trace.log("clicked", None);
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wait_for_game_and_hidden_panel_before_sampling() {
        let mut gate = Handoff::default();
        let t = Instant::now();
        assert_eq!(gate.ready(t, false, true, true), Ok(false));
        assert_eq!(gate.ready(t, true, false, true), Ok(false));
        assert_eq!(gate.ready(t + pace::READY, true, false, false), Ok(false));
        assert_eq!(
            gate.ready(t + pace::READY * 2, true, false, false),
            Ok(true)
        );
        assert!(gate.ready(t + pace::READY * 2, false, true, false).is_err());
        assert!(Handoff::default().ready(t, false, false, true).is_err());
    }
    #[test]
    fn visit_runs_and_entry_timeouts_are_distinguishable() {
        assert_ne!(Progress::new().run_id, Progress::new().run_id);
        assert_eq!(stop_code(STAGES[0].1), "timeout_entry");
        assert_eq!(stop_code(STAGES[1].1), "timeout_button");
        assert_eq!(stop_code(STAGES[4].1), "timeout_visit_button");
        assert_eq!(stop_code("已停止拜访"), "manual_stop");
        assert_eq!(stop_code(CHANGED), "clipboard_changed");
    }

    #[test]
    fn only_eight_ascii_characters() {
        assert!(valid("23Ac59NP"));
        for value in [
            "",
            "ABC2345",
            "123456789",
            "ＡBCD12",
            "AB-12345",
            "ABCDEFG\n",
        ] {
            assert!(!valid(value));
        }
    }
    #[test]
    fn never_authorize_a_repeat_gap_or_moving_target() {
        let mut e = Evidence::default();
        let p = Some((51, 22));
        let mut now = Instant::now();
        assert_eq!(e.observe(now, p), None);
        assert_eq!(e.observe(now, p), None);
        now += pace::GAP + pace::SAMPLE;
        assert_eq!(e.observe(now, p), None);
        assert_eq!(e.observe(now + pace::SAMPLE, Some((60, 22))), None);
        assert_eq!(e.observe(now + pace::SAMPLE * 2, None), None);
        assert_eq!(e.observe(now + pace::SAMPLE * 3, p), None);
        assert_eq!(e.observe(now + pace::SAMPLE * 4, p), p);
    }
}
