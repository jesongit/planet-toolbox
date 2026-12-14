use std::{
    cell::{Cell, OnceCell},
    mem::size_of,
    ptr::{null, null_mut},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::WebviewWindow;
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::Diagnostics::ToolHelp::*,
        UI::WindowsAndMessaging::*,
    },
};

const FOREGROUND: &str = "请切换到星布谷地游戏窗口后重试";
const OBSCURED: &str = "请让游戏窗口完整显示，移开遮挡后重试";
const FAILED: &str = "无法截取游戏画面，请使用窗口或无边框模式重试";

fn game_name(path: &[u16]) -> bool {
    const GAME: &[u8] = b"PetitPlanet.exe";
    let name = path
        .rsplit(|&ch| ch == b'\\' as u16)
        .next()
        .unwrap_or_default();
    name.len() == GAME.len()
        && name
            .iter()
            .zip(GAME)
            .all(|(&ch, &expected)| ch <= 127 && (ch as u8).eq_ignore_ascii_case(&expected))
}

unsafe fn process_is_game(pid: u32) -> Option<bool> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if process.is_null() {
        return None;
    }
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
    CloseHandle(process);
    if ok == 0 {
        return None;
    }
    Some(game_name(&path[..len as usize]))
}

unsafe fn is_game(pid: u32) -> bool {
    if let Some(matches) = process_is_game(pid) {
        return matches;
    }
    // Keep the snapshot fallback for inaccessible processes or very long paths.
    let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if snapshot == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ok = Process32FirstW(snapshot, &mut entry);
    let mut found = false;
    while ok != 0 {
        if entry.th32ProcessID == pid {
            let end = entry
                .szExeFile
                .iter()
                .position(|&v| v == 0)
                .unwrap_or(entry.szExeFile.len());
            found = game_name(&entry.szExeFile[..end]);
            break;
        }
        ok = Process32NextW(snapshot, &mut entry);
    }
    CloseHandle(snapshot);
    found
}

unsafe fn cloaked(hwnd: HWND) -> bool {
    let mut flags = 0u32;
    DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        (&mut flags as *mut u32).cast(),
        4,
    ) >= 0
        && flags != 0
}

struct Visibility {
    game: HWND,
    rect: RECT,
    reached: bool,
    unlock_crop: Option<RECT>,
}

unsafe extern "system" fn check_above(hwnd: HWND, data: LPARAM) -> i32 {
    // EnumWindows is synchronous and visits top-level windows from front to back.
    let view = &mut *(data as *mut Visibility);
    if hwnd == view.game {
        view.reached = true;
        return 0;
    }
    if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || cloaked(hwnd) {
        return 1;
    }
    let mut bounds = RECT::default();
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        (&mut bounds as *mut RECT).cast(),
        size_of::<RECT>() as u32,
    ) < 0
        && GetWindowRect(hwnd, &mut bounds) == 0
    {
        return 0;
    }
    let mut overlap = RECT::default();
    // Only the capture-excluded automatic result may pass the full-client
    // check. Actions still verify the game under the pointer separately.
    if excluded_unlock_result(hwnd) {
        return 1;
    }
    // Other non-interactive toasts are safe only outside a scoped scan.
    if let Some(crop) = &view.unlock_crop {
        if AUTO_TOAST.load(std::sync::atomic::Ordering::Acquire) == hwnd
            && IntersectRect(&mut overlap, &bounds, crop) == 0
        {
            return 1;
        }
    }
    (IntersectRect(&mut overlap, &bounds, &view.rect) == 0) as i32
}

pub(crate) unsafe fn visible_client(game: HWND, pid: u32) -> Result<RECT, &'static str> {
    checked_client(game, pid, None)
}

pub(crate) unsafe fn visible_unlock_client(
    game: HWND,
    pid: u32,
    crop: fn(RECT) -> Option<RECT>,
) -> Result<RECT, &'static str> {
    checked_client(game, pid, Some(crop))
}

pub(crate) unsafe fn checked_client(
    game: HWND,
    pid: u32,
    crop: Option<fn(RECT) -> Option<RECT>>,
) -> Result<RECT, &'static str> {
    let mut current = 0;
    GetWindowThreadProcessId(game, &mut current);
    if game != GetForegroundWindow()
        || current != pid
        || IsWindowVisible(game) == 0
        || IsIconic(game) != 0
        || cloaked(game)
    {
        return Err(FOREGROUND);
    }
    let mut rect = RECT::default();
    let mut pt = POINT::default();
    if GetClientRect(game, &mut rect) == 0
        || ClientToScreen(game, &mut pt) == 0
        || rect.right <= 0
        || rect.bottom <= 0
    {
        return Err(FAILED);
    }
    OffsetRect(&mut rect, pt.x, pt.y);
    let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut clipped = RECT::default();
    if GetMonitorInfoW(monitor, &mut info) == 0
        || IntersectRect(&mut clipped, &rect, &info.rcMonitor) == 0
        || EqualRect(&clipped, &rect) == 0
    {
        return Err(OBSCURED);
    }
    let mut view = Visibility {
        game,
        rect,
        reached: false,
        unlock_crop: crop.and_then(|clip| clip(rect)),
    };
    EnumWindows(Some(check_above), (&mut view as *mut Visibility) as LPARAM);
    if !view.reached || GetForegroundWindow() != game {
        return Err(OBSCURED);
    }
    Ok(rect)
}

