#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod codex;
mod cooking;
mod diagnostics;
mod distributor;
include!(concat!(env!("OUT_DIR"), "/registration.rs"));

#[tauri::command]
fn enhanced_available() -> bool {
    cfg!(local_module)
}
mod experience;
mod game_focus;
mod images;
mod journal;
mod local_panel;
mod market;
mod nickname;
mod planet_data;
mod realtime;
mod repeat;
mod screenshot;
mod share;
mod shop_buy;
mod shop_publish;
mod storage;
mod timing;
mod tool_settings;
mod tool_startup;
mod update;
mod visit;

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    webview::{NewWindowResponse, PageLoadEvent},
    AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[derive(Debug, PartialEq, Eq)]
enum ShortcutAction {
    Ignore,
    Cook(usize, u32),
    Backpack(usize, u32),
    Buy(usize, u32),
    Capture(usize, u32),
}

fn route_shortcut(
    key: Code,
    foreground: usize,
    toolbox: usize,
    game: Option<(usize, u32)>,
) -> ShortcutAction {
    if foreground == 0 || foreground == toolbox {
        return ShortcutAction::Ignore;
    }
    match (key, game) {
        (Code::KeyC, Some((id, pid))) if id == foreground => ShortcutAction::Cook(id, pid),
        (Code::KeyB, Some((id, pid))) if id == foreground => ShortcutAction::Buy(id, pid),
        (Code::KeyF, Some((id, pid))) if id == foreground => ShortcutAction::Backpack(id, pid),
        (Code::KeyW, Some((id, pid))) if id == foreground => ShortcutAction::Capture(id, pid),
        _ => ShortcutAction::Ignore,
    }
}

fn foreground_action(window: &WebviewWindow, key: Code) -> ShortcutAction {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let Ok(main) = window.hwnd() else {
        return ShortcutAction::Ignore;
    };
    // WebView2 may focus a child HWND. Only route a stable top-level foreground window.
    let foreground = unsafe { GetForegroundWindow() };
    let game = unsafe { codex::win::foreground_game() }.map(|(hwnd, pid)| (hwnd as usize, pid));
    if unsafe { GetForegroundWindow() } != foreground {
        return ShortcutAction::Ignore;
    }
    route_shortcut(key, foreground as usize, main.0 as usize, game)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum Website {
    Toolbox,
    Xingjian,
    QqGroup,
}

impl Website {
    fn open(self, launch: impl FnOnce(&str) -> isize) -> Result<(), &'static str> {
        use diagnostics::Feature;
        // The webview selects a destination, never a URL or shell arguments.
        let (url, feature) = match self {
            Self::Toolbox => ("https://xjtools.pid.im/", Feature::ToolboxSite),
            Self::Xingjian => ("https://xbgd.pid.im/", Feature::XingjianSite),
            Self::QqGroup => ("https://qm.qq.com/q/daa2LltuqQ", Feature::QqGroup),
        };
        let accepted = launch(url) > 32;
        diagnostics::website(feature, accepted);
        accepted.then_some(()).ok_or("无法打开默认浏览器")
    }
}

#[tauri::command]
fn open_website(site: Website) -> Result<(), &'static str> {
    site.open(launch_browser)
}

fn launch_browser(url: &str) -> isize {
    use std::ptr::{null, null_mut};
    use windows_sys::core::w;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    let target: Vec<_> = url.encode_utf16().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            target.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
    }
}

struct HotkeyReady(bool);

#[tauri::command]
fn hotkey_ready(state: tauri::State<'_, HotkeyReady>) -> bool {
    state.0
}

#[tauri::command]
fn hide_window(window: WebviewWindow) -> tauri::Result<()> {
    if window.is_always_on_top()? {
        codex::win::CaptureTrace::action("window_pin").log("skipped", "pinned");
        return Ok(());
    }
    hide_to_tray(window)
}

fn hide_to_tray(window: WebviewWindow) -> tauri::Result<()> {
    window.hide()?;
    report_visibility(&window, false);
    Ok(())
}

