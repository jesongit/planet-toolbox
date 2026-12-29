//! One optional signed window. Its origin, invoke surface and lifetime are separate from main.
mod hotkey;
mod layout;
mod package;
#[cfg(test)]
mod tests;
use layout::Layout;
use package::Package;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{
    http::{Method, Response},
    ipc::Invoke,
    webview::NewWindowResponse,
    AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};

type Result<T = ()> = std::result::Result<T, &'static str>;
const ORIGIN: &str = "localpanel://localhost/";
const INDEX: &str = r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>插件窗口</title><link rel="stylesheet" href="/view.css"></head>
<body><script src="/bridge.js"></script><script src="/view.js"></script></body></html>"#;
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src data: http://planetimg.localhost; connect-src ipc: http://ipc.localhost; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
static PANEL: Mutex<Option<Panel>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Panel {
    id: u64,
    start: Instant,
    label: String,
    session: u32,
    files: Package,
    catalog: Value,
    ready: bool,
    sent_catalog: bool,
    pinned: bool,
    opacity: u8,
    expanded_height: Option<f64>,
    layout: Option<Layout>,
    sequence: u64,
    world: u64,
    code: Option<String>,
    last: Value,
}

fn waiting() -> Value {
    json!({"type":"waiting","message":"等待当前星球数据"})
}

impl Panel {
    fn log(&self, reason: &'static str) {
        crate::diagnostics::journal_event(
            self.id,
            reason,
            self.start.elapsed().as_millis() as u64,
            None,
        );
    }
    fn update(&mut self) -> Option<String> {
        if !self.ready {
            return None;
        }
        self.sequence += 1;
        let mut payload = self.last.clone();
        payload["world"] = self.world.into();
        payload["pinned"] = self.pinned.into();
        if !self.sent_catalog && payload["type"] == "frame" {
            payload["catalog"] = self.catalog.clone();
            self.sent_catalog = true;
        }
        Some(format!(
            "window.__panelUpdate({}, {}, {})",
            self.sequence, self.opacity, payload
        ))
    }
    fn reset(&mut self) {
        self.world += 1;
        self.code = None;
        self.last = waiting();
    }
    // Resolve the clicked instance against the current frame. Only the host's
    // catalog can supply clipboard text, even when the list has been reordered.
    fn creature_name(&self, selection: &Value) -> Option<&str> {
        let key = selection["key"].as_str().filter(|s| !s.is_empty())?;
        let id = selection["id"].as_u64().filter(|id| *id > 0)?;
        let mut instances = self.last["entities"]
            .as_array()?
            .iter()
            .filter(|row| row["key"] == key);
        if instances.next()?["id"] != id || instances.next().is_some() {
            return None;
        }
        let mut entries = self
            .catalog
            .as_array()?
            .iter()
            .filter(|row| row["id"] == id);
        let name = entries.next()?["name"].as_str()?;
        (entries.next().is_none() && !name.trim().is_empty() && !name.chars().any(char::is_control))
            .then_some(name)
    }
    fn copy_text(&self, value: &Value) -> Result<String> {
        let field = value["field"].as_str().ok_or("invalid")?;
        if value["world"].as_u64() != Some(self.world) {
            return Err("invalid");
        }
        if field == "creature" {
            return self
                .creature_name(value)
                .map(str::to_owned)
                .ok_or("invalid");
        }
        let data = self.last["host"]
            .get(field)
            .and_then(Value::as_str)
            .ok_or("invalid")?;
        match field {
            "uid" if valid_uid(data) => {}
            "starCode" if valid_code(data) => {}
            "nick"
                if !data.trim().is_empty()
                    && data.chars().count() <= 16
                    && !data.chars().any(char::is_control) => {}
            _ => return Err("invalid"),
        }
        Ok(data.to_owned())
    }
    #[cfg(local_module)]
    fn accept(&mut self, data: &Value) -> Option<(u64, String)> {
        let Some(uid) = data["host"]["uid"].as_str().filter(|id| valid_uid(id)) else {
            self.reset();
            return None;
        };
        let changed = self.last["host"]["uid"] != uid;
        if changed {
            self.reset();
        }
        self.last = data.clone();
        self.last["type"] = "frame".into();
        if let Some(s) = data["host"]["starCode"].as_str().filter(|s| valid_code(s)) {
            self.code = Some(s.to_owned());
        }
        self.last["host"]["starCode"] = json!(self.code);
        if changed && self.code.is_none() {
            self.log("enhanced_panel_lookup");
            Some((self.world, uid.to_owned()))
        } else {
            None
        }
    }
    #[cfg(local_module)]
    fn resolve(&mut self, world: u64, uid: &str, code: Option<String>) -> bool {
        if self.world != world || self.last["host"]["uid"] != uid || self.code.is_some() {
            return false;
        }
        self.code = code.filter(|s| valid_code(s));
        self.log(if self.code.is_some() {
            "enhanced_panel_resolved"
        } else {
            "enhanced_panel_unavailable"
        });
        self.last["host"]["starCode"] = json!(self.code);
        self.code.is_some()
    }
}