fn capture_size(rect: RECT) -> Result<(i32, i32), &'static str> {
    const INVALID: &str = "截图分辨率过大";
    let width = rect.right.checked_sub(rect.left).ok_or(INVALID)?;
    let height = rect.bottom.checked_sub(rect.top).ok_or(INVALID)?;
    if width <= 0 || height <= 0 || i64::from(width) * i64::from(height) > 33_554_432 {
        return Err(INVALID);
    }
    Ok((width, height))
}

fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

// Raw GDI handles keep the owning worker and its capture buffer !Send + !Sync.
struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u8,
    size: (i32, i32),
}

impl Dib {
    unsafe fn new(source: HDC, size: (i32, i32)) -> Result<Self, &'static str> {
        let mut dib = Self {
            dc: CreateCompatibleDC(source),
            bitmap: null_mut(),
            old: null_mut(),
            pixels: null_mut(),
            size,
        };
        if dib.dc.is_null() {
            return Err(FAILED);
        }
        let mut pixels = null_mut();
        dib.bitmap = CreateDIBSection(
            source,
            &bitmap_info(size.0, size.1),
            DIB_RGB_COLORS,
            &mut pixels,
            null_mut(),
            0,
        );
        if dib.bitmap.is_null() || pixels.is_null() {
            return Err(FAILED);
        }
        let old = SelectObject(dib.dc, dib.bitmap);
        if old.is_null() || old == INVALID_HANDLE_VALUE {
            return Err(FAILED);
        }
        dib.old = old;
        dib.pixels = pixels.cast();
        Ok(dib)
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.dc.is_null() {
                let deleted = DeleteDC(self.dc);
                debug_assert_ne!(deleted, 0);
            }
            if !self.bitmap.is_null() {
                let deleted = DeleteObject(self.bitmap);
                debug_assert_ne!(deleted, 0);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct ScreenDib(Option<Dib>);

impl ScreenDib {
    /// Borrow tightly packed top-down BGRX until the next mutable borrow.
    /// The caller must validate the foreground game and visible region before
    /// capture and again before using the result for any action.
    pub(crate) unsafe fn capture(&mut self, rect: RECT) -> Result<&[u8], &'static str> {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err(FAILED);
        }
        let result = self.copy_from(screen, rect);
        ReleaseDC(null_mut(), screen);
        result
    }

    unsafe fn copy_from(&mut self, source: HDC, rect: RECT) -> Result<&[u8], &'static str> {
        let size = capture_size(rect)?;
        // Unlock scans sometimes extend the same strip upward. Keep the larger
        // height, but always match the width exactly to preserve the row stride.
        if self
            .0
            .as_ref()
            .is_none_or(|dib| dib.size.0 != size.0 || dib.size.1 < size.1)
        {
            self.0 = None;
            self.0 = Some(Dib::new(source, size)?);
        }
        let dib = self.0.as_ref().ok_or(FAILED)?;
        let copied = BitBlt(
            dib.dc,
            0,
            0,
            size.0,
            size.1,
            source,
            rect.left,
            rect.top,
            SRCCOPY | CAPTUREBLT,
        );
        if GdiFlush() == 0 || copied == 0 {
            // Discard even a previously successful surface if the device changed.
            self.0 = None;
            return Err(FAILED);
        }
        // The full surface was written and flushed. Only this worker has the DC,
        // and the exclusive borrow prevents reuse or deletion while reading.
        Ok(std::slice::from_raw_parts(
            dib.pixels,
            (size.0 * size.1 * 4) as usize,
        ))
    }
}

pub(crate) unsafe fn read_screen(rect: RECT) -> Result<Vec<u8>, &'static str> {
    let (width, height) = capture_size(rect)?;
    let size = (width * height * 4) as usize;
    let mut result = Vec::with_capacity(8 + size);
    result.extend_from_slice(&(width as u32).to_le_bytes());
    result.extend_from_slice(&(height as u32).to_le_bytes());
    let info = bitmap_info(width, height);
    let screen = GetDC(null_mut());
    if screen.is_null() {
        return Err(FAILED);
    }
    let dc = CreateCompatibleDC(screen);
    let mut pixels = null_mut();
    let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
    let mut copied = false;
    if !dc.is_null() && !bmp.is_null() && !pixels.is_null() {
        let old = SelectObject(dc, bmp);
        if !old.is_null() {
            copied = BitBlt(
                dc,
                0,
                0,
                width,
                height,
                screen,
                rect.left,
                rect.top,
                SRCCOPY | CAPTUREBLT,
            ) != 0
                && GdiFlush() != 0;
            if copied {
                // A 32-bit top-down DIB has no row padding. Copy before freeing the HBITMAP.
                result.extend_from_slice(std::slice::from_raw_parts(pixels.cast::<u8>(), size));
            }
            SelectObject(dc, old);
        }
    }
    if !bmp.is_null() {
        DeleteObject(bmp);
    }
    if !dc.is_null() {
        DeleteDC(dc);
    }
    ReleaseDC(null_mut(), screen);
    if !copied {
        return Err(FAILED);
    }
    for pixel in result[8..].chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Ok(result)
}

