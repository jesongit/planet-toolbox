//! Only the native dialogue detector can supply a target. Coordinates are physical pixels.
use super::{input, Game, Reservation, DIALOGUE, MAX_AGE};
use std::{mem::size_of, time::Instant};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

type Pos = (i32, i32);
const CANCEL: &str = "";

fn inside(r: RECT, (x, y): Pos) -> bool {
    r.left <= x && x < r.right && r.top <= y && y < r.bottom
}

fn mapped(r: RECT, (x, y): Pos) -> Option<Pos> {
    // Match dialogue::detect's search bounds. No clamp or fallback to screen centre.
    if !(632..=648).contains(&x) || !(688..=711).contains(&y) {
        return None;
    }
    let w = r.right.checked_sub(r.left)?;
    let h = r.bottom.checked_sub(r.top)?;
    if w < 1280 || h < 720 {
        return None;
    }
    let p = (
        r.left + ((i64::from(w) * i64::from(x) + 640) / 1280) as i32,
        r.top + ((i64::from(h) * i64::from(y) + 360) / 720) as i32,
    );
    inside(r, p).then_some(p)
}

// Choose the middle of the destination pixel's SendInput interval, including
// displays left of or above the primary. Reject unrepresentable desktops.
fn absolute(pixel: i32, origin: i32, extent: i32) -> Option<i32> {
    let offset = pixel.checked_sub(origin)?;
    if !(1..=65536).contains(&extent) || !(0..extent).contains(&offset) {
        return None;
    }
    let code = ((2 * i64::from(offset) + 1) * 32768 / i64::from(extent)) as i32;
    ((i64::from(code) * i64::from(extent) >> 16) == i64::from(offset)).then_some(code)
}

fn destination((x, y): Pos) -> Option<Pos> {
    unsafe {
        let mut clip = RECT::default();
        if GetClipCursor(&mut clip) == 0 || !inside(clip, (x, y)) {
            return None;
        }
        Some((
            absolute(
                x,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
            )?,
            absolute(
                y,
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )?,
        ))
    }
}