fn valid_uid(s: &str) -> bool {
    s.len() == 9 && s != "000000000" && s.bytes().all(|b| b.is_ascii_digit())
}
fn valid_code(s: &str) -> bool {
    s.len() == 8
        && s.bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

fn allowed(session: u32) -> bool {
    #[cfg(local_module)]
    {
        crate::enhanced::panel_allowed(session)
    }
    #[cfg(not(local_module))]
    {
        let _ = session;
        false
    }
}

fn with_panel<T>(f: impl FnOnce(&mut Panel) -> Result<T>) -> Result<T> {
    let mut guard = PANEL.lock().map_err(|_| "window")?;
    f(guard.as_mut().ok_or("disabled")?)
}

fn main_only(window: &WebviewWindow) -> Result {
    if window.label() == "main" && !cfg!(feature = "update-test") {
        Ok(())
    } else {
        Err("disabled")
    }
}

pub(crate) fn restrict(
    handler: impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static {
    move |invoke| {
        let view = invoke.message.webview();
        if view.label() != "main"
            && (invoke.message.command() != "local_panel_action"
                || !view.label().starts_with("local-panel-"))
        {
            invoke.resolver.reject("disabled");
            return true;
        }
        handler(invoke)
    }
}

pub(crate) fn register(builder: tauri::Builder<Wry>) -> tauri::Builder<Wry> {
    builder.register_uri_scheme_protocol("localpanel", |ctx, request| {
        let file = with_panel(|p| {
            if ctx.webview_label() != p.label
                || request.method() != Method::GET
                || request.uri().query().is_some()
            {
                return Err("disabled");
            }
            Ok(match request.uri().path() {
                "/" => ("text/html; charset=utf-8", INDEX.to_owned()),
                "/bridge.js" => (
                    "text/javascript; charset=utf-8",
                    include_str!("local_panel/bridge.js").to_owned(),
                ),
                "/view.js" => ("text/javascript; charset=utf-8", p.files.script.clone()),
                "/view.css" => ("text/css; charset=utf-8", p.files.style.clone()),
                _ => return Err("invalid"),
            })
        });
        let status = if file.is_ok() { 200 } else { 404 };
        let (mime, body) = file.unwrap_or(("text/plain", String::new()));
        Response::builder()
            .status(status)
            .header("Content-Type", mime)
            .header("Cache-Control", "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .header("Content-Security-Policy", CSP)
            .body(body.into_bytes())
            .unwrap()
    })
}

fn tell_main(app: &AppHandle, open: bool, pinned: bool, reason: &str) {
    let _ = app.emit_to(
        "main",
        "local-panel-state",
        json!({"open":open,"pinned":pinned,"reason":reason}),
    );
}

fn forget(app: &AppHandle, label: &str, reason: &str) {
    let removed = PANEL.lock().ok().and_then(|mut slot| {
        if slot.as_ref().is_some_and(|p| p.label == label) {
            slot.take()
        } else {
            None
        }
    });
    if let Some(p) = removed {
        if let Some(mut layout) = p.layout {
            if let Some(h) = p.expanded_height {
                layout.height = h
            }
            if layout.save().is_none() {
                p.log("enhanced_panel_storage");
            }
        }
        tell_main(app, false, p.pinned, reason);
    }
}

fn close(app: &AppHandle, label: &str) {
    forget(app, label, "closed");
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.destroy();
    }
}

pub(crate) fn shutdown(app: &AppHandle) {
    if let Ok(label) = with_panel(|p| Ok(p.label.clone())) {
        close(app, &label)
    }
}

#[tauri::command]
pub(crate) async fn local_panel_available(window: WebviewWindow) -> bool {
    if main_only(&window).is_err() || !cfg!(local_module) {
        return false;
    }
    package::load().is_some()
}

#[tauri::command]
pub(crate) fn local_panel_hotkey(window: WebviewWindow, session: u32) -> Result<bool> {
    main_only(&window)?;
    hotkey::configure(window.app_handle(), session)
}

fn valid_catalog(value: &Value) -> bool {
    value.as_array().is_some_and(|rows| {
        !rows.is_empty()
            && rows.len() <= 4096
            && rows.iter().all(|row| {
                row["id"].as_u64().is_some_and(|id| id > 0)
                    && row["name"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 256)
                    && row["icon"].as_str().is_some_and(|s| {
                        s.is_empty()
                            || s.strip_prefix("http://planetimg.localhost/")
                                .is_some_and(|hash| {
                                    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                                })
                    })
            })
    })
}

#[tauri::command]
pub(crate) async fn local_panel_open(
    window: WebviewWindow,
    session: u32,
    pinned: bool,
    opacity: u8,
    catalog: Value,
) -> Result {
    main_only(&window)?;
    if !allowed(session) {
        return Err("disabled");
    }
    if !(50..=100).contains(&opacity) || !valid_catalog(&catalog) {
        return Err("invalid");
    }
    let files = package::load().ok_or("plugin")?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let label = format!("local-panel-{id}");
    let layout = Layout::initial(&window);
    {
        let mut slot = PANEL.lock().map_err(|_| "window")?;
        if slot.is_some() {
            return Err("window");
        }
        *slot = Some(Panel {
            id,
            start: Instant::now(),
            label: label.clone(),
            session,
            files,
            catalog,
            ready: false,
            sent_catalog: false,
            pinned,
            opacity,
            expanded_height: None,
            layout,
            sequence: 0,
            world: 0,
            code: None,
            last: waiting(),
        });
    }
    let app = window.app_handle().clone();
    if let Err(e) = build(&app, &label, pinned, layout) {
        close(&app, &label);
        return Err(e);
    }
    // A close or a grant change can race the asynchronous WebView2 creation.
    if !allowed(session) || with_panel(|p| Ok(p.id == id)) != Ok(true) {
        close(&app, &label);
        return Err("disabled");
    }
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Ok((true, ready, elapsed)) =
                with_panel(|p| Ok((p.id == id, p.ready, p.start.elapsed())))
            else {
                break;
            };
            if !allowed(session) || (!ready && elapsed >= Duration::from_secs(8)) {
                let _ = with_panel(|p| {
                    if p.id == id {
                        p.log(if ready {
                            "enhanced_panel_rejected"
                        } else {
                            "enhanced_panel_timeout"
                        });
                    }
                    Ok(())
                });
                forget(&app, &label, if ready { "revoked" } else { "timeout" });
                close(&app, &label);
                break;
            }
        }
    });
    Ok(())
}

