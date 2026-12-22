use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[cfg(windows)]
pub(crate) mod win;

struct CaptureRequest {
    start: Instant,
    claimed: bool,
    publish_available: bool,
    #[cfg(windows)]
    anchor: win::NoticeAnchor,
}

#[derive(Default)]
struct CaptureSlot {
    token: u32,
    request: Option<CaptureRequest>,
}

impl CaptureSlot {
    fn begin(&mut self, now: Instant) -> Option<u32> {
        if self
            .request
            .as_ref()
            .is_some_and(|r| now.saturating_duration_since(r.start) < Duration::from_secs(60))
        {
            return None;
        }
        self.token = self.token.wrapping_add(1).max(1);
        self.request = Some(CaptureRequest {
            start: now,
            claimed: false,
            publish_available: false,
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
    last_press: Mutex<Option<Instant>>,
}

impl CaptureState {
    pub(crate) fn claim_publish(&self, token: u32, names: &str) -> bool {
        let mut slot = self.request.lock().unwrap();
        if slot.token != token {
            return false;
        }
        let Some(request) = slot.request.as_mut() else {
            return false;
        };
        if request.start.elapsed() >= Duration::from_secs(20)
            || !std::mem::take(&mut request.publish_available)
        {
            return false;
        }
        #[cfg(windows)]
        {
            let anchor = request.anchor;
            drop(slot);
            win::capture_progress(anchor, token, &format!("正在上架…\n{names}"));
        }
        true
    }
}

pub fn register(app: &AppHandle) {
    #[cfg(windows)]
    {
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
            if crate::foreground_action(&main, Code::KeyW) != crate::ShortcutAction::Capture {
                return;
            }
            let state = app.state::<CaptureState>();
            let mut last = state.last_press.lock().unwrap();
            if last
                .replace(Instant::now())
                .is_some_and(|t| t.elapsed() < crate::timing::capture::MANUAL_DEBOUNCE)
            {
                return;
            }
            drop(last);
            let Some(token) = state.request.lock().unwrap().begin(Instant::now()) else {
                return;
            };
            crate::experience::unlock::manual_request(app);
            if let Err(err) = main.emit_to("main", "codex-capture", token) {
                state.request.lock().unwrap().finish(token);
                eprintln!("无法发送图鉴截图事件: {err}");
            }
        });
    if let Err(error) = &registration {
        eprintln!("无法注册 Alt+W: {error}");
    }
    app.manage(CaptureState {
        ready: registration.is_ok(),
        request: Mutex::default(),
        last_press: Mutex::default(),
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
pub fn capture_codex(
    window: WebviewWindow,
    token: u32,
    state: State<'_, CaptureState>,
) -> Result<tauri::ipc::Response, String> {
    if window.label() != "main" {
        return Err("仅限工具箱主窗口调用".into());
    }
    #[cfg(windows)]
    let anchor;
    {
        let mut request = state.request.lock().unwrap();
        let Some(r) = request.claim(token, Instant::now()) else {
            return Err("截图请求已处理或过期，请重试".into());
        };
        #[cfg(windows)]
        {
            anchor = r.anchor;
        }
    }
    #[cfg(windows)]
    {
        let bytes = win::capture(&window)?;
        let mut slot = state.request.lock().unwrap();
        if slot.token == token {
            if let Some(request) = slot.request.as_mut() {
                request.publish_available = true;
            }
        }
        drop(slot);
        win::capture_progress(anchor, token, "正在识别…");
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
    state: State<'_, CaptureState>,
) -> bool {
    if window.label() != "main" {
        return false;
    }
    let Some(request) = state.request.lock().unwrap().finish(token) else {
        return false;
    };
    #[cfg(windows)]
    {
        win::dismiss_capture(token);
        if !message.is_empty() {
            win::island::Notice::Recognition.show(request.anchor, &message, 5500);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_needs_a_successful_capture_and_is_single_use() {
        let state = CaptureState {
            ready: true,
            request: Mutex::default(),
            last_press: Mutex::default(),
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