#[tauri::command]
fn toolbox_visible(window: WebviewWindow) -> tauri::Result<bool> {
    Ok(window.is_visible()? && !window.is_minimized()?)
}

static PANEL_VISIBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PANEL_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn report_visibility(window: &impl Emitter<tauri::Wry>, visible: bool) {
    PANEL_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    PANEL_VISIBLE.store(visible, std::sync::atomic::Ordering::Relaxed);
    let _ = window.emit("toolbox-visibility", visible);
}

#[tauri::command]
fn set_pinned(window: WebviewWindow, pinned: bool) -> tauri::Result<()> {
    let trace = codex::win::CaptureTrace::action("window_pin");
    trace.log("start", if pinned { "pin" } else { "unpin" });
    let result = window.set_always_on_top(pinned);
    match &result {
        Ok(()) => trace.log("complete", if pinned { "pinned" } else { "unpinned" }),
        Err(_) => trace.log("failed", "set_topmost"),
    }
    result
}

#[tauri::command]
fn is_pinned(window: WebviewWindow) -> tauri::Result<bool> {
    window.is_always_on_top()
}

fn show_main(window: &WebviewWindow) -> tauri::Result<()> {
    if window.is_minimized()? {
        window.unminimize()?;
    }
    window.show()?;
    report_visibility(window, true);
    window.set_focus()
}

fn activate(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let result = show_main(&window).and_then(|_| window.emit("toolbox-focus", ()));
    if let Err(error) = result {
        eprintln!("无法切换工具箱窗口: {error}");
    }
}

fn should_hide_panel(visible: bool, minimized: bool, foreground: bool, pinned: bool) -> bool {
    visible && !minimized && (foreground || pinned)
}

fn toggle_panel(app: &AppHandle, trace: codex::win::CaptureTrace) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindowVisible,
    };
    let Some(window) = app.get_webview_window("main") else {
        trace.log("failed", "window_missing");
        return;
    };
    let pinned = window.is_always_on_top().unwrap_or(false);
    // WebView2 may focus a child HWND. Compare the top-level foreground window.
    let hide = window.hwnd().is_ok_and(|hwnd| unsafe {
        should_hide_panel(
            IsWindowVisible(hwnd.0) != 0,
            IsIconic(hwnd.0) != 0,
            GetForegroundWindow() == hwnd.0,
            pinned,
        )
    });
    if hide {
        if let Err(error) = hide_to_tray(window) {
            trace.log("failed", "hide");
            eprintln!("无法隐藏工具箱: {error}");
        } else {
            trace.log("complete", if pinned { "hide_pinned" } else { "hide_foreground" });
        }
    } else {
        activate(app);
        trace.log("complete", "activate_returned");
    }
}

static QUIT_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
fn finish_exit(app: AppHandle) {
    if QUIT_PENDING.swap(false, std::sync::atomic::Ordering::AcqRel) && !update::busy() {
        app.exit(0);
    }
}

#[tauri::command]
fn request_exit(app: AppHandle) {
    if update::busy() || QUIT_PENDING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    // Allow queued record writes to finish, even when the panel is hidden.
    let _ = app.emit("toolbox-before-exit", ());
    tauri::async_runtime::spawn_blocking(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        finish_exit(app);
    });
}

