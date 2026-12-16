use super::*;
use std::borrow::Cow;

fn pass_through(style: u32) -> bool {
    let mask = WS_EX_LAYERED | WS_EX_TRANSPARENT;
    style & mask == mask
}

fn invisible(alpha: Option<(u32, u8)>, affinity: Option<u32>, supports: bool) -> bool {
    alpha.is_some_and(|(flags, value)| flags & LWA_ALPHA != 0 && value == 0)
        || (supports && affinity == Some(WDA_EXCLUDEFROMCAPTURE))
}

// NVIDIA App 11 uses a screen-sized per-pixel HUD plus a separate dormant
// surface. The latter must stay fully transparent and non-activating.
const HUD: u32 = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT;
const DORMANT: u32 = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
fn nvidia_surface(style: u32, opacity: Option<(u32, u8)>) -> bool {
    matches!(
        (style, opacity),
        (HUD, Some((0, _))) | (DORMANT, Some((LWA_ALPHA, 0)))
    )
}

fn nvidia_path(path: &[u16]) -> bool {
    use std::os::windows::ffi::OsStrExt;
    static IMAGE: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    let image = IMAGE.get_or_init(|| {
        std::env::var_os("ProgramFiles")
            .map(|root| {
                std::path::PathBuf::from(root)
                    .join(r"NVIDIA Corporation\NVIDIA App\CEF\NVIDIA Overlay.exe")
                    .as_os_str()
                    .encode_wide()
                    .collect()
            })
            .unwrap_or_default()
    });
    let fold = |c: &u16| {
        if *c <= 127 {
            (*c as u8).to_ascii_lowercase() as u16
        } else {
            *c
        }
    };
    !image.is_empty() && path.iter().map(fold).eq(image.iter().map(fold))
}

unsafe fn nvidia_widget(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
    if !class[..n as usize]
        .iter()
        .copied()
        .eq("CEF-OSC-WIDGET".encode_utf16())
    {
        return false;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid) != 0
        && pid != 0
        && process_info(pid, nvidia_path) == Some(true)
}

pub(super) unsafe fn safe_overlay(hwnd: HWND, outside: bool) -> bool {
    let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let through = pass_through(style);
    if !through && style != DORMANT {
        return false;
    }
    if through && outside {
        return true;
    }
    let (mut alpha, mut flags) = (0, 0);
    let opacity = (GetLayeredWindowAttributes(hwnd, null_mut(), &mut alpha, &mut flags) != 0)
        .then_some((flags, alpha));
    let mut value = 0;
    let affinity = (GetWindowDisplayAffinity(hwnd, &mut value) != 0).then_some(value);
    if affinity == Some(WDA_NONE) && nvidia_surface(style, opacity) && nvidia_widget(hwnd) {
        return GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 == style && GetForegroundWindow() != hwnd;
    }
    static SUPPORTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    through && invisible(opacity, affinity, *SUPPORTS.get_or_init(supports_exclusion))
}

// Keep only the failed check's identity. Resolve the display name later.
#[derive(Clone, Copy)]
struct Blocker {
    hwnd: HWND,
    pid: u32,
    area: &'static str,
}
thread_local! {
    static BLOCKER: Cell<Option<Blocker>> = const { Cell::new(None) };
}

pub(super) fn reset() {
    BLOCKER.set(None);
}

fn position(game: RECT, part: RECT) -> &'static str {
    let axis = |lo: i32, hi: i32, a: i32, b: i32| {
        let size = i64::from(hi) - i64::from(lo);
        let center = i64::from(a) + i64::from(b) - 2 * i64::from(lo);
        (3 * center / (2 * size)).clamp(0, 2) as usize
    };
    if (part.right - part.left) as i64 * 10 >= (game.right - game.left) as i64 * 9
        && (part.bottom - part.top) as i64 * 10 >= (game.bottom - game.top) as i64 * 9
    {
        return "大部分区域";
    }
    let x = axis(game.left, game.right, part.left, part.right);
    let y = axis(game.top, game.bottom, part.top, part.bottom);
    [
        ["左上方", "上方", "右上方"],
        ["左侧", "中央", "右侧"],
        ["左下方", "下方", "右下方"],
    ][y][x]
}

pub(super) unsafe fn record(hwnd: HWND, game: RECT, overlap: RECT) {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    BLOCKER.set(Some(Blocker {
        hwnd,
        pid,
        area: position(game, overlap),
    }));
}

fn basename(path: &[u16]) -> Option<String> {
    let name = String::from_utf16(path.rsplit(|&c| c == 92 || c == 47).next()?).ok()?;
    if name.is_empty()
        || name.chars().count() > 48
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(name)
}

fn describe(block: Blocker, name: Option<String>) -> String {
    let area = block.area;
    if block.pid == std::process::id() {
        return format!("工具箱窗口与游戏{area}重叠，请收起工具箱或等待提示消失");
    }
    let app = name.unwrap_or_else(|| {
        if block.pid == 0 {
            "未知窗口".into()
        } else {
            format!("进程 PID {}", block.pid)
        }
    });
    format!("{app} 与游戏{area}重叠，请移开窗口或关闭悬浮层")
}

