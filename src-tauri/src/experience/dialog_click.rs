//! Only bounded native detectors can supply a target. Coordinates are physical pixels.
use super::{input, skip, Game, Reservation, DIALOGUE, MAX_AGE, SKIP};
use crate::diagnostics::Feature;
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

#[derive(Clone, Copy)]
pub(super) enum Target {
    Dialogue(Pos),
    Backpack(super::backpack::Click),
    Skip(skip::Target),
}
impl Target {
    fn mask(self) -> u64 {
        match self {
            Self::Dialogue(_) => DIALOGUE,
            Self::Backpack(_) => super::BACKPACK,
            Self::Skip(_) => SKIP,
        }
    }
}
fn mapped(r: RECT, target: Target) -> Option<Pos> {
    let (x, y) = match target {
        Target::Dialogue((x @ 632..=648, y @ 688..=711)) => (x, y),
        Target::Backpack(click) => click.point()?,
        Target::Skip(t @ skip::Target::Button(1071..=1269, 14..=84) | t @ skip::Target::Feast) => {
            t.point()
        }
        _ => return None,
    };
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

fn ready(mask: u64, lease: &Reservation<'_>, captured: Instant, now: Instant) -> bool {
    lease.1 & mask != 0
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
        dwExtraInfo: input::MOUSE_TAG,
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
    target: Target,
    before: Option<u32>,
) -> Result<(), &'static str> {
    let point = mapped(game.rect, target).ok_or(CANCEL)?;
    let origin = cursor().ok_or(input::OUTSIDE)?;
    let absolute = destination(point).ok_or(input::OUTSIDE)?;
    let occupied = || match target {
        Target::Dialogue(_) => {
            input::occupied() || unsafe { GetAsyncKeyState(VK_SHIFT.into()) < 0 }
        }
        Target::Skip(_) | Target::Backpack(_) => {
            (1..=254).any(|key| unsafe { GetAsyncKeyState(key) < 0 })
        }
    };
    if !game.valid() || !on_game(game, point) || !on_game(game, origin) {
        return Err(input::OUTSIDE);
    }
    if occupied() {
        return Err(input::OCCUPIED);
    }
    if !unchanged(origin, cursor(), before, input::last_input())
        || !ready(target.mask(), lease, captured, Instant::now())
    {
        return Err(CANCEL);
    }
    let validate = || {
        let moved = input::last_input();
        game.valid()
            && destination(point) == Some(absolute)
            && on_game(game, point)
            && !occupied()
            && unchanged(point, cursor(), moved, input::last_input())
            && ready(target.mask(), lease, captured, Instant::now())
    };
    let feature = match target {
        Target::Dialogue(_) => Feature::Dialogue,
        Target::Skip(_) => Feature::Skip,
        Target::Backpack(_) => {
            if origin != point && unsafe { SetCursorPos(point.0, point.1) } == 0 {
                return Err("无法移动到目标位置");
            }
            // Allow a real move to settle. A retry already over the item
            // should use the fresh closed-dialog observation immediately.
            if origin != point {
                let moved = input::last_input();
                std::thread::sleep(crate::timing::backpack::HOVER);
                if !unchanged(point, cursor(), moved, input::last_input()) {
                    return Err(CANCEL);
                }
            }
            if !validate() {
                return Err(CANCEL);
            }
            return press_target(lease.0, input::send, || {
                lease.valid()
                    && game.valid()
                    && cursor() == Some(point)
                    && on_game(game, point)
                    && ![
                        VK_MENU, VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN, VK_ESCAPE, VK_W, VK_D,
                        VK_A, VK_S, VK_Z, VK_SPACE, VK_F, VK_RBUTTON, VK_MBUTTON, VK_F8, VK_F9,
                        VK_F10, VK_F12, VK_TAB,
                    ]
                    .into_iter()
                    .any(input::pressed)
            });
        }
    };
    click_at(
        lease.0,
        feature,
        origin,
        point,
        |(x, y)| unsafe { SetCursorPos(x, y) != 0 },
        validate,
        |flags| {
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
    )
}

fn press_target(
    state: &super::Control,
    send: impl FnMut(&[u32]) -> u32,
    mut valid: impl FnMut() -> bool,
) -> Result<(), &'static str> {
    use crate::timing::backpack::{POLL, PRESS};
    let mut button = input::Button {
        state,
        down: false,
        send,
    };
    button.press(true)?;
    let start = Instant::now();
    loop {
        if !valid() {
            return Err("点击中断，已停止丢东西");
        }
        let left = PRESS.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(POLL));
    }
}
fn click_at(
    state: &super::Control,
    feature: Feature,
    origin: Pos,
    point: Pos,
    move_to: impl FnOnce(Pos) -> bool,
    validate: impl FnOnce() -> bool,
    send: impl FnMut(&[u32]) -> u32,
) -> Result<(), &'static str> {
    // A targeted click owns only the button. Never restore the pointer on exit.
    if origin != point && !move_to(point) {
        return Err("无法移动到目标位置");
    }
    if !validate() {
        return Err(CANCEL);
    }
    let mut button = input::Button {
        state,
        down: false,
        send,
    };
    let result = button.press(false);
    let partial = button.down;
    drop(button);
    if partial {
        use crate::diagnostics::{blocked, Reason};
        blocked(feature, Reason::Partial);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::{Control, SeqCst};
    use super::*;
    use std::time::Duration;

    #[test]
    fn backpack_presses_match_their_timing_and_release_on_interruption() {
        for valid in [true, false] {
            let state = Control::default();
            let mut calls = vec![];
            let mut checks = 0;
            let result = press_target(
                &state,
                |events| {
                    calls.push((events.to_vec(), Instant::now()));
                    events.len() as u32
                },
                || {
                    checks += 1;
                    valid
                },
            );
            assert_eq!(result.is_ok(), valid);
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[0].0, [MOUSEEVENTF_LEFTDOWN]);
            assert_eq!(calls[1].0, [MOUSEEVENTF_LEFTUP]);
            if valid {
                let hold = crate::timing::backpack::PRESS;
                assert!(calls[1].1.duration_since(calls[0].1) >= hold)
            } else {
                assert_eq!(checks, 1);
            }
            assert!(!state.down.load(SeqCst));
        }
    }

    #[test]
    fn skip_requires_its_own_lease_and_bounded_native_coordinates() {
        let r = RECT {
            left: 0,
            top: 0,
            right: 1461,
            bottom: 820,
        };
        let button = |x, y| Target::Skip(skip::Target::Button(x, y));
        assert_eq!(mapped(r, button(1218, 49)), Some((1390, 56)));
        assert_eq!(
            mapped(r, Target::Skip(skip::Target::Feast)),
            Some((685, 752))
        );
        assert_eq!(mapped(r, button(600, 660)), None);
        assert_eq!(mapped(r, button(640, 702)), None);
        assert_eq!(mapped(r, button(1270, 49)), None);
        assert_eq!(mapped(r, button(1218, 85)), None);
        let state = Control::default();
        state.gate.store(SKIP, SeqCst);
        let lease = state.reserve(SKIP).unwrap();
        let t = Instant::now();
        assert!(ready(SKIP, &lease, t, t));
        assert!(!ready(DIALOGUE, &lease, t, t));
        assert!(!ready(
            SKIP,
            &lease,
            t,
            t + MAX_AGE + Duration::from_millis(1)
        ));
        state.update(|v| v & !SKIP);
        assert!(!ready(SKIP, &lease, t, t));
    }
    #[test]
    fn maps_arrow_on_negative_and_high_dpi_displays() {
        let r = RECT {
            left: -2560,
            top: -1440,
            right: 0,
            bottom: 0,
        };
        assert_eq!(mapped(r, Target::Dialogue((640, 702))), Some((-1280, -36)));
        assert_eq!(
            mapped(r, Target::Backpack(super::super::backpack::Click::Drop)),
            Some((-930, -490))
        );
        let r = RECT {
            left: 105,
            top: 39,
            right: 2025,
            bottom: 1119,
        };
        assert_eq!(mapped(r, Target::Dialogue((640, 702))), Some((1065, 1092)));
        for target in [
            (631, 702),
            (649, 702),
            (640, 687),
            (640, 712),
            (i32::MAX, 0),
        ] {
            assert_eq!(mapped(r, Target::Dialogue(target)), None);
        }
        assert_eq!(mapped(RECT::default(), Target::Dialogue((640, 702))), None);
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
    fn targeted_click_never_returns_to_origin_even_on_cancel_or_partial_send() {
        let point = (640, 702);
        let origin = (50, 60);
        let pair = vec![MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP];
        for (valid, accepted, expected, events) in [
            (false, 0, Err(CANCEL), vec![]),
            (true, 0, Err(input::FAILED), vec![pair.clone()]),
            (
                true,
                1,
                Err(input::FAILED),
                vec![pair.clone(), vec![MOUSEEVENTF_LEFTUP]],
            ),
            (true, 2, Ok(()), vec![pair]),
        ] {
            let state = Control::default();
            let mut moves = Vec::new();
            let mut sent = Vec::new();
            let result = click_at(
                &state,
                Feature::Dialogue,
                origin,
                point,
                |pos| {
                    moves.push(pos);
                    true
                },
                || valid,
                |flags| {
                    sent.push(flags.to_vec());
                    if flags.len() == 2 {
                        accepted
                    } else {
                        1
                    }
                },
            );
            assert_eq!(result, expected);
            assert_eq!(moves, [point]);
            assert_eq!(sent, events);
            assert!(!state.down.load(SeqCst));
        }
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
        assert!(ready(DIALOGUE, &lease, t, t));
        assert!(!ready(
            DIALOGUE,
            &lease,
            t,
            t + MAX_AGE + Duration::from_millis(1)
        ));
        assert!(!ready(DIALOGUE, &lease, t + Duration::from_millis(1), t));
        state.gate.store(0, SeqCst);
        assert!(!ready(DIALOGUE, &lease, t, t));
    }
}
