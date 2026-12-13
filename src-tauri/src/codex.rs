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
    #[cfg(windows)]
    anchor: win::NoticeAnchor,
}

pub struct CaptureState {
    ready: bool,
    // Claim each global key press once. Recover if a listener reloads mid-request.
    request: Mutex<Option<CaptureRequest>>,
    last_press: Mutex<Option<Instant>>,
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
                .is_some_and(|t| t.elapsed() < Duration::from_millis(800))
            {
                return;
            }
            drop(last);
            let mut request = state.request.lock().unwrap();
            if request
                .as_ref()
                .is_some_and(|r| r.start.elapsed() < Duration::from_secs(60))
            {
                return;
            }
            *request = Some(CaptureRequest {
                start: Instant::now(),
                claimed: false,
                #[cfg(windows)]
                anchor: win::notice_anchor(),
            });
            crate::experience::unlock::manual_request(app);
            if let Err(err) = main.emit_to("main", "codex-capture", ()) {
                *request = None;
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
    state: State<'_, CaptureState>,
) -> Result<tauri::ipc::Response, String> {
    if window.label() != "main" {
        return Err("仅限工具箱主窗口调用".into());
    }
    #[cfg(windows)]
    let anchor;
    {
        let mut request = state.request.lock().unwrap();
        let Some(r) = request.as_mut() else {
            return Err("请按 Alt+W 截图".into());
        };
        if r.claimed || r.start.elapsed() > Duration::from_secs(5) {
            return Err("截图请求已处理或过期，请重试".into());
        }
        r.claimed = true;
        #[cfg(windows)]
        {
            anchor = r.anchor;
        }
    }
    #[cfg(windows)]
    {
        let bytes = win::capture(&window)?;
        win::notice_at(anchor, "图鉴导入中…", 15000);
        Ok(tauri::ipc::Response::new(bytes))
    }
    #[cfg(not(windows))]
    Err("图鉴截图仅支持 Windows".into())
}

#[tauri::command]
pub fn codex_notice(window: WebviewWindow, message: String, state: State<'_, CaptureState>) {
    if window.label() != "main" {
        return;
    }
    let request = state.request.lock().unwrap().take();
    #[cfg(windows)]
    if let Some(request) = request {
        win::notice_at(request.anchor, &message, 5500);
    }
}
