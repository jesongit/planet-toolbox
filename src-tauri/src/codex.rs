use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[cfg(windows)]
pub(crate) mod win;

mod continuous;
pub(crate) use continuous::{blocks, focus_changed, stop};

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(crate) struct Recorded {
    key: String,
    pub name: String,
    value: u8,
    pub detail: String,
}

#[derive(serde::Deserialize)]
pub(crate) struct SavedScan {
    entries: Vec<Recorded>,
    removed: Vec<String>,
}

struct CaptureRequest {
    start: Instant,
    focus: u64,
    claimed: bool,
    publish_available: bool,
    publishing: bool,
    #[cfg(windows)]
    anchor: win::NoticeAnchor,
}

#[derive(Default)]
struct CaptureSlot {
    token: u32,
    request: Option<CaptureRequest>,
    run: Option<continuous::Run>,
    history: std::sync::Arc<[Recorded]>,
}

impl CaptureSlot {
    fn begin(&mut self, now: Instant) -> Option<u32> {
        if self.request.as_ref().is_some_and(|r| {
            now.saturating_duration_since(r.start) < crate::timing::capture::REQUEST_TIMEOUT
        }) {
            return None;
        }
        self.token = self.token.wrapping_add(1).max(1);
        self.request = Some(CaptureRequest {
            start: now,
            focus: win::focus_generation(),
            claimed: false,
            publish_available: false,
            publishing: false,
            #[cfg(windows)]
            anchor: win::notice_anchor(),
        });
        Some(self.token)
    }

    fn claim(&mut self, token: u32, now: Instant) -> Option<&CaptureRequest> {
        let request = self.request.as_mut()?;
        if token != self.token
            || request.claimed
            || now.saturating_duration_since(request.start) > Duration::from_secs(5)
        {
            return None;
        }
        request.claimed = true;
        Some(request)
    }

    // A cancelled or expired event can finish after the next key press.
    fn finish(&mut self, token: u32) -> Option<CaptureRequest> {
        if token != self.token {
            return None;
        }
        self.request.take()
    }
}

pub struct CaptureState {
    ready: bool,
    // Claim each global key press once. Recover if a listener reloads mid-request.
    request: Mutex<CaptureSlot>,
}

impl CaptureState {
    pub(crate) fn claim_publish(&self, token: u32, names: &str) -> bool {
        let game = continuous::foreground();
        let mut slot = self.request.lock().unwrap();
        if slot.token != token || slot.run.is_some_and(|run| game != Some(run.game)) {
            return false;
        }
        let Some(request) = slot.request.as_mut() else {
            return false;
        };
        if request.focus != win::focus_generation()
            || request.start.elapsed() >= Duration::from_secs(20)
            || !std::mem::take(&mut request.publish_available)
        {
            return false;
        }
        #[cfg(windows)]
        {
            request.publishing = true;
            let anchor = request.anchor;
            if let Some(run) = slot.run {
                run.log("publish", "shop");
            }
            drop(slot);
            win::capture_progress(anchor, token, &format!("正在上架…\n{names}"));
        }
        true
    }
}

pub fn register(app: &AppHandle) {
    #[cfg(windows)]
    {
        let reminder = app.clone();
        win::island::on_due(move |deadline| {
            let _ = reminder.emit_to("main", "fertilizer-due", deadline);
        });
        let app = app.clone();
        win::on_confirm(move |deadline| {
            app.emit_to("main", "fertilizer-confirmed", deadline)
                .is_ok()
        });
    }
    let shortcut = Shortcut::new(Some(Modifiers::ALT), Code::KeyW);
    let registration = app
        .global_shortcut()
        .on_shortcut(shortcut, |app, _, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            let Some(main) = app.get_webview_window("main") else {
                return;
            };
            // Windows MOD_NOREPEAT suppresses a held W. Release events can arrive late.
            let crate::ShortcutAction::Capture(hwnd, pid) =
                crate::foreground_action(&main, Code::KeyW)
            else {
                crate::diagnostics::capture_event(
                    0,
                    0,
                    Duration::ZERO,
                    "rejected",
                    "not_foreground_game",
                );
                return;
            };
            let now = Instant::now();
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                if continuous::foreground() == Some((hwnd, pid)) {
                    continuous::press(&handle, (hwnd, pid), now);
                }
            });
        });
    if let Err(error) = &registration {
        eprintln!("无法注册 Alt+W: {error}");
    }
    app.manage(CaptureState {
        ready: registration.is_ok(),
        request: Mutex::default(),
    });
}

