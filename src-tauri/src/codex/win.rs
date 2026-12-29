use std::{
    cell::{Cell, OnceCell},
    mem::size_of,
    ptr::{null, null_mut},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::WebviewWindow;
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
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

pub(crate) mod island;
pub use island::{fertilizer_set, on_confirm};
mod obstruction;
pub(crate) mod reader;
mod wgc;
pub(crate) use obstruction::explain;
pub(crate) use reader::{Use as CaptureUse, WindowReader};
pub(crate) const FOREGROUND: &str = "请切换到星布谷地游戏窗口后重试";
pub(crate) const OBSCURED: &str = "有窗口与游戏重叠，请移开置顶窗口或关闭悬浮层";
pub(crate) const OFFSCREEN: &str = "游戏画面超出单个屏幕，请完整移入同一台显示器";
pub(crate) const MOVED: &str = "游戏窗口位置、大小或缩放已变化，请等窗口稳定后重试";
const UNVERIFIED: &str = "无法确认游戏窗口是否完整可见，请切回游戏后重试";
const FAILED: &str = "无法截取游戏画面，请使用窗口或无边框模式重试";

// 演练程序不匹配任何游戏进程。让 Release 构建也保留可供验收脚本核对的隔离标识。
#[cfg(all(feature = "update-test", not(test)))]
fn game_name(_: &[u16]) -> bool {
    std::hint::black_box(b"planet-toolbox/update-test/no-game-process/v1");
    false
}

#[cfg(not(all(feature = "update-test", not(test))))]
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

unsafe fn process_info<T>(pid: u32, inspect: impl FnOnce(&[u16]) -> T) -> Option<T> {
    query_process_info(pid, inspect).ok()
}

unsafe fn query_process_info<T>(
    pid: u32,
    inspect: impl FnOnce(&[u16]) -> T,
) -> Result<T, (&'static str, u32)> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if process.is_null() {
        return Err(("open_query", GetLastError()));
    }
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
    // CloseHandle can change the thread's last error.
    let error = (ok == 0).then(|| GetLastError());
    CloseHandle(process);
    if let Some(code) = error {
        return Err(("query_path", code));
    }
    Ok(inspect(&path[..len as usize]))
}

pub(crate) fn game_folder(pid: u32) -> Option<std::path::PathBuf> {
    game_folder_for(pid, crate::diagnostics::GameQuery::new("game_folder"))
}

pub(crate) fn game_folder_for(
    pid: u32,
    query: crate::diagnostics::GameQuery<'_>,
) -> Option<std::path::PathBuf> {
    unsafe { query_process_info(pid, |raw| checked_game_folder(raw, |image| query.verified_image(pid, image))) }
        .map_err(|(step, code)| (step, Some(code)))
        .and_then(|result| result.map_err(|step| (step, None)))
        .map_err(|(step, code)| query.failed(step, code))
        .ok()
}

fn checked_game_folder(raw: &[u16], verified: impl FnOnce(&std::path::Path)) -> Result<std::path::PathBuf, &'static str> {
    use std::os::windows::ffi::OsStringExt;
    if !game_name(raw) {
        return Err("image_mismatch");
    }
    let mut path = std::path::PathBuf::from(std::ffi::OsString::from_wide(raw));
    verified(&path);
    path.pop().then_some(path).ok_or("missing_parent")
}