// WebView2 windows sharing a profile need identical options. Keep the shared
// refresh timer running when the game sends the main window to the tray.
pub(crate) fn browser_args(app: &AppHandle) -> &'static str {
    static ARGS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ARGS.get_or_init(|| {
        let mut args = app
            .config()
            .app
            .windows
            .iter()
            .find(|w| w.label == "main")
            .and_then(|w| w.additional_browser_args.clone())
            .unwrap_or_default();
        if cfg!(local_module) && !cfg!(feature = "update-test") && package::load().is_some() {
            args.push_str(" --disable-background-timer-throttling");
        }
        args
    })
}

fn build(app: &AppHandle, label: &str, pinned: bool, layout: Option<Layout>) -> Result {
    let url = WebviewUrl::CustomProtocol(ORIGIN.parse().map_err(|_| "window")?);
    let builder = WebviewWindowBuilder::new(app, label, url);
    #[cfg(test)]
    let builder = builder.data_directory(std::env::temp_dir().join("panel-test-webview"));
    let w = builder
        .additional_browser_args(browser_args(app))
        .title("插件窗口")
        .inner_size(360., 690.)
        .min_inner_size(320., 400.)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(true)
        .always_on_top(pinned)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .disable_drag_drop_handler()
        .on_navigation(|u| matches!(u.as_str(), ORIGIN | "http://localpanel.localhost/"))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .map_err(|_| "window")?;
    if let Some(layout) = layout {
        layout.apply(&w)?;
    }
    let app = app.clone();
    let label = label.to_owned();
    w.on_window_event(move |event| match event {
        WindowEvent::Destroyed => forget(&app, &label, "closed"),
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            if let Some(s) = app
                .get_webview_window(&label)
                .as_ref()
                .and_then(Layout::current)
            {
                let _ = with_panel(|p| {
                    if p.label == label && s.width >= 319. && s.height >= 399. {
                        p.layout = Some(s);
                    }
                    Ok(())
                });
            }
        }
        _ => {}
    });
    Ok(())
}