pub(crate) fn explain(reason: &'static str) -> Cow<'static, str> {
    if reason != OBSCURED {
        return Cow::Borrowed(reason);
    }
    let Some(block) = BLOCKER.take() else {
        return Cow::Borrowed(reason);
    };
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(block.hwnd, &mut pid);
    }
    if pid != block.pid {
        return Cow::Borrowed(reason);
    }
    let name = if pid == 0 || pid == std::process::id() {
        None
    } else {
        unsafe { process_info(pid, basename) }.flatten()
    };
    Cow::Owned(describe(block, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nvidia_panel_and_unrelated_binaries_do_not_match() {
        assert!(nvidia_surface(0x800a8, Some((0, 0))));
        assert!(nvidia_surface(0x8080080, Some((LWA_ALPHA, 0))));
        assert!(!nvidia_surface(HUD & !WS_EX_TRANSPARENT, Some((0, 0))));
        assert!(!nvidia_surface(HUD, None));
        assert!(!nvidia_surface(DORMANT, Some((LWA_ALPHA, 1))));
        assert!(!nvidia_surface(DORMANT, Some((0, 0))));
        assert!(!nvidia_path(
            &r"C:\Temp\NVIDIA Overlay.exe"
                .encode_utf16()
                .collect::<Vec<_>>()
        ));
    }

    #[test]
    #[ignore = "requires NVIDIA App performance overlay on the local desktop"]
    fn live_nvidia_windows_read_only() {
        unsafe extern "system" fn inspect(hwnd: HWND, data: LPARAM) -> i32 {
            if IsWindowVisible(hwnd) != 0 && !cloaked(hwnd) && nvidia_widget(hwnd) {
                let rows = &mut *(data as *mut Vec<(u32, bool)>);
                rows.push((
                    GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
                    safe_overlay(hwnd, false),
                ));
            }
            1
        }
        let mut rows: Vec<(u32, bool)> = Vec::new();
        unsafe {
            EnumWindows(
                Some(inspect),
                (&mut rows as *mut Vec<(u32, bool)>) as LPARAM,
            );
        }
        eprintln!("NVIDIA window styles and acceptance: {rows:x?}");
        assert!(rows.contains(&(HUD, true)));
        assert!(rows.iter().all(|(_, ok)| *ok));
    }

    #[test]
    fn click_through_does_not_prove_capture_transparency() {
        assert!(!pass_through(WS_EX_TRANSPARENT));
        assert!(!pass_through(WS_EX_LAYERED | WS_EX_NOACTIVATE));
        assert!(pass_through(WS_EX_LAYERED | WS_EX_TRANSPARENT));
        assert!(invisible(Some((LWA_ALPHA, 0)), None, false));
        assert!(!invisible(Some((LWA_COLORKEY, 0)), None, true));
        assert!(!invisible(Some((LWA_ALPHA, 1)), None, true));
        assert!(!invisible(None, None, true));
        assert!(!invisible(None, Some(WDA_MONITOR), true));
        assert!(!invisible(None, Some(WDA_EXCLUDEFROMCAPTURE), false));
        assert!(invisible(None, Some(WDA_EXCLUDEFROMCAPTURE), true));
    }
    #[test]
    fn hidden_win32_overlay_is_allowed_only_when_clear_or_outside_scan() {
        unsafe {
            // Never show the test window, change focus or send input.
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                80,
                60,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!hwnd.is_null());
            assert_ne!(SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA), 0);
            assert!(safe_overlay(hwnd, false));
            assert_ne!(SetLayeredWindowAttributes(hwnd, 0, 172, LWA_ALPHA), 0);
            assert!(!safe_overlay(hwnd, false));
            assert!(safe_overlay(hwnd, true));
            SetWindowLongW(hwnd, GWL_EXSTYLE, WS_EX_LAYERED as i32);
            assert!(!safe_overlay(hwnd, true));
            assert_ne!(DestroyWindow(hwnd), 0);
        }
    }
    #[test]
    fn positions_are_relative_to_game_on_any_monitor() {
        let game = RECT {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 980,
        };
        assert_eq!(position(game, game), "大部分区域");
        assert_eq!(
            position(
                game,
                RECT {
                    left: -100,
                    top: -98,
                    right: 0,
                    bottom: -10
                }
            ),
            "右上方"
        );
        assert_eq!(
            position(
                game,
                RECT {
                    left: -1920,
                    top: 979,
                    right: -1919,
                    bottom: 980
                }
            ),
            "左下方"
        );
    }
    #[test]
    fn only_show_safe_executable_name_or_fallback() {
        let parse = |s: &str| basename(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(
            parse(r"C:\Users\private\录屏.exe").as_deref(),
            Some("录屏.exe")
        );
        assert!(parse("spoof\n.exe").is_none());
        assert!(parse("a\u{202e}exe").is_none());
        let mut block = Blocker {
            hwnd: null_mut(),
            pid: 1234567,
            area: "右上方",
        };
        assert!(describe(block, None).contains("PID 1234567"));
        assert!(describe(block, Some("obs64.exe".into())).contains("obs64.exe 与游戏右上方"));
        block.pid = std::process::id();
        assert!(describe(block, None).contains("收起工具箱"));
        BLOCKER.set(Some(block));
        reset();
        assert_eq!(explain(OBSCURED), OBSCURED);
        assert_eq!(explain(FOREGROUND), FOREGROUND);
    }
}