#[tauri::command]
pub fn fertilizer_set(deadline: Option<u64>) -> Result<(), String> {
    #[cfg(windows)]
    return win::fertilizer_set(deadline);
    #[cfg(not(windows))]
    Err("肥料发酵提醒仅支持 Windows".into())
}

#[tauri::command]
pub fn codex_hotkey_ready(state: State<'_, CaptureState>) -> bool {
    state.ready
}

#[tauri::command]
pub fn codex_valid(window: WebviewWindow, token: u32, state: State<'_, CaptureState>) -> bool {
    let game = continuous::foreground();
    let slot = state.request.lock().unwrap();
    window.label() == "main"
        && slot.token == token
        && slot.run.is_some_and(|r| Some(r.game) == game)
        && slot.request.as_ref().is_some_and(|r| {
            r.claimed
                && r.focus == win::focus_generation()
                && r.start.elapsed() < crate::timing::capture::REQUEST_TIMEOUT
        })
}

#[tauri::command]
pub async fn capture_codex(
    window: WebviewWindow,
    token: u32,
    state: State<'_, CaptureState>,
) -> Result<tauri::ipc::Response, String> {
    if window.label() != "main" {
        return Err("仅限工具箱主窗口调用".into());
    }
    let (target, trace) = {
        let game = continuous::foreground();
        let mut request = state.request.lock().unwrap();
        let Some(run) = request.run.filter(|_| request.token == token) else {
            return Err("录入已停止".into());
        };
        let Some(pending) = request.request.as_ref() else {
            return Err("录入已停止".into());
        };
        let trace = run.capture_trace(pending);
        if game != Some(run.game) || pending.focus != win::focus_generation() {
            trace.log("rejected", "focus_lost");
            return Err(win::FOREGROUND.into());
        }
        if request.claim(token, Instant::now()).is_none() {
            trace.log("rejected", "claim_expired");
            return Err("截图请求已处理或过期，请重试".into());
        }
        (run.game, trace)
    };
    #[cfg(windows)]
    {
        trace.log("progress", "claimed");
        let bytes = win::capture_frame(&window, target, trace)
            .await
            .map_err(|error| {
                let slot = state.request.lock().unwrap();
                if let Some(run) = slot
                    .run
                    .filter(|r| slot.token == token && r.previous != Some("frame_failed"))
                {
                    run.log("frame_failed", error.reason);
                }
                drop(slot);
                if matches!(error.reason, "capture_timeout" | "worker_stalled") {
                    let handle = window.app_handle().clone();
                    let _ = window.run_on_main_thread(move || {
                        let current = handle.state::<CaptureState>();
                        let stop_current = {
                            let slot = current.request.lock().unwrap();
                            slot.token == token && slot.run.is_some_and(|r| r.continuous)
                        };
                        if stop_current {
                            stop(&handle, "capture_timeout", "截图未响应，已停止持续录入");
                        }
                    });
                }
                error.message
            })?;
        if !trace.valid(target) {
            trace.log("cancelled", "focus_lost");
            return Err(win::FOREGROUND.into());
        }
        let mut slot = state.request.lock().unwrap();
        let Some(run) = slot.run.filter(|_| slot.token == token) else {
            trace.log("cancelled", "token_changed");
            return Err("录入已停止".into());
        };
        let Some(request) = slot.request.as_mut().filter(|r| r.claimed) else {
            trace.log("cancelled", "request_ended");
            return Err("录入已停止".into());
        };
        request.publish_available = true;
        let single = !run.continuous;
        drop(slot);
        if single {
            let handle = window.app_handle().clone();
            let _ = window.run_on_main_thread(move || {
                let state = handle.state::<CaptureState>();
                let anchor = {
                    let slot = state.request.lock().unwrap();
                    slot.request
                        .as_ref()
                        .filter(|_| slot.token == token && slot.run.is_some_and(|r| !r.continuous))
                        .map(|r| r.anchor)
                };
                if let Some(anchor) = anchor {
                    win::capture_progress(anchor, token, "正在识别…");
                }
            });
        }
        trace.log("complete", "frame_returned");
        Ok(tauri::ipc::Response::new(bytes))
    }
    #[cfg(not(windows))]
    Err("图鉴截图仅支持 Windows".into())
}