fn main() {
    // The temporary worker must run before the single-instance plugin or any WebView.
    let context = tauri::generate_context!();
    let hidden = update::startup(
        &context.config().identifier,
        &context.package_info().version.to_string(),
    );
    planet_data::init(&context.config().identifier);
    local_panel::register(images::register(tauri::Builder::default()))
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            activate(app)
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(local_panel::restrict(tauri::generate_handler![
            local_panel::local_panel_available,
            local_panel::local_panel_hotkey,
            local_panel::local_panel_open,
            local_panel::local_panel_set,
            local_panel::local_panel_close,
            local_panel::local_panel_wait,
            local_panel::local_panel_action,
            update::check_update,
            update::manual::download_update,
            update::install_update,
            update::update_ready,
            update::planet_tools_ready,
            planet_data::planet_data,
            planet_data::planet_accept,
            images::planet_images,
            images::planet_image_status,
            journal::read_record,
            journal::write_record,
            storage::storage_usage,
            storage::clear_disk_cache,
            toolbox_visible,
            request_exit,
            finish_exit,
            open_website,
            hide_window,
            set_pinned,
            is_pinned,
            hotkey_ready,
            codex::codex_hotkey_ready,
            screenshot::screenshot_hotkey_ready,
            codex::capture_codex,
            codex::codex_notice,
            codex::codex_valid,
            codex::win::toolbox_notice,
            codex::win::island::island_set,
            codex::win::island::enhanced_notice,
            codex::win::island::tracking_banner,
            codex::win::island::island_creatures,
            codex::win::reader::gdi_status,
            codex::win::reader::gdi_set,
            codex::fertilizer_set,
            cooking::cooking_configure,
            cooking::cooking_status,
            diagnostics::diagnostics_status,
            diagnostics::diagnostics_set,
            diagnostics::diagnostics_open,
            diagnostics::diagnostics_environment,
            diagnostics::recording::diagnostics_recording,
            diagnostics::journal_event,
            experience::experience_status,
            experience::experience_configure,
            experience::gather_whitelist_configure,
            experience::unlock::auto_unlock_take,
            experience::unlock::auto_unlock_valid,
            experience::unlock::auto_unlock_finish,
            market::read_market,
            enhanced_available,
            #[cfg(local_module)]
            enhanced::enhanced_switch,
            #[cfg(local_module)]
            enhanced::enhanced_read,
            #[cfg(local_module)]
            enhanced::enhanced_inventory,
            #[cfg(local_module)]
            enhanced::enhanced_watch,
            #[cfg(local_module)]
            enhanced::enhanced_track,
            #[cfg(local_module)]
            enhanced::enhanced_publish,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_bind,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_cancel,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_status,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_accounts,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_access,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_preview,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_sync,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_bound_need,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_need,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_have,
            #[cfg(local_module)]
            enhanced::qq::enhanced_qq_notify,
            nickname::recognize_nickname,
            shop_publish::publish_shop,
            visit::visit_planet,
            shop_buy::shop_buy_status,
            shop_buy::shop_buy_configure,
            share::upload_journal_backup,
            share::open_journal_import,
            share::fetch_journal_backup
        ]))
        .setup(move |app| {
            // Resolve capture policy before registering shortcuts or starting any scanner.
            codex::win::reader::init(app.handle());
            diagnostics::init(app.handle());
            codex::win::capture_watch::start(app.handle().clone());
            let shortcut = Shortcut::new(Some(Modifiers::ALT), Code::KeyQ);
            let registration = app
                .global_shortcut()
                .on_shortcut(shortcut, |app, _, event| {
                    // MOD_NOREPEAT suppresses held keys. Ignore asynchronous releases.
                    if event.state() == ShortcutState::Pressed {
                        let trace = codex::win::CaptureTrace::action("alt_q");
                        trace.log("start", "pressed");
                        if codex::blocks(app, "alt_q") {
                            trace.log("rejected", "continuous");
                        } else {
                            toggle_panel(app, trace);
                        }
                    }
                });
            if let Err(error) = &registration {
                eprintln!("无法注册 Alt+Q: {error}");
            }
            app.manage(HotkeyReady(registration.is_ok()));
            let cook = Shortcut::new(Some(Modifiers::ALT), Code::KeyC);
            let registered = app.global_shortcut().on_shortcut(cook, |app, _, event| {
                // Windows global-hotkey registers MOD_NOREPEAT. Its asynchronous
                // release poll can arrive after a second, intentional keystroke.
                if event.state() != ShortcutState::Pressed
                    || codex::blocks(app, "alt_c")
                    || cooking::stop_running(app)
                {
                    return;
                }
                if let Some(window) = app.get_webview_window("main") {
                    if let ShortcutAction::Cook(id, pid) = foreground_action(&window, Code::KeyC) {
                        cooking::request_start(app, id, pid);
                    }
                }
            });
            if let Err(error) = &registered {
                eprintln!("无法注册 Alt+C: {error}");
            }
            app.manage(cooking::Control::new(registered.is_ok()));
            codex::register(app.handle());
            screenshot::register(app.handle());
            experience::register(app.handle());
            let buy = Shortcut::new(Some(Modifiers::ALT), Code::KeyB);
            let registered = app.global_shortcut().on_shortcut(buy, |app, _, event| {
                if event.state() != ShortcutState::Pressed
                    || codex::blocks(app, "alt_b")
                    || shop_buy::stop_running(app)
                {
                    return;
                }
                if let Some(window) = app.get_webview_window("main") {
                    if let ShortcutAction::Buy(id, pid) = foreground_action(&window, Code::KeyB) {
                        shop_buy::request_start(app, id, pid);
                        return;
                    }
                }
                diagnostics::ShopRun::new().reject("not_foreground_game");
            });
            if registered.is_err() {
                codex::win::notice("Alt+B 被占用，自动购买不可用", 5000);
            }
            app.manage(shop_buy::Control::new(registered.is_ok()));
            let backpack = Shortcut::new(Some(Modifiers::ALT), Code::KeyF);
            if let Err(error) = app
                .global_shortcut()
                .on_shortcut(backpack, |app, _, event| {
                    if event.state() != ShortcutState::Pressed
                        || codex::blocks(app, "alt_f")
                        || experience::stop_backpack(app)
                    {
                        return;
                    }
                    if let Some(window) = app.get_webview_window("main") {
                        if let ShortcutAction::Backpack(id, pid) =
                            foreground_action(&window, Code::KeyF)
                        {
                            experience::start_backpack(app, id, pid);
                            return;
                        }
                    }
                    diagnostics::AltF::new().route("rejected", "game_not_foreground");
                })
            {
                eprintln!("无法注册 Alt+F: {error}");
                codex::win::notice("Alt+F 被占用，一键丢东西不可用", 5000);
            }

            let show = MenuItem::with_id(app, "show", "显示工具箱", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().expect("缺少工具箱图标").clone())
                .tooltip("星笺工具箱")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let (action, reason): (fn(&AppHandle), _) = match event.id.as_ref() {
                        "show" => (activate, "show"),
                        "quit" => (|app| request_exit(app.clone()), "quit"),
                        _ => return,
                    };
                    let trace = codex::win::CaptureTrace::action("tray");
                    trace.log("start", reason);
                    action(app);
                    trace.log("complete", "menu_handler_returned");
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(&event, TrayIconEvent::Click { button: MouseButton::Right, .. }) {
                        codex::win::CaptureTrace::action("tray").log("received", "right_click");
                    }
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        let trace = codex::win::CaptureTrace::action("tray");
                        trace.log("start", "left_click");
                        activate(tray.app_handle());
                        trace.log("complete", "activate_returned");
                    }
                })
                .build(app)?;

            // CSP governs resource loads. Also restrict top-level navigation and popups.
            PANEL_VISIBLE.store(!hidden, std::sync::atomic::Ordering::Relaxed);
            for config in &app.config().app.windows {
                WebviewWindowBuilder::from_config(app, config)?
                    .additional_browser_args(local_panel::browser_args(app.handle()))
                    .visible(!hidden)
                    .focused(!hidden)
                    .on_navigation(|url| {
                        matches!(url.scheme(), "http" | "https")
                            && url.host_str() == Some("tauri.localhost")
                            && url.port().is_none()
                            || url.scheme() == "tauri" && url.host_str() == Some("localhost")
                            || cfg!(dev)
                                && url.origin().ascii_serialization() == "http://localhost:5186"
                    })
                    .on_new_window(|_, _| NewWindowResponse::Deny)
                    .on_page_load(move |window, payload| {
                        if !hidden
                            && window.label() == "main"
                            && payload.event() == PageLoadEvent::Finished
                        {
                            let _ = window.emit("toolbox-focus", ());
                        }
                    })
                    .build()?;
            }
            game_focus::install(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if window.is_always_on_top().unwrap_or(true) {
                    codex::win::CaptureTrace::action("window_pin").log("skipped", "close_pinned");
                    return;
                }
                if let Err(error) = window.hide() {
                    eprintln!("无法隐藏工具箱: {error}");
                } else {
                    report_visibility(window, false);
                }
            } else if matches!(event, WindowEvent::Resized(_)) && window.label() == "main" {
                if let (Ok(shown), Ok(minimized)) = (window.is_visible(), window.is_minimized()) {
                    let visible = shown && !minimized;
                    if PANEL_VISIBLE.load(std::sync::atomic::Ordering::Relaxed) != visible {
                        report_visibility(window, visible);
                    }
                }
            }
        })
        .build(context)
        .expect("星笺工具箱启动失败")
        .run(|app, event| {
            // Tray quit, update handoff and the event-loop exit fallback share one teardown.
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                shutdown(app);
            }
        });
}

