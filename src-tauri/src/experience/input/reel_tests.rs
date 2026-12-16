use super::super::{
    reel::Signal::{self, *},
    REEL,
};
use super::*;
use crate::timing::assist::reel::*;

fn simulate(
    mut scene: impl FnMut(u64) -> Result<Option<Signal>, &'static str>,
    stop: Option<&'static str>,
) -> Vec<(u64, u32)> {
    let state = Control::default();
    state.update(|_| REEL);
    let token = state.gate.load(SeqCst);
    let lease = state.reserve(token).unwrap();
    let start = Instant::now();
    let clock = Cell::new(start);
    let elapsed = || (clock.get() - start).as_millis() as u64;
    let mut events = vec![];
    let mut button = Button {
        state: &state,
        down: false,
        send: |flags: &[u32]| {
            assert_eq!(flags.len(), 1);
            events.push((elapsed(), flags[0]));
            1
        },
    };
    button.press(true).unwrap();
    let mut seq = 0;
    let mut next = start;
    control_reel(
        &mut button,
        start,
        |now| {
            if now < next {
                return Ok(None);
            }
            next = now + FRAME;
            let Some(signal) = scene(elapsed())? else {
                return Ok(None);
            };
            seq += 1;
            let captured = if stop == Some("stale") && !state.down.load(SeqCst) {
                start
            } else {
                now
            };
            Ok(Some(Frame {
                seq,
                captured,
                signal,
            }))
        },
        |down| {
            assert_eq!(down, state.down.load(SeqCst));
            assert!(state.reserved.load(SeqCst));
            if !down {
                match stop {
                    Some("disabled") => state.update(|v| v & !REEL),
                    Some("generation") => state.update(|v| v),
                    Some("manual" | "focus") => return stop,
                    _ => 0,
                };
            }
            (!lease.valid()).then_some("cancelled")
        },
        || clock.get(),
        |d| clock.set(clock.get() + d),
    )
    .unwrap();
    drop(button);
    assert!(!state.down.load(SeqCst));
    drop(lease);
    assert!(!state.reserved.load(SeqCst));
    events
}

#[test]
fn uninterrupted_white_and_timeout() {
    let events = simulate(|t| Ok(Some(if t < 8000 { White } else { Caught })), None);
    assert_eq!(
        events,
        [(0, MOUSEEVENTF_LEFTDOWN), (8040, MOUSEEVENTF_LEFTUP)]
    );
    assert_eq!(simulate(|_| Ok(Some(White)), None)[1].0, 45000);
}
#[test]
fn white_and_yellow_switch_without_pulses() {
    let events = simulate(
        |t| {
            Ok(Some(match t {
                0..1000 => Yellow,
                1000..2000 => White,
                2000..3000 => Yellow,
                3000..3120 => Unknown,
                3120..4000 => Yellow,
                4000..5000 => White,
                _ => Caught,
            }))
        },
        None,
    );
    assert_eq!(
        events,
        [(0, MOUSEEVENTF_LEFTDOWN), (5040, MOUSEEVENTF_LEFTUP)]
    );
}
#[test]
fn unknown_releases_once_and_only_known_color_can_repress() {
    for color in [White, Yellow] {
        let events = simulate(
            |t| {
                Ok(Some(match t {
                    0..1400 => color,
                    1400..2600 => Unknown,
                    2600..6000 => color,
                    _ => Idle,
                }))
            },
            None,
        );
        assert_eq!(
            events,
            [
                (0, MOUSEEVENTF_LEFTDOWN),
                (1560, MOUSEEVENTF_LEFTUP),
                (2600, MOUSEEVENTF_LEFTDOWN),
                (6040, MOUSEEVENTF_LEFTUP)
            ]
        );
    }
    let events = simulate(
        |t| {
            Ok(Some(match t {
                0..1200 => Yellow,
                1200..1240 => Red,
                1240..2800 => Unknown,
                _ => Caught,
            }))
        },
        None,
    );
    assert_eq!(
        events,
        [(0, MOUSEEVENTF_LEFTDOWN), (1200, MOUSEEVENTF_LEFTUP)]
    );
}
#[test]
fn red_repeats_and_recovery_holds() {
    for color in [White, Yellow] {
        let events = simulate(
            |t| {
                Ok(Some(match t {
                    0..1400 => color,
                    1400..2600 => Red,
                    2600..6000 => color,
                    _ => Idle,
                }))
            },
            None,
        );
        assert_eq!(events[1].0, 1400);
        assert!(events.len() >= 10);
        for pair in events.windows(2) {
            assert_ne!(pair[0].1, pair[1].1);
            assert!(
                pair[1].0 - pair[0].0
                    >= if pair[0].1 == MOUSEEVENTF_LEFTDOWN {
                        160
                    } else {
                        45
                    }
            );
        }
        assert!(events[events.len() - 2].0 < 2700);
        assert_eq!(events.last(), Some(&(6040, MOUSEEVENTF_LEFTUP)));
    }
}
#[test]
fn never_repress_after_interruption_or_settlement() {
    for stop in [
        "disabled",
        "generation",
        "manual",
        "focus",
        "stale",
        "capture",
        "stall",
        "idle",
        "caught",
        "dialogue",
        "popup",
    ] {
        let events = simulate(
            |t| {
                if t <= 1200 {
                    Ok(Some(if t == 1200 { Red } else { White }))
                } else {
                    match stop {
                        "capture" => Err("capture"),
                        "stall" => Ok(None),
                        "idle" => Ok(Some(Idle)),
                        "caught" => Ok(Some(Caught)),
                        "dialogue" => Ok(Some(Dialogue)),
                        "popup" => Ok(Some(Blocked)),
                        _ => Ok(Some(White)),
                    }
                }
            },
            Some(stop),
        );
        assert_eq!(
            events,
            [(0, MOUSEEVENTF_LEFTDOWN), (1200, MOUSEEVENTF_LEFTUP)],
            "{stop}"
        );
    }
    let events = simulate(|t| Ok((t < 400).then_some(White)), None);
    assert_eq!(events[1].0, 544);
}
#[test]
fn rejected_up_preserves_ownership_until_retry() {
    let state = Control::default();
    let mut ups = 0;
    let mut button = Button {
        state: &state,
        down: false,
        send: |flags: &[u32]| {
            if flags == [MOUSEEVENTF_LEFTUP] {
                ups += 1;
                return u32::from(ups == 2);
            }
            1
        },
    };
    button.press(true).unwrap();
    assert_eq!(button.release(), Err(FAILED));
    assert!(button.down && state.down.load(SeqCst));
    drop(button);
    assert_eq!(ups, 2);
    assert!(!state.down.load(SeqCst));
}