#[tauri::command]
pub fn codex_notice(
    window: WebviewWindow,
    token: u32,
    message: String,
    outcome: String,
    saved: Option<SavedScan>,
    state: State<'_, CaptureState>,
) -> bool {
    if window.label() != "main" {
        return false;
    }
    let mut slot = state.request.lock().unwrap();
    let Some(request) = slot.finish(token) else {
        return false;
    };
    let Some(run) = slot.run.as_mut() else {
        return false;
    };
    let code = outcome_code(&outcome);
    let written = matches!(
        code,
        "saved" | "mixed" | "cleared" | "proficiency_saved" | "proficiency_mixed"
    );
    if !run.continuous
        || run.previous != Some(code)
        || written
        || matches!(code, "published" | "publish_failed")
    {
        run.log(if run.continuous { "result" } else { "complete" }, code);
    }
    run.previous = Some(code);
    let active = run.continuous;
    let history = saved
        .filter(|_| written)
        .and_then(|delta| slot.remember(delta).then(|| slot.history.clone()));
    drop(slot);
    if active {
        if let Some(entries) = history {
            win::island::capture_history(entries);
        }
    }
    if active && code == "cancelled" {
        stop(window.app_handle(), "cancelled", "已停止");
        return true;
    }
    if !message.is_empty() {
        win::island::Notice::Recognition.show(request.anchor, &message, 5500);
    } else {
        win::dismiss_capture(token);
    }
    true
}

// Do not forward arbitrary WebView text to diagnostics.
pub(crate) fn outcome_code(value: &str) -> &'static str {
    const CODES: &[&str] = &[
        "cancelled",
        "frame_failed",
        "profile",
        "profile_failed",
        "uncertain",
        "shop_skipped",
        "shop_common",
        "duplicate",
        "published",
        "publish_failed",
        "read_failed",
        "save_failed",
        "saved",
        "unchanged",
        "mixed",
        "cleared",
        "proficiency_mixed",
        "proficiency_saved",
        "proficiency_unchanged",
    ];
    CODES
        .iter()
        .copied()
        .find(|&code| code == value)
        .unwrap_or("unknown")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_needs_a_successful_capture_and_is_single_use() {
        let state = CaptureState {
            ready: true,
            request: Mutex::default(),
        };
        let token = state.request.lock().unwrap().begin(Instant::now()).unwrap();
        assert!(!state.claim_publish(token, "神秘熊发箍"));
        state
            .request
            .lock()
            .unwrap()
            .request
            .as_mut()
            .unwrap()
            .publish_available = true;
        assert!(!state.claim_publish(token + 1, "黄色硅藻地毯"));
        assert!(state.claim_publish(token, "神秘熊发箍"));
        assert!(!state.claim_publish(token, "神秘熊发箍"));
        state.request.lock().unwrap().finish(token);
        assert!(!state.claim_publish(token, "神秘熊发箍"));
    }

    #[test]
    fn cancellation_releases_claimed_and_unclaimed_requests() {
        let mut slot = CaptureSlot::default();
        let now = Instant::now();
        let first = slot.begin(now).unwrap();
        assert!(slot.finish(first).is_some());
        let next = slot.begin(now).unwrap();
        assert!(slot.claim(first, now).is_none());
        assert!(slot.claim(next, now).is_some());
        assert!(slot.claim(next, now).is_none());
        assert!(slot.finish(first).is_none());
        assert!(slot.begin(now).is_none());
        assert!(slot.finish(next).is_some());
        assert!(slot.finish(next).is_none());
        assert!(slot.begin(now).is_some());
    }

    #[test]
    fn manual_deadlines_and_late_completion_are_scoped_to_one_request() {
        let mut slot = CaptureSlot::default();
        let now = Instant::now();
        let first = slot.begin(now).unwrap();
        assert!(slot.claim(first, now + Duration::from_secs(5)).is_some());
        assert!(slot.begin(now + Duration::from_secs(59)).is_none());
        let later = now + Duration::from_secs(60);
        let next = slot.begin(later).unwrap();
        assert!(slot.finish(first).is_none());
        assert!(slot
            .claim(next, later + Duration::from_millis(5001))
            .is_none());
        assert!(slot.finish(next).is_some());
    }
}