fn shutdown(app: &AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static EXITING: AtomicBool = AtomicBool::new(false);
    if EXITING.swap(true, Ordering::AcqRel) {
        return;
    }
    local_panel::shutdown(app);
    visit::interrupt();
    shop_buy::interrupt();
    cooking::interrupt();
    experience::shutdown(app);
    codex::stop(app, "shutdown", "");
    shop_buy::join();
    cooking::join();
    codex::win::island::shutdown();
    diagnostics::shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShortcutAction::*;

    #[test]
    fn header_links_only_open_the_three_fixed_destinations() {
        for (key, expected) in [
            ("toolbox", "https://xjtools.pid.im/"),
            ("xingjian", "https://xbgd.pid.im/"),
            ("qqGroup", "https://qm.qq.com/q/daa2LltuqQ"),
        ] {
            for code in [0, 32, 33] {
                let site = serde_json::from_value::<Website>(serde_json::json!(key)).unwrap();
                let result = site.open(|target| {
                    assert_eq!(target, expected);
                    code
                });
                assert_eq!(result.is_ok(), code > 32);
            }
        }
        for other in ["", "https://example.org/", "file:///C:/", "qq"] {
            assert!(serde_json::from_value::<Website>(serde_json::json!(other)).is_err());
        }
    }

    #[test]
    fn alt_q_hides_visible_pinned_panels_even_from_the_game() {
        for pinned in [false,true] {
            for foreground in [false,true] {
                assert!(!should_hide_panel(false, false, foreground, pinned));
                assert!(!should_hide_panel(true, true, foreground, pinned));
                assert_eq!(should_hide_panel(true, false, foreground, pinned), foreground || pinned);
            }
        }
    }

    #[test]
    fn c_and_f_route_game_actions_and_old_keys_are_ignored() {
        let game = Some((10, 42));
        assert_eq!(route_shortcut(Code::KeyE, 10, 20, game), Ignore);
        assert_eq!(route_shortcut(Code::KeyR, 10, 20, game), Ignore);
        assert_eq!(route_shortcut(Code::KeyC, 10, 20, game), Cook(10, 42));
        assert_eq!(route_shortcut(Code::KeyW, 10, 20, game), Capture(10, 42));
        assert_eq!(route_shortcut(Code::KeyQ, 10, 20, game), Ignore);
        assert_eq!(route_shortcut(Code::KeyF, 10, 20, game), Backpack(10, 42));
        assert_eq!(route_shortcut(Code::KeyB, 10, 20, game), Buy(10, 42));
        for key in [Code::KeyC, Code::KeyW, Code::KeyF, Code::KeyB] {
            assert_eq!(route_shortcut(key, 30, 20, None), Ignore);
            assert_eq!(route_shortcut(key, 20, 20, None), Ignore);
            assert_eq!(route_shortcut(key, 0, 20, None), Ignore);
            assert_eq!(route_shortcut(key, 30, 20, game), Ignore);
        }
    }
}
