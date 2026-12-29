use super::{allowed, package, with_panel, Result, NEXT};
use std::sync::atomic::{AtomicU32, Ordering};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

static SESSION: AtomicU32 = AtomicU32::new(0);

// Registration follows access, not the lifetime of the optional window.
pub(super) fn configure(app: &AppHandle, session: u32) -> Result<bool> {
    let key = Shortcut::new(Some(Modifiers::ALT), Code::KeyM);
    let shortcuts = app.global_shortcut();
    // Disarm queued presses even if Windows cannot release the registration.
    SESSION.store(0, Ordering::Release);
    if shortcuts.is_registered(key) {
        shortcuts.unregister(key).map_err(|_| "shortcut")?;
    }
    if session == 0 {
        return Ok(true);
    }
    if !allowed(session) {
        return Err("disabled");
    }
    package::load().ok_or("plugin")?;
    if shortcuts
        .on_shortcut(key, move |app, _, event| {
            if accepts(event.state(), session, SESSION.load(Ordering::Acquire)) {
                pressed(app, session);
            }
        })
        .is_err()
    {
        return Ok(false);
    }
    SESSION.store(session, Ordering::Release);
    Ok(true)
}

// Windows registers MOD_NOREPEAT. The asynchronous release never toggles.
fn accepts(state: ShortcutState, registered: u32, active: u32) -> bool {
    state == ShortcutState::Pressed && active != 0 && registered == active
}

fn target(first: usize, last: usize, main: usize, panel: usize, game: usize) -> bool {
    first != 0 && first == last && [main, panel, game].contains(&first)
}

fn in_foreground(app: &AppHandle) -> bool {
    let hwnd = |label: &str| {
        app.get_webview_window(label)
            .and_then(|w| w.hwnd().ok())
            .map_or(0, |w| w.0 as usize)
    };
    let first = unsafe { GetForegroundWindow() } as usize;
    let main = hwnd("main");
    let panel = with_panel(|p| Ok(p.label.clone())).map_or(0, |label| hwnd(&label));
    let game = unsafe { crate::codex::win::foreground_game() }.map_or(0, |(w, _)| w as usize);
    target(
        first,
        unsafe { GetForegroundWindow() } as usize,
        main,
        panel,
        game,
    )
}

fn pressed(app: &AppHandle, session: u32) {
    let reason = if !allowed(session) {
        "enhanced_panel_hotkey_rejected"
    } else if !in_foreground(app) {
        "enhanced_panel_hotkey_background"
    } else if crate::codex::blocks(app, "alt_m") {
        "enhanced_panel_hotkey_blocked"
    } else if app
        .emit_to(
            "main",
            "local-panel-state",
            serde_json::json!({"reason":"shortcut","session":session}),
        )
        .is_err()
    {
        "enhanced_panel_hotkey_failed"
    } else {
        // The main window records the accepted press and actual toggle in the same trace.
        return;
    };
    crate::diagnostics::journal_event(NEXT.fetch_add(1, Ordering::Relaxed), reason, 0, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_m_ignores_releases_and_retired_sessions() {
        use ShortcutState::{Pressed, Released};
        assert!(accepts(Pressed, 12, 12));
        assert!(!accepts(Released, 12, 12));
        assert!(!accepts(Pressed, 12, 0));
        assert!(!accepts(Pressed, 12, 13));
        assert!(!accepts(Pressed, 0, 0));
    }

    #[test]
    fn alt_m_only_routes_a_stable_game_toolbox_or_current_panel() {
        for window in [1, 2, 3] {
            assert!(target(window, window, 1, 2, 3));
        }
        assert!(target(3, 3, 1, 0, 3));
        assert!(!target(2, 2, 1, 0, 3));
        assert!(!target(0, 0, 1, 0, 0));
        assert!(!target(4, 4, 1, 2, 0));
        assert!(!target(1, 3, 1, 2, 3));
    }
}