pub(crate) unsafe fn foreground_game() -> Option<(HWND, u32)> {
    let game = GetForegroundWindow();
    let mut pid = 0;
    (!game.is_null() && GetWindowThreadProcessId(game, &mut pid) != 0 && is_game(pid))
        .then_some((game, pid))
}

pub fn game_foreground() -> bool {
    unsafe { foreground_game().is_some() }
}

pub(crate) fn hide_for_cooking(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    unsafe {
        dismiss();
        app.get_webview_window("main")
            .and_then(|w| w.hwnd().ok())
            .is_some_and(|w| {
                IsIconic(w.0) == 0 && IsWindowVisible(w.0) != 0 && ShowWindow(w.0, SW_HIDE) != 0
            })
    }
}
pub(crate) fn restore_after_cooking(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(hwnd) = app.get_webview_window("main").and_then(|w| w.hwnd().ok()) {
        unsafe {
            ShowWindow(hwnd.0, SW_SHOWNA);
        }
    }
}

pub fn capture(window: &WebviewWindow) -> Result<Vec<u8>, &'static str> {
    // Synchronous Tauri commands run on the window thread, as do the notice timers.
    unsafe {
        let (game, pid) = foreground_game().ok_or(FOREGROUND)?;
        dismiss();
        let reminder = visible_reminder().filter(|&hwnd| ShowWindow(hwnd, SW_HIDE) != 0);
        let hidden = window.hwnd().ok().filter(|w| {
            IsIconic(w.0) == 0 && IsWindowVisible(w.0) != 0 && ShowWindow(w.0, SW_HIDE) != 0
        });
        let result = (|| {
            if DwmFlush() < 0 {
                return Err(FAILED);
            }
            let rect = visible_client(game, pid)?;
            let data = read_screen(rect)?;
            if EqualRect(&rect, &visible_client(game, pid)?) == 0 {
                return Err(OBSCURED);
            }
            Ok(data)
        })();
        if let Some(w) = hidden {
            ShowWindow(w.0, SW_SHOWNA);
        }
        if let Some(hwnd) = reminder.filter(|&hwnd| visible_reminder() == Some(hwnd)) {
            ShowWindow(hwnd, SW_SHOWNA);
        }
        result
    }
}

#[derive(Clone, Copy)]
enum Reminder {
    Waiting { deadline: u64, timer: usize },
    Visible { deadline: u64, hwnd: HWND },
}

thread_local! {
    static CONFIRM: OnceCell<Box<dyn Fn(u64) -> bool>> = const { OnceCell::new() };
    static NOTICE: Cell<HWND> = const { Cell::new(null_mut()) };
    static CAPTURE_NOTICE: Cell<Option<u32>> = const { Cell::new(None) };
    static REMINDER: Cell<Option<Reminder>> = const { Cell::new(None) };
}

pub fn on_confirm(handler: impl Fn(u64) -> bool + 'static) {
    CONFIRM.with(|slot| {
        slot.get_or_init(|| Box::new(handler));
    });
}