#[tauri::command]
pub(crate) async fn local_panel_close(window: WebviewWindow) -> Result {
    main_only(&window)?;
    shutdown(window.app_handle());
    Ok(())
}

#[tauri::command]
pub(crate) async fn local_panel_wait(window: WebviewWindow, session: u32) -> Result {
    main_only(&window)?;
    deliver(window.app_handle(), session, |p| p.reset())
}

fn deliver(app: &AppHandle, session: u32, update: impl FnOnce(&mut Panel)) -> Result {
    if !allowed(session) {
        return Err("disabled");
    }
    let (label, script) = with_panel(|p| {
        if session != p.session {
            return Err("disabled");
        }
        update(p);
        Ok((p.label.clone(), p.update()))
    })?;
    if let Some(script) = script {
        let w = app.get_webview_window(&label).ok_or("window")?;
        w.eval(&script).map_err(|_| "window")?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn local_panel_set(
    window: WebviewWindow,
    session: u32,
    pinned: bool,
    opacity: u8,
) -> Result {
    main_only(&window)?;
    if !(50..=100).contains(&opacity) {
        return Err("invalid");
    }
    let label = with_panel(|p| {
        if p.session == session {
            Ok(p.label.clone())
        } else {
            Err("disabled")
        }
    })?;
    let panel = window.get_webview_window(&label).ok_or("window")?;
    pin(&panel, session, pinned, Some(opacity))
}

fn pin(window: &WebviewWindow, session: u32, pinned: bool, opacity: Option<u8>) -> Result {
    if !allowed(session) {
        return Err("disabled");
    }
    window.set_always_on_top(pinned).map_err(|_| "window")?;
    deliver(window.app_handle(), session, |p| {
        p.pinned = pinned;
        if let Some(value) = opacity {
            p.opacity = value
        }
    })?;
    tell_main(window.app_handle(), true, pinned, "pin");
    Ok(())
}

#[cfg(local_module)]
pub(crate) fn frame(window: &WebviewWindow, session: u32, value: &Value) {
    let app = window.app_handle().clone();
    let mut lookup = None;
    if deliver(&app, session, |p| {
        lookup = p.accept(value).map(|(world, uid)| (p.id, world, uid));
    })
    .is_err()
    {
        return;
    }
    if let Some((id, world, uid)) = lookup {
        tauri::async_runtime::spawn(async move {
            let code = crate::enhanced::qq::panel_code(session, &uid).await;
            if !allowed(session) {
                return;
            }
            let _ = deliver(&app, session, |p| {
                if p.id == id {
                    p.resolve(world, &uid, code);
                }
            });
        });
    }
}

#[tauri::command]
pub(crate) async fn local_panel_action(
    window: WebviewWindow,
    action: String,
    value: Value,
) -> Result {
    let session = with_panel(|p| {
        if window.label() != p.label {
            return Err("disabled");
        }
        Ok(p.session)
    })?;
    if action == "close" {
        close(window.app_handle(), window.label());
        return Ok(());
    }
    if !allowed(session) {
        return Err("disabled");
    }
    match action.as_str() {
        "ready" => {
            deliver(window.app_handle(), session, |p| {
                p.ready = true;
                p.sent_catalog = false;
            })?;
            if window.show().is_err() {
                close(window.app_handle(), window.label());
                return Err("window");
            }
            Ok(())
        }
        "pin" => pin(&window, session, value.as_bool().ok_or("invalid")?, None),
        "preferences" => {
            // Only forward a fixed outcome. The selection stays in the plugin's origin.
            let reason = match value.as_str() {
                Some("filters") => "filters",
                Some("saved") => "saved",
                Some("storage") => "storage",
                Some("unreadable") => "unreadable",
                _ => return Err("invalid"),
            };
            let pinned = with_panel(|p| Ok(p.pinned))?;
            tell_main(window.app_handle(), true, pinned, reason);
            Ok(())
        }
        "drag" => window.start_dragging().map_err(|_| "window"),
        "collapse" => {
            let fold = value.as_bool().ok_or("invalid")?;
            let now = Layout::current(&window).ok_or("window")?;
            let height = with_panel(|p| {
                if fold {
                    p.expanded_height.get_or_insert(now.height);
                    Ok(now.width + 96.)
                } else {
                    Ok(p.expanded_height.take().unwrap_or(now.height))
                }
            })?;
            layout::resize(&window, height)
        }
        "copy" => {
            let creature = value["field"] == "creature";
            let result = with_panel(|p| {
                if p.label != window.label() || p.session != session {
                    return Err("disabled");
                }
                p.copy_text(&value)
            })
            .and_then(|text| copy(&window, &text));
            let state = with_panel(|p| {
                if p.label != window.label() {
                    return Err("disabled");
                }
                p.log(match (creature, result) {
                    (true, Ok(())) => "enhanced_panel_creature_copy",
                    (true, Err("invalid")) => "enhanced_panel_creature_invalid",
                    (true, Err(_)) => "enhanced_panel_creature_copy_failed",
                    (false, Ok(())) => "enhanced_panel_copy",
                    (false, Err(_)) => "enhanced_panel_copy_failed",
                });
                Ok(p.pinned)
            });
            if let (true, Ok(pinned)) = (creature, state) {
                let reason = if result.is_ok() {
                    "creature_copied"
                } else {
                    "creature_copy_failed"
                };
                tell_main(window.app_handle(), true, pinned, reason);
            }
            result
        }
        _ => Err("invalid"),
    }
}

// Windows takes ownership only upon a successful SetClipboardData call.
fn copy(window: &WebviewWindow, text: &str) -> Result {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
    };
    let hwnd = window.hwnd().map_err(|_| "window")?.0;
    let data: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        if mem.is_null() {
            return Err("clipboard");
        }
        let ptr = GlobalLock(mem);
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast(), data.len());
            GlobalUnlock(mem);
            if OpenClipboard(hwnd) != 0 {
                let ok = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
                CloseClipboard();
                if ok {
                    return Ok(());
                }
            }
        }
        GlobalFree(mem);
    }
    Err("clipboard")
}
