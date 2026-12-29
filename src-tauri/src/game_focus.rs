use crate::{codex::win, hide_window, PANEL_VISIBLE};
use std::sync::{atomic::Ordering, OnceLock};
use tauri::{AppHandle, Manager};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Accessibility::{SetWinEventHook, HWINEVENTHOOK},
        WindowsAndMessaging::{
            GetForegroundWindow, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
        },
    },
};

static APP: OnceLock<AppHandle> = OnceLock::new();

// Windows delivers out-of-context events on the registering UI thread. An event
// queued before Alt+Q must never dismiss the newly focused toolbox.
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if let Some(app) = APP.get() {
        win::track_focus(hwnd as usize);
        if unsafe { GetForegroundWindow() } == hwnd {
            crate::codex::focus_changed(app, hwnd as usize);
        }
    }
    if !PANEL_VISIBLE.load(Ordering::Relaxed)
        || hwnd.is_null()
        || unsafe { GetForegroundWindow() } != hwnd
        || !win::game_foreground()
    {
        return;
    }
    if let Some(window) = APP.get().and_then(|app| app.get_webview_window("main")) {
        if unsafe { GetForegroundWindow() } == hwnd {
            let _ = hide_window(window);
        }
    }
}

pub fn install(app: &AppHandle) {
    let _ = APP.set(app.clone());
    // Process-lifetime hook, automatically removed when the UI thread exits.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if hook.is_null() {
        win::notice("无法监听游戏前台切换，请用 Alt+Q 收起工具箱", 5500);
    }
}