unsafe fn is_game(pid: u32) -> bool {
    if let Some(matches) = process_info(pid, game_name) {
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
    overlap: bool,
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
    if IntersectRect(&mut overlap, &bounds, &view.rect) == 0 {
        return 1;
    }
    let outside = view
        .unlock_crop
        .is_some_and(|crop| IntersectRect(&mut RECT::default(), &bounds, &crop) == 0);
    if obstruction::safe_overlay(hwnd, outside) {
        return 1;
    }
    obstruction::record(hwnd, view.rect, overlap);
    view.overlap = true;
    0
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

unsafe fn client_on_screen(game: HWND) -> Result<RECT, &'static str> {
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
    Ok(rect)
}

pub(crate) unsafe fn checked_client(
    game: HWND,
    pid: u32,
    crop: Option<fn(RECT) -> Option<RECT>>,
) -> Result<RECT, &'static str> {
    obstruction::reset();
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
    let rect = client_on_screen(game)?;
    let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut clipped = RECT::default();
    if monitor.is_null() {
        return Err(OFFSCREEN);
    }
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return Err(UNVERIFIED);
    }
    if IntersectRect(&mut clipped, &rect, &info.rcMonitor) == 0 || EqualRect(&clipped, &rect) == 0 {
        return Err(OFFSCREEN);
    }
    let mut view = Visibility {
        game,
        rect,
        reached: false,
        overlap: false,
        unlock_crop: crop.and_then(|clip| clip(rect)),
    };
    EnumWindows(Some(check_above), (&mut view as *mut Visibility) as LPARAM);
    if GetForegroundWindow() != game {
        return Err(FOREGROUND);
    }
    if view.overlap {
        return Err(OBSCURED);
    }
    if !view.reached {
        return Err(UNVERIFIED);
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

unsafe fn read_screen(game: HWND, pid: u32, rect: RECT) -> Result<Vec<u8>, &'static str> {
    let (width, height) = capture_size(rect)?;
    let mut reader = WindowReader::default();
    let (raw, _) = reader.capture(game, rect, rect, CaptureUse::Manual, || {
        if EqualRect(&rect, &visible_client(game, pid)?) == 0 {
            Err(MOVED)
        } else {
            Ok(())
        }
    })?;
    let mut result = Vec::with_capacity(8 + raw.len());
    result.extend_from_slice(&(width as u32).to_le_bytes());
    result.extend_from_slice(&(height as u32).to_le_bytes());
    result.extend_from_slice(raw);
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
        island::dismiss();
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

pub fn capture(window: &WebviewWindow) -> Result<Vec<u8>, String> {
    capture_frame(window).map_err(|reason| explain(reason).into_owned())
}

pub(super) fn capture_frame(window: &WebviewWindow) -> Result<Vec<u8>, &'static str> {
    // Synchronous Tauri commands run on the window thread, as do the notice timers.
    unsafe {
        let (game, pid) = foreground_game().ok_or(FOREGROUND)?;
        let _overlay = island::hide_for_capture();
        let hidden = window.hwnd().ok().filter(|w| {
            IsIconic(w.0) == 0 && IsWindowVisible(w.0) != 0 && ShowWindow(w.0, SW_HIDE) != 0
        });
        let result = (|| {
            if DwmFlush() < 0 {
                return Err(FAILED);
            }
            let rect = visible_client(game, pid)?;
            let data = read_screen(game, pid, rect)?;
            if EqualRect(&rect, &visible_client(game, pid)?) == 0 {
                return Err(MOVED);
            }
            Ok(data)
        })();
        if let Some(w) = hidden {
            ShowWindow(w.0, SW_SHOWNA);
        }
        result
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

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

pub(super) fn capture_progress(anchor: NoticeAnchor, token: u32, message: &str) {
    island::show(
        island::Notice::Recognition,
        anchor,
        message,
        15000,
        Some(token),
    );
}
pub(super) fn dismiss_capture(token: u32) {
    island::dismiss_capture(token);
}
// Only a hint. Revalidate the window and resolve its current monitor at paint time.
#[derive(Clone, Copy)]
pub(crate) struct NoticeAnchor(usize);

pub(crate) fn notice_anchor() -> NoticeAnchor {
    unsafe { NoticeAnchor(GetForegroundWindow() as usize) }
}

unsafe fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info)
}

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
    if island::recognizing() {
        return false;
    }
    // Keep the settings-page result even if Windows cannot create a toast.
    let _ = island::Notice::Unlock.show(notice_anchor(), message, 5500);
    true
}
pub(crate) fn food_notice(message: &str) {
    island::Notice::Food.show(notice_anchor(), message, 1600);
}
pub(crate) fn notice_at(anchor: NoticeAnchor, message: &str, duration: u32) {
    let _ = show_notice(anchor, message, duration);
}
fn show_notice(anchor: NoticeAnchor, message: &str, duration: u32) -> bool {
    island::Notice::General.show(anchor, message, duration)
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
            assert_eq!(process_info(std::process::id(), game_name), Some(false));
            assert_eq!(process_info(0, game_name), None);
            let (step, code) = query_process_info(0, game_name).unwrap_err();
            assert_eq!(step, "open_query");
            assert_ne!(code, 0);
            assert!(!is_game(0));
        }
    }

    #[test]
    fn game_folder_reports_system_errors_and_name_mismatches_separately() {
        let rows = crate::diagnostics::query_log(|query| {
            assert!(game_folder_for(0, query).is_none());
            assert!(game_folder_for(std::process::id(), query).is_none());
        });
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["reason"], "open_query");
        assert!(rows[0]["win32"].as_u64().unwrap() > 0);
        assert_eq!(rows[1]["reason"], "image_mismatch");
        assert!(rows[1].get("win32").is_none());
        assert!(rows.iter().all(|r| r.get("path").is_none() && r.get("pid").is_none()));
        let path = r"D:\test\PetitPlanet.exe".encode_utf16().collect::<Vec<_>>();
        assert_eq!(checked_game_folder(&path, |image| {
            assert_eq!(image, std::path::Path::new(r"D:\test\PetitPlanet.exe"));
        }).unwrap(), std::path::Path::new(r"D:\test"));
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
}