fn visible_reminder() -> Option<HWND> {
    match REMINDER.get() {
        Some(Reminder::Visible { hwnd, .. }) => Some(hwnd),
        _ => None,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn show_reminder(deadline: u64) -> Result<Reminder, String> {
    let hwnd = create_notice(notice_anchor(), "肥料发酵好了\n点击关闭提醒", true)
        .ok_or("无法显示肥料发酵提醒")?;
    Ok(Reminder::Visible { deadline, hwnd })
}

pub fn fertilizer_set(deadline: Option<u64>) -> Result<(), String> {
    // Prepare the replacement first so a resource error leaves the old reminder intact.
    let next = match deadline {
        None => None,
        Some(deadline) if deadline <= now_ms() => Some(show_reminder(deadline)?),
        Some(deadline) => {
            // Check wall time after sleep or clock changes, even for long deadlines.
            let timer = unsafe { SetTimer(null_mut(), 0, 500, Some(check_deadline)) };
            if timer == 0 {
                return Err("无法启动肥料发酵计时".into());
            }
            Some(Reminder::Waiting { deadline, timer })
        }
    };
    unsafe {
        match REMINDER.replace(next) {
            Some(Reminder::Waiting { timer, .. }) => {
                KillTimer(null_mut(), timer);
            }
            Some(Reminder::Visible { hwnd, .. }) => {
                DestroyWindow(hwnd);
            }
            None => {}
        }
        separate_notices();
        #[cfg(not(test))]
        if let Some(hwnd) = visible_reminder() {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
    Ok(())
}

unsafe extern "system" fn check_deadline(_: HWND, _: u32, id: usize, _: u32) {
    if let Some(Reminder::Waiting { deadline, timer }) = REMINDER.get() {
        if timer == id && deadline <= now_ms() {
            // A failed window creation leaves the timer armed to retry.
            let _ = fertilizer_set(Some(deadline));
        }
    }
}

fn confirm_reminder(hwnd: HWND) {
    let Some(Reminder::Visible {
        deadline,
        hwnd: current,
    }) = REMINDER.get()
    else {
        return;
    };
    if current == hwnd && CONFIRM.with(|slot| slot.get().is_some_and(|emit| emit(deadline))) {
        let _ = fertilizer_set(None);
    }
}

static AUTO_TOAST: std::sync::atomic::AtomicPtr<std::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(null_mut());
static UNLOCK_RESULT: std::sync::atomic::AtomicPtr<std::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(null_mut());

// Before Windows 10 2004 the same affinity behaves like WDA_MONITOR, painting
// a black rectangle into GDI captures. Fail closed on those systems.
fn supports_exclusion() -> bool {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    unsafe { RtlGetVersion(&mut info) == 0 && info.dwBuildNumber >= 19041 }
}

unsafe fn excluded_unlock_result(hwnd: HWND) -> bool {
    use std::sync::atomic::Ordering::Acquire;
    if hwnd.is_null() || UNLOCK_RESULT.load(Acquire) != hwnd || AUTO_TOAST.load(Acquire) != hwnd {
        return false;
    }
    let mut pid = 0;
    let mut affinity = 0;
    let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
    GetWindowThreadProcessId(hwnd, &mut pid) != 0
        && pid == std::process::id()
        && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & style == style
        && GetWindowDisplayAffinity(hwnd, &mut affinity) != 0
        && affinity == WDA_EXCLUDEFROMCAPTURE
        && UNLOCK_RESULT.load(Acquire) == hwnd
}

pub(super) fn capture_progress(anchor: NoticeAnchor, token: u32) {
    if show_notice(anchor, "正在识别…", 15000) {
        CAPTURE_NOTICE.set(Some(token));
    }
}

pub(super) fn dismiss_capture(token: u32) {
    if CAPTURE_NOTICE.get() == Some(token) {
        unsafe { dismiss() };
    }
}

unsafe fn dismiss() {
    CAPTURE_NOTICE.set(None);
    UNLOCK_RESULT.store(null_mut(), std::sync::atomic::Ordering::Release);
    AUTO_TOAST.store(null_mut(), std::sync::atomic::Ordering::Release);
    let hwnd = NOTICE.replace(null_mut());
    if !hwnd.is_null() {
        KillTimer(hwnd, 1);
        DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn expired(hwnd: HWND, _: u32, _: usize, _: u32) {
    if NOTICE.get() == hwnd {
        dismiss();
    }
}

unsafe fn notice_font(dpi: i32) -> HFONT {
    CreateFontW(
        -18 * dpi / 96,
        0,
        0,
        0,
        500,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        w!("Microsoft YaHei UI"),
    )
}

unsafe extern "system" fn paint_notice(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if visible_reminder() == Some(hwnd) {
        match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            WM_LBUTTONUP => {
                confirm_reminder(hwnd);
                return 0;
            }
            WM_CLOSE => return 0,
            _ => {}
        }
    } else if msg == WM_NCHITTEST {
        return HTTRANSPARENT as LRESULT;
    }
    if msg != WM_PAINT {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut rect = RECT::default();
    GetClientRect(hwnd, &mut rect);
    let brush = CreateSolidBrush(0x0038322c);
    FillRect(dc, &rect, brush);
    DeleteObject(brush);
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let border = CreateSolidBrush(0x0078c6eb);
    let thickness = 2 * dpi / 96;
    let outline = CreateRoundRectRgn(
        0,
        0,
        rect.right + 1,
        rect.bottom + 1,
        26 * dpi / 96,
        26 * dpi / 96,
    );
    FrameRgn(dc, outline, border, thickness, thickness);
    DeleteObject(outline);
    DeleteObject(border);
    let font = notice_font(dpi);
    let old = SelectObject(dc, font);
    SetTextColor(dc, 0x00ffffff);
    SetBkMode(dc, TRANSPARENT as i32);
    let pad_y = (14 * dpi / 96).min(((rect.bottom - 22 * dpi / 96) / 2).max(0));
    InflateRect(&mut rect, -20 * dpi / 96, -pad_y);
    let mut buf = [0u16; 1025];
    let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    let lines = &buf[..len as usize];
    let count = 1 + lines.iter().filter(|&&c| c == 10).count() as i32;
    let line_height = (rect.bottom - rect.top) / count;
    for line in lines.split(|&c| c == 10) {
        rect.bottom = rect.top + line_height;
        DrawTextW(
            dc,
            line.as_ptr(),
            line.len() as i32,
            &mut rect,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        rect.top = rect.bottom;
    }
    SelectObject(dc, old);
    DeleteObject(font);
    EndPaint(hwnd, &paint);
    0
}

// Carry the source monitor through asynchronous image processing, without
// borrowing a window handle or sampling the changing foreground a second time.
#[derive(Clone, Copy)]
pub(crate) struct NoticeAnchor(usize);

pub(crate) fn notice_anchor() -> NoticeAnchor {
    unsafe {
        NoticeAnchor(MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) as usize)
    }
}

unsafe fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info)
}

fn notice_position(info: &MONITORINFO, width: i32, height: i32) -> (i32, i32) {
    let screen = info.rcMonitor;
    let work = info.rcWork;
    // Do all rounding relative to this screen, including on negative-origin monitors.
    let x = screen.left + (screen.right - screen.left - width) / 2;
    let y = screen.top
        + ((screen.bottom - screen.top) as f64 * 0.381966 - height as f64 / 2.).round() as i32;
    (
        x.clamp(work.left, (work.right - width).max(work.left)),
        y.clamp(work.top, (work.bottom - height).max(work.top)),
    )
}

// Keep the clickable reminder stationary. A noninteractive toast temporarily
// moves below it (above if necessary), then returns when the reminder closes.
fn toast_position(
    info: &MONITORINFO,
    width: i32,
    height: i32,
    fixed: Option<RECT>,
    gap: i32,
) -> (i32, i32) {
    let (x, y) = notice_position(info, width, height);
    let Some(r) =
        fixed.filter(|r| r.left < x + width && x < r.right && r.top < y + height && y < r.bottom)
    else {
        return (x, y);
    };
    if r.bottom + gap + height <= info.rcWork.bottom {
        (x, r.bottom + gap)
    } else if r.top - gap - height >= info.rcWork.top {
        (x, r.top - gap - height)
    } else {
        (
            x,
            (r.bottom + gap)
                .min(info.rcWork.bottom - height)
                .max(info.rcWork.top),
        )
    }
}

unsafe fn separate_notices() {
    let notice = NOTICE.get();
    let mut popup = RECT::default();
    if notice.is_null() || GetWindowRect(notice, &mut popup) == 0 {
        return;
    }
    let Some(info) = monitor_info(MonitorFromWindow(notice, MONITOR_DEFAULTTONEAREST)) else {
        return;
    };
    let fixed = visible_reminder().and_then(|hwnd| {
        let mut r = RECT::default();
        (GetWindowRect(hwnd, &mut r) != 0).then_some(r)
    });
    let gap = 8 * GetDpiForWindow(notice).max(96) as i32 / 96;
    let (x, y) = toast_position(
        &info,
        popup.right - popup.left,
        popup.bottom - popup.top,
        fixed,
        gap,
    );
    if (x, y) != (popup.left, popup.top) {
        SetWindowPos(
            notice,
            null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
        );
    }
}

// The first newline separates the title. Limit the window text without splitting
// surrogate pairs; the full result stays available in the toolbox settings.
fn notice_text(message: &str) -> Vec<u16> {
    let mut text = String::new();
    let mut breaks = 0;
    for (index, c) in message
        .chars()
        .filter(|c| !matches!(c, '\0' | '\r'))
        .enumerate()
    {
        if index == 511 {
            text.push('…');
            break;
        }
        if c == '\n' {
            // Keep the full shop receipt while bounding arbitrary notice height.
            text.push(if breaks < 16 { '\n' } else { ' ' });
            breaks += 1;
        } else {
            text.push(c);
        }
    }
    text.encode_utf16().chain([0]).collect()
}

fn create_notice(anchor: NoticeAnchor, message: &str, reminder: bool) -> Option<HWND> {
    let text = notice_text(message);
    unsafe {
        let mut monitor = anchor.0 as HMONITOR;
        let info = monitor_info(monitor).or_else(|| {
            // The original monitor may have been unplugged during a save.
            monitor = notice_anchor().0 as HMONITOR;
            monitor_info(monitor)
        })?;
        let area = info.rcWork;
        let (mut horizontal, mut vertical) = (96, 96);
        let dpi =
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut horizontal, &mut vertical) >= 0 {
                horizontal.max(96) as i32
            } else {
                96
            };
        let px = |v: i32| v * dpi / 96;
        let max_width = (area.right - area.left - px(36)).max(1);
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let font = notice_font(dpi);
        let old = SelectObject(dc, font);
        let mut content_width = 0;
        let mut content_height = 0;
        for line in text[..text.len() - 1].split(|&c| c == 10) {
            let mut measure = RECT::default();
            DrawTextW(
                dc,
                line.as_ptr(),
                line.len() as i32,
                &mut measure,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            content_width = content_width.max(measure.right);
            content_height += measure.bottom.max(px(22)) + px(2);
        }
        SelectObject(dc, old);
        ReleaseDC(null_mut(), dc);
        DeleteObject(font);
        let width = (content_width + px(44)).max(px(196)).min(max_width);
        let height = (content_height + px(30)).min(area.bottom - area.top);
        let class = WNDCLASSW {
            lpszClassName: w!("PlanetToolboxCodexNotice"),
            hInstance: GetModuleHandleW(null()),
            lpfnWndProc: Some(paint_notice),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let (x, y) = notice_position(&info, width, height);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE
                | WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | if reminder {
                    0
                } else {
                    WS_EX_LAYERED | WS_EX_TRANSPARENT
                },
            class.lpszClassName,
            text.as_ptr(),
            WS_POPUP,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        // Layered + WS_EX_TRANSPARENT passes clicks across process boundaries.
        // The notice remains fully opaque to the user and to screen capture.
        if !reminder && SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
            DestroyWindow(hwnd);
            return None;
        }
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, px(26), px(26));
        if SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        Some(hwnd)
    }
}

// Synchronous Tauri commands execute on the window thread that owns NOTICE,
// REMINDER and their timers. Workers must dispatch here via run_on_main_thread.
#[tauri::command]
pub(crate) fn toolbox_notice(window: WebviewWindow, message: String) -> bool {
    window.label() == "main"
        && !message.trim().is_empty()
        && show_notice(notice_anchor(), &message, 2300)
}

pub fn notice(message: &str, duration: u32) {
    notice_at(notice_anchor(), message, duration)
}
pub(crate) fn unlock_notice(message: &str) -> bool {
    if CAPTURE_NOTICE.get().is_some() {
        return false;
    }
    // Keep the settings-page result even if Windows cannot create a toast.
    let _ = show_result(notice_anchor(), message, 5500, true);
    true
}
pub(crate) fn food_notice(message: &str) {
    notice(message, 1600)
}
pub(crate) fn notice_at(anchor: NoticeAnchor, message: &str, duration: u32) {
    let _ = show_notice(anchor, message, duration);
}
fn show_notice(anchor: NoticeAnchor, message: &str, duration: u32) -> bool {
    show_result(anchor, message, duration, false)
}
fn show_result(anchor: NoticeAnchor, message: &str, duration: u32, unlock: bool) -> bool {
    unsafe {
        let Some(hwnd) = create_notice(anchor, message, false) else {
            return false;
        };
        dismiss();
        NOTICE.set(hwnd);
        AUTO_TOAST.store(hwnd, std::sync::atomic::Ordering::Release);
        if unlock
            && supports_exclusion()
            && SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
        {
            UNLOCK_RESULT.store(hwnd, std::sync::atomic::Ordering::Release);
        }
        if SetTimer(hwnd, 1, duration, Some(expired)) == 0 {
            dismiss();
            return false;
        }
        separate_notices();
        #[cfg(not(test))]
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dib_game_check_uses_exact_executable_name() {
        for (name, expected) in [
            ("PETITplanet.EXE", true),
            (r"D:\游戏\PetitPlanet.exe", true),
            (r"C:\PetitPlanet.exe\other.exe", false),
            ("PetitPlanet.exe.bak", false),
            ("aPetitPlanet.exe", false),
            ("PetitPlanet.exe ", false),
            ("ŐetitPlanet.exe", false),
        ] {
            assert_eq!(
                game_name(&name.encode_utf16().collect::<Vec<_>>()),
                expected
            );
        }
        unsafe {
            assert_eq!(process_is_game(std::process::id()), Some(false));
            assert_eq!(process_is_game(0), None);
            assert!(!is_game(0));
        }
    }

    #[test]
    fn dib_rejects_bad_sizes() {
        let mut rect = RECT {
            left: -8192,
            top: -4096,
            right: 0,
            bottom: 0,
        };
        assert_eq!(capture_size(rect), Ok((8192, 4096)));
        for (left, top) in [
            (-8193, -4096),
            (0, -1),
            (-1, 1),
            (i32::MIN, -1),
            (-1, i32::MIN),
        ] {
            rect.left = left;
            rect.top = top;
            assert!(capture_size(rect).is_err());
        }
    }

    #[test]
    fn dib_offscreen_pixels_reuse_resize_failure_and_drop() {
        unsafe {
            let source = Dib::new(null_mut(), (11, 9)).unwrap();
            let mut reader = ScreenDib::default();
            let mut rect = RECT {
                left: 2,
                top: 1,
                right: 9,
                bottom: 9,
            };
            let mut previous = null_mut();
            for (frame, width, height) in [(1, 7, 8), (2, 7, 3), (3, 7, 8), (4, 5, 6), (5, 5, 8)] {
                rect.right = rect.left + width;
                rect.bottom = rect.top + height;
                for y in 0..9 {
                    for x in 0..11 {
                        let rgb = frame | (x << 8) | (y << 16);
                        assert_ne!(SetPixelV(source.dc, x, y, rgb as u32), 0);
                    }
                }
                let bytes = reader.copy_from(source.dc, rect).unwrap();
                assert_eq!(bytes.len(), (width * height * 4) as usize);
                for (i, pixel) in bytes.chunks_exact(4).enumerate() {
                    let x = rect.left + i as i32 % width;
                    let y = rect.top + i as i32 / width;
                    assert_eq!(&pixel[..3], &[y as u8, x as u8, frame as u8]);
                }
                let bitmap = reader.0.as_ref().unwrap().bitmap;
                if frame == 2 || frame == 3 {
                    assert_eq!(bitmap, previous);
                } else if frame > 1 {
                    assert_ne!(bitmap, previous);
                }
                previous = bitmap;
            }
            assert!(reader.copy_from(null_mut(), rect).is_err());
            assert!(reader.0.is_none());
            assert_ne!(PatBlt(source.dc, 0, 0, 11, 9, BLACKNESS), 0);
            let recovered = reader.copy_from(source.dc, rect).unwrap();
            assert!(recovered.chunks_exact(4).all(|pixel| pixel[..3] == [0; 3]));
        }
    }

    #[test]
    #[ignore = "offscreen GDI microbenchmark"]
    fn dib_offscreen_benchmark() {
        use std::{hint::black_box, time::Instant};
        unsafe {
            let source = Dib::new(null_mut(), (2560, 1440)).unwrap();
            assert_ne!(PatBlt(source.dc, 0, 0, 2560, 1440, WHITENESS), 0);
            use windows_sys::Win32::System::Threading::{
                GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS,
            };
            let count = || GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
            let before = count();
            for (right, bottom) in [(2560, 1440), (640, 720)] {
                let rect = RECT {
                    right,
                    bottom,
                    ..Default::default()
                };
                let mut reader = ScreenDib::default();
                assert_eq!(reader.copy_from(source.dc, rect).unwrap()[0], 255);
                for reuse in [false, true] {
                    let mut samples = Vec::new();
                    for _ in 0..101 {
                        let start = Instant::now();
                        if reuse {
                            black_box(reader.copy_from(source.dc, rect).unwrap());
                        } else {
                            let mut once = ScreenDib::default();
                            black_box(once.copy_from(source.dc, rect).unwrap().to_vec());
                        }
                        samples.push(start.elapsed());
                    }
                    samples.sort_unstable();
                    eprintln!(
                        "{right}x{bottom} reuse={reuse} p50={:?} p95={:?}",
                        samples[50], samples[95]
                    );
                }
            }
            assert_ne!(GdiFlush(), 0);
            eprintln!("process GDI handles before={before} after={}", count());
        }
    }

    #[test]
    fn notifications_use_screen_centre_and_golden_section_at_any_scale() {
        for (left, top, w, h) in [
            (0, 0, 2560, 1440),
            (-1920, -1080, 1920, 1080),
            (2560, -400, 1365, 769),
            (0, 0, 3840, 2160),
        ] {
            let screen = RECT {
                left,
                top,
                right: left + w,
                bottom: top + h,
            };
            let work = RECT {
                left: left + 70,
                top: top + 48,
                bottom: top + h - 80,
                ..screen
            };
            let info = MONITORINFO {
                rcMonitor: screen,
                rcWork: work,
                ..Default::default()
            };
            for (width, height) in [(401, 55), (600, 125), (800, 170)] {
                let (x, y) = notice_position(&info, width, height);
                assert!((2 * (x - left) + width - w).abs() <= 1);
                assert!(((y - top) as f64 + height as f64 / 2. - h as f64 * 0.381966).abs() <= 0.5);
            }
            assert_eq!(
                notice_position(&info, w - 70, h - 128),
                (work.left, work.top)
            );
        }
    }

    #[test]
    fn toast_avoids_only_an_overlapping_reminder_and_recentres_on_dismissal() {
        let screen = RECT {
            left: -2560,
            top: -1440,
            right: 0,
            bottom: 0,
        };
        let info = MONITORINFO {
            rcMonitor: screen,
            rcWork: screen,
            ..Default::default()
        };
        let (x, y) = notice_position(&info, 400, 80);
        assert_eq!((x, y), (-1480, -930));
        let fixed = RECT {
            left: x,
            top: y,
            right: x + 400,
            bottom: y + 80,
        };
        assert_eq!(toast_position(&info, 400, 80, Some(fixed), 16), (x, y + 96));
        let other = RECT {
            left: 0,
            right: 400,
            ..fixed
        };
        assert_eq!(toast_position(&info, 400, 80, Some(other), 16), (x, y));
        assert_eq!(toast_position(&info, 400, 80, None, 16), (x, y));
    }

    #[test]
    fn notification_text_preserves_receipt_lines_and_marks_truncation() {
        let text = notice_text("标题\r\n甲\n乙\0");
        assert_eq!(String::from_utf16(&text).unwrap(), "标题\n甲\n乙\0");
        let long = notice_text(&format!("标题\n{}", "🌱".repeat(600)));
        assert!(long.len() <= 1025);
        assert!(String::from_utf16(&long).unwrap().ends_with("…\0"));
    }

    #[test]
    fn cancelling_capture_only_dismisses_its_own_progress() {
        capture_progress(notice_anchor(), 12);
        assert!(!unlock_notice("过期的自动录入提示"));
        assert!(!unsafe { excluded_unlock_result(NOTICE.get()) });
        dismiss_capture(11);
        assert_eq!(CAPTURE_NOTICE.get(), Some(12));
        dismiss_capture(12);
        assert!(NOTICE.get().is_null());
        capture_progress(notice_anchor(), 13);
        notice("更新提示", 2300);
        dismiss_capture(13);
        assert!(!NOTICE.get().is_null());
        unsafe { dismiss() };
    }

    #[test]
    fn transient_notice_is_opaque_click_through_and_nonactivating() {
        let hwnd = create_notice(notice_anchor(), "提示", false).unwrap();
        unsafe {
            let (mut alpha, mut flags) = (0, 0);
            let mask = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let configured = GetLayeredWindowAttributes(hwnd, null_mut(), &mut alpha, &mut flags);
            let hidden = IsWindowVisible(hwnd) == 0;
            DestroyWindow(hwnd);
            assert!(hidden);
            assert_eq!(style & mask, mask);
            assert_ne!(configured, 0);
            assert_eq!((alpha, flags), (255, LWA_ALPHA));
        }
    }

    #[test]
    fn temporary_result_and_fermentation_reminder_do_not_overlap() {
        for first in [true, false] {
            if first {
                fertilizer_set(Some(1)).unwrap();
            }
            notice("测试标题\n临时录入结果", 5500);
            if !first {
                fertilizer_set(Some(1)).unwrap();
            }
            unsafe {
                let mut reminder = RECT::default();
                let mut result = RECT::default();
                assert_ne!(GetWindowRect(visible_reminder().unwrap(), &mut reminder), 0);
                assert_ne!(GetWindowRect(NOTICE.get(), &mut result), 0);
                assert!(result.top >= reminder.bottom || result.bottom <= reminder.top);
                dismiss();
                assert!(visible_reminder().is_some());
            }
            fertilizer_set(None).unwrap();
        }
    }

    #[test]
    fn reschedule_and_clear_discard_old_timer_messages() {
        fertilizer_set(Some(u64::MAX)).unwrap();
        let Some(Reminder::Waiting { timer, .. }) = REMINDER.get() else {
            panic!()
        };
        let next = now_ms() + 60_000;
        fertilizer_set(Some(next)).unwrap();
        unsafe {
            check_deadline(null_mut(), WM_TIMER, timer, 0);
        }
        assert!(
            matches!(REMINDER.get(), Some(Reminder::Waiting { deadline, .. }) if deadline == next)
        );
        fertilizer_set(None).unwrap();
        unsafe {
            check_deadline(null_mut(), WM_TIMER, timer, 0);
        }
        assert!(REMINDER.get().is_none());
    }

    #[test]
    fn reminder_click_reports_original_deadline_and_dismisses() {
        let sent = std::rc::Rc::new(Cell::new(None));
        let output = sent.clone();
        on_confirm(move |deadline| {
            output.set(Some(deadline));
            true
        });
        let deadline = 1_798_000_000_123;
        REMINDER.set(Some(show_reminder(deadline).unwrap()));
        let hwnd = visible_reminder().unwrap();
        unsafe {
            SendMessageW(hwnd, WM_LBUTTONUP, 0, 0);
        }
        assert_eq!(sent.get(), Some(deadline));
        assert!(REMINDER.get().is_none());
    }

    #[test]
    fn reminder_accepts_clicks_without_activation_and_clear_destroys_it() {
        let reminder = show_reminder(42).unwrap();
        REMINDER.set(Some(reminder));
        let hwnd = visible_reminder().unwrap();
        unsafe {
            assert_eq!(
                SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0),
                MA_NOACTIVATE as LRESULT
            );
            assert_eq!(
                GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT),
                WS_EX_NOACTIVATE
            );
            dismiss();
            assert_eq!(visible_reminder(), Some(hwnd));
            fertilizer_set(None).unwrap();
            assert_eq!(IsWindow(hwnd), 0);
        }
    }
}