fn cursor() -> Option<Pos> {
    let mut p = POINT::default();
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

fn on_game(game: &Game, (x, y): Pos) -> bool {
    inside(game.rect, (x, y))
        && unsafe {
            GetForegroundWindow() == game.hwnd && WindowFromPoint(POINT { x, y }) == game.hwnd
        }
}

fn unchanged(expected: Pos, actual: Option<Pos>, before: Option<u32>, now: Option<u32>) -> bool {
    actual == Some(expected) && before.is_some() && before == now
}

fn ready(lease: &Reservation<'_>, captured: Instant, now: Instant) -> bool {
    lease.1 & DIALOGUE != 0
        && lease.valid()
        && now
            .checked_duration_since(captured)
            .is_some_and(|age| age <= MAX_AGE)
}

fn mouse(flag: u32, (dx, dy): Pos) -> INPUT {
    let mut event = INPUT::default();
    event.r#type = INPUT_MOUSE;
    // Bind the absolute position to DOWN itself. A cursor move racing the
    // final check cannot redirect the press. A recovery UP never moves it.
    let mut mi = MOUSEINPUT {
        dwFlags: flag,
        dwExtraInfo: 0x584A444941,
        ..Default::default()
    };
    if flag == MOUSEEVENTF_LEFTDOWN {
        mi.dx = dx;
        mi.dy = dy;
        mi.dwFlags |= MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    }
    event.Anonymous.mi = mi;
    event
}

pub(super) fn perform(
    lease: &Reservation<'_>,
    game: &Game,
    captured: Instant,
    target: Pos,
    before: Option<u32>,
) -> Result<(), &'static str> {
    let point = mapped(game.rect, target).ok_or(CANCEL)?;
    let origin = cursor().ok_or(input::OUTSIDE)?;
    let absolute = destination(point).ok_or(input::OUTSIDE)?;
    let occupied = || input::occupied() || unsafe { GetAsyncKeyState(VK_SHIFT.into()) < 0 };
    if !game.valid() || !on_game(game, point) || !on_game(game, origin) {
        return Err(input::OUTSIDE);
    }
    if occupied() {
        return Err(input::OCCUPIED);
    }
    if !unchanged(origin, cursor(), before, input::last_input())
        || !ready(lease, captured, Instant::now())
    {
        return Err(CANCEL);
    }
    if origin != point && unsafe { SetCursorPos(point.0, point.1) } == 0 {
        return Err("无法移动到对话箭头");
    }
    // SetCursorPos can change GetLastInputInfo. Compare a new stamp across
    // the post-move window, DPI, clip and physical-button checks.
    let moved = input::last_input();
    let mut restore_stamp = moved;
    let result = if game.valid()
        && destination(point) == Some(absolute)
        && on_game(game, point)
        && !occupied()
        && unchanged(point, cursor(), moved, input::last_input())
        && ready(lease, captured, Instant::now())
    {
        let mut button = input::Button {
            state: lease.0,
            down: false,
            send: |flags: &[u32]| {
                let events = [
                    mouse(flags[0], absolute),
                    mouse(MOUSEEVENTF_LEFTUP, absolute),
                ];
                unsafe {
                    SendInput(
                        flags.len() as u32,
                        events.as_ptr(),
                        size_of::<INPUT>() as i32,
                    )
                }
            },
        };
        let result = button.press(false);
        let partial = button.down;
        restore_stamp = input::last_input();
        drop(button);
        if partial {
            use crate::diagnostics::{blocked, Feature, Reason};
            blocked(Feature::Dialogue, Reason::Partial);
        }
        result
    } else {
        Err(CANCEL)
    };
    if origin != point
        && lease.valid()
        && game.valid()
        && on_game(game, origin)
        && destination(origin).is_some()
        && !occupied()
        && unchanged(point, cursor(), restore_stamp, input::last_input())
    {
        unsafe {
            SetCursorPos(origin.0, origin.1);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::{Control, SeqCst};
    use super::*;
    use std::time::Duration;

    #[test]
    fn maps_arrow_on_negative_and_high_dpi_displays() {
        let r = RECT {
            left: -2560,
            top: -1440,
            right: 0,
            bottom: 0,
        };
        assert_eq!(mapped(r, (640, 702)), Some((-1280, -36)));
        let r = RECT {
            left: 105,
            top: 39,
            right: 2025,
            bottom: 1119,
        };
        assert_eq!(mapped(r, (640, 702)), Some((1065, 1092)));
        for target in [
            (631, 702),
            (649, 702),
            (640, 687),
            (640, 712),
            (i32::MAX, 0),
        ] {
            assert_eq!(mapped(r, target), None);
        }
        assert_eq!(mapped(RECT::default(), (640, 702)), None);
        assert!(!inside(r, (r.right, r.bottom - 1)));
    }

    #[test]
    fn absolute_down_preserves_pixel_and_up_cannot_reposition() {
        for width in [1280, 2244, 4480, 7680, 65536] {
            for x in [0, 1, width / 2, width - 1] {
                let code = absolute(x - 2560, -2560, width).unwrap();
                assert_eq!(i64::from(code) * i64::from(width) >> 16, i64::from(x));
            }
        }
        assert_eq!(absolute(-1, 0, 1920), None);
        assert_eq!(absolute(1920, 0, 1920), None);
        assert_eq!(absolute(1, 0, 65537), None);
        let down = unsafe { mouse(MOUSEEVENTF_LEFTDOWN, (345, 678)).Anonymous.mi };
        assert_eq!((down.dx, down.dy), (345, 678));
        assert_eq!(
            down.dwFlags,
            MOUSEEVENTF_MOVE
                | MOUSEEVENTF_ABSOLUTE
                | MOUSEEVENTF_VIRTUALDESK
                | MOUSEEVENTF_LEFTDOWN
        );
        let up = unsafe { mouse(MOUSEEVENTF_LEFTUP, (345, 678)).Anonymous.mi };
        assert_eq!((up.dwFlags, up.dx, up.dy), (MOUSEEVENTF_LEFTUP, 0, 0));
    }

    #[test]
    fn rejects_movement_expiry_and_revoked_lease() {
        let p = (640, 702);
        assert!(unchanged(p, Some(p), Some(2), Some(2)));
        assert!(!unchanged(p, Some((641, 702)), Some(2), Some(2)));
        assert!(!unchanged(p, Some(p), Some(2), Some(3)));
        assert!(!unchanged(p, Some(p), None, None));
        let state = Control::default();
        state.gate.store(DIALOGUE, SeqCst);
        let lease = state.reserve(DIALOGUE).unwrap();
        let t = Instant::now();
        assert!(ready(&lease, t, t));
        assert!(!ready(&lease, t, t + MAX_AGE + Duration::from_millis(1)));
        assert!(!ready(&lease, t + Duration::from_millis(1), t));
        state.gate.store(0, SeqCst);
        assert!(!ready(&lease, t, t));
    }
}
