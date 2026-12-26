use super::super::{
    reel::Signal::{self, *},
    REEL,
};
use super::*;
use crate::timing::assist::reel::*;

fn simulate(
    scene: impl FnMut(u64) -> Result<Option<Signal>, &'static str>,
    stop: Option<&'static str>,
) -> Vec<(u64, u32)> {
    simulate_input(scene, stop, |_, down, input| {
        input.interruption(down, |key| down && key == VK_LBUTTON)
    })
}

fn simulate_input(
    scene: impl FnMut(u64) -> Result<Option<Signal>, &'static str>,
    stop: Option<&'static str>,
    check: impl FnMut(u64, bool, &ReelInput) -> Option<&'static str>,
) -> Vec<(u64, u32)> {
    replay(scene, stop, check, diag::ReelRun::new())
}

fn replay(
    mut scene: impl FnMut(u64) -> Result<Option<Signal>, &'static str>,
    stop: Option<&'static str>,
    mut check: impl FnMut(u64, bool, &ReelInput) -> Option<&'static str>,
    run: diag::ReelRun<'_>,
) -> Vec<(u64, u32)> {
    let state = Control::default();
    state.update(|_| REEL);
    let token = state.gate.load(SeqCst);
    let lease = state.reserve_reel(token).unwrap();
    let start = Instant::now();
    let clock = Cell::new(start);
    let elapsed = || (clock.get() - start).as_millis() as u64;
    let mut events = vec![];
    let input = ReelInput::default();
    let mut button = Button {
        state: &state,
        down: false,
        send: |flags: &[u32]| {
            assert_eq!(flags.len(), 1);
            // Loop our own input back through the production hook filter, including the lift.
            let msg = match flags[0] {
                MOUSEEVENTF_LEFTDOWN => WM_LBUTTONDOWN,
                MOUSEEVENTF_LEFTUP => WM_LBUTTONUP,
                _ => panic!("unexpected reel input"),
            };
            let sent = unsafe { mouse_input(flags[0]).Anonymous.mi };
            input.record(msg, LLMHF_INJECTED, sent.dwExtraInfo);
            events.push((elapsed(), flags[0]));
            1
        },
    };
    button.press(true).unwrap();
    run.log("down", "lift", Duration::ZERO, Duration::ZERO);
    let mut seq = 0;
    let mut next = start;
    control_reel(
        &mut button,
        start,
        run,
        |now, _| {
            if now < next {
                return Ok(None);
            }
            next = now + FRAME;
            if stop == Some("retry") && elapsed() == 120 {
                return Ok(Some(Sample::Retry("wgc_miss")));
            }
            let Some(signal) = scene(elapsed())? else {
                return Ok(None);
            };
            seq += 1;
            let captured = if stop == Some("stale") && !state.down.load(SeqCst) {
                start
            } else {
                now
            };
            Ok(Some(Sample::Frame(Frame {
                seq,
                captured,
                signal,
            })))
        },
        |down| {
            assert_eq!(down, state.down.load(SeqCst));
            assert!(state.reserved.load(SeqCst));
            if stop == Some("competing task") {
                assert!(!state.pause());
                assert!(lease.valid());
            }
            if !down {
                match stop {
                    Some("disabled") => state.update(|v| v & !REEL),
                    Some("generation") => state.update(|v| v),
                    _ => 0,
                };
            }
            (!lease.valid())
                .then_some("cancelled")
                .or_else(|| check(elapsed(), down, &input))
        },
        || clock.get(),
        |d| clock.set(clock.get() + d),
    )
    .unwrap();
    drop(button);
    assert!(!state.down.load(SeqCst));
    drop(lease);
    assert!(!state.reserved.load(SeqCst));
    if stop != Some("disabled") {
        assert!(state.status().reel);
        assert!(state.reserve_reel(state.gate.load(SeqCst)).is_some());
    }
    events
}

// A red frame forces an UP at 1200 ms. Yellow can only resume on a later frame.
fn one_release(t: u64) -> Result<Option<Signal>, &'static str> {
    Ok(Some(match t {
        0..1200 => White,
        1200 => Red,
        1201..2000 => Yellow,
        _ => Caught,
    }))
}

#[test]
fn short_stalls_during_lift_and_steady_colors_keep_the_button_down() {
    for signal in [Lift, White, Yellow] {
        let events = simulate(
            |t| {
                Ok(match t {
                    0 => Some(signal),
                    1..320 => None,
                    320..600 => Some(White),
                    _ => Some(Caught),
                })
            },
            None,
        );
        assert_eq!(
            events,
            [(0, MOUSEEVENTF_LEFTDOWN), (640, MOUSEEVENTF_LEFTUP)]
        );
    }
}

#[test]
fn red_releases_on_time_and_cannot_repress_during_a_stall() {
    let events = simulate(
        |t| {
            Ok(match t {
                0..1200 => Some(White),
                1200..1320 => Some(Red),
                1320..1600 => None,
                1600..1800 => Some(Yellow),
                _ => Some(Rod),
            })
        },
        None,
    );
    assert_eq!(
        events,
        [
            (0, MOUSEEVENTF_LEFTDOWN),
            (1200, MOUSEEVENTF_LEFTUP),
            (1280, MOUSEEVENTF_LEFTDOWN),
            (1440, MOUSEEVENTF_LEFTUP),
            (1600, MOUSEEVENTF_LEFTDOWN),
            (1840, MOUSEEVENTF_LEFTUP),
        ]
    );
}

#[test]
fn interrupted_landing_confirmation_must_restart() {
    for signal in [Caught, Rod, Idle] {
        for stop in [None, Some("retry")] {
            let events = simulate(
                |t| {
                    Ok(match t {
                        0..80 => Some(White),
                        80 => Some(signal),
                        81..320 if stop.is_none() => None,
                        _ => Some(signal),
                    })
                },
                stop,
            );
            assert_eq!(events[1].0, if stop.is_some() { 200 } else { 360 });
        }
    }
}

#[test]
fn actual_reel_logs_trace_recovery_timeout_and_immediate_interrupts() {
    for (outcome, released) in [
        ("caught", 360),
        ("frame_timeout", 368),
        ("left_down", 216),
        ("focus", 216),
        ("pointer", 216),
        ("capture", 240),
        ("black", 240),
    ] {
        let log = diag::reel_log(|run| {
            let events = replay(
                |t| match (t, outcome) {
                    (0, _) => Ok(Some(Lift)),
                    (240, "capture" | "black") => Err(outcome),
                    (320.., "caught") => Ok(Some(Caught)),
                    _ => Ok(None),
                },
                Some("retry"),
                |t, down, input| {
                    if t < 216 {
                        return None;
                    }
                    match outcome {
                        "focus" | "pointer" => Some(outcome),
                        "left_down" => {
                            input.record(WM_LBUTTONDOWN, 0, 0);
                            input.interruption(down, |_| false)
                        }
                        _ => None,
                    }
                },
                run,
            );
            assert_eq!(
                events,
                [(0, MOUSEEVENTF_LEFTDOWN), (released, MOUSEEVENTF_LEFTUP)]
            );
        });
        assert_eq!(log[0]["reason"], "lift");
        assert!(log
            .iter()
            .all(|e| e["run_id"] == log[0]["run_id"] && e["unix_ms"].is_number()));
        assert_eq!(log.iter().filter(|e| e["event"] == "wait").count(), 1);
        assert_eq!(log[1]["reason"], "wgc_miss");
        assert_eq!(
            log.iter().any(|e| e["event"] == "resume"),
            outcome == "caught"
        );
        let end = log.last().unwrap();
        assert_eq!(end["event"], "end");
        assert_eq!(end["reason"], outcome);
        assert_eq!(end["since_input_ms"], released);
    }
}

#[test]
fn non_left_activity_keeps_holding_and_does_not_block_repress() {
    let expected = simulate(one_release, None);
    assert_eq!(
        expected,
        [
            (0, MOUSEEVENTF_LEFTDOWN),
            (1200, MOUSEEVENTF_LEFTUP),
            (1280, MOUSEEVENTF_LEFTDOWN),
            (2040, MOUSEEVENTF_LEFTUP),
        ]
    );
    let mut phases = [false; 2];
    let events = simulate_input(one_release, Some("competing task"), |_, down, input| {
        phases[down as usize] = true;
        for msg in [
            WM_MOUSEMOVE,
            WM_RBUTTONDOWN,
            WM_RBUTTONUP,
            WM_MBUTTONDOWN,
            WM_MBUTTONUP,
            WM_XBUTTONDOWN,
            WM_XBUTTONUP,
            WM_MOUSEWHEEL,
            WM_MOUSEHWHEEL,
        ] {
            input.record(msg, 0, 0);
        }
        // Include both X buttons, movement keys and modifiers across the release gap.
        input.interruption(down, |key| {
            (key == VK_LBUTTON && down)
                || matches!(
                    key,
                    VK_RBUTTON
                        | VK_MBUTTON
                        | VK_XBUTTON1
                        | VK_XBUTTON2
                        | VK_W
                        | VK_SPACE
                        | VK_SHIFT
                        | VK_CONTROL
                        | VK_MENU
                        | VK_LWIN
                        | VK_RWIN
                )
        })
    });
    assert_eq!(phases, [true, true]);
    assert_eq!(events, expected);
}

#[test]
fn left_takeover_stops_this_cast_even_when_the_click_fits_between_polls() {
    for messages in [
        &[WM_LBUTTONDOWN][..],
        &[WM_LBUTTONUP],
        &[WM_LBUTTONDOWN, WM_LBUTTONUP],
    ] {
        for (at, held) in [(800, true), (1208, false)] {
            let mut clicked = false;
            let events = simulate_input(one_release, None, |t, down, input| {
                if !clicked && t >= at {
                    assert_eq!(down, held);
                    clicked = true;
                    for &msg in messages {
                        input.record(msg, 0, 0);
                    }
                }
                input.interruption(down, |_| false)
            });
            assert!(clicked);
            assert_eq!(
                events,
                [
                    (0, MOUSEEVENTF_LEFTDOWN),
                    (at.min(1200), MOUSEEVENTF_LEFTUP)
                ],
                "{messages:?} held={held}"
            );
        }
    }
}

#[test]
fn losing_focus_or_leaving_the_game_stops_both_phases() {
    for (focused, inside) in [(false, true), (true, false)] {
        for at in [800, 1208] {
            let events = simulate_input(one_release, None, |t, down, input| {
                input.record(WM_MOUSEMOVE, 0, 0);
                input
                    .interruption(down, |key| key == VK_LBUTTON && down)
                    .or_else(|| (t >= at && (!focused || !inside)).then_some("window"))
            });
            assert_eq!(
                events,
                [
                    (0, MOUSEEVENTF_LEFTDOWN),
                    (at.min(1200), MOUSEEVENTF_LEFTUP)
                ]
            );
        }
    }
}

#[test]
fn physical_left_held_at_the_final_repress_check_blocks_another_down() {
    let mut checks = 0;
    let events = simulate_input(one_release, None, |t, down, input| {
        if !down && t == 1280 {
            checks += 1;
        }
        input.interruption(down, |key| key == VK_LBUTTON && (down || checks == 2))
    });
    assert_eq!(checks, 2);
    assert_eq!(
        events,
        [(0, MOUSEEVENTF_LEFTDOWN), (1200, MOUSEEVENTF_LEFTUP)]
    );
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
fn unknown_after_white_or_yellow_holds_until_landing() {
    for color in [White, Yellow] {
        let events = simulate(
            |t| {
                Ok(Some(match t {
                    0..1400 => color,
                    1400..6000 => Unknown,
                    _ => Idle,
                }))
            },
            None,
        );
        assert_eq!(
            events,
            [(0, MOUSEEVENTF_LEFTDOWN), (6040, MOUSEEVENTF_LEFTUP)]
        );
    }
}

#[test]
fn unknown_after_red_keeps_exact_pulse_timing_until_a_new_color() {
    for recovery in [White, Yellow] {
        let run = |lost_at| {
            simulate(
                |t| {
                    Ok(Some(match t {
                        0..1200 => Yellow,
                        1200..3600 if t < lost_at => Red,
                        1200..3600 => Unknown,
                        3600..4000 => recovery,
                        4000..6000 => Unknown,
                        _ => Caught,
                    }))
                },
                None,
            )
        };
        let reference = run(3600);
        assert_eq!(reference[1], (1200, MOUSEEVENTF_LEFTUP));
        assert!(reference.len() >= 16);
        assert!(reference[reference.len() - 2].0 < 3700);
        assert_eq!(reference.last(), Some(&(6040, MOUSEEVENTF_LEFTUP)));
        // Lose red once during the release and once after the next DOWN.
        for lost_at in [1240, 1320] {
            assert_eq!(run(lost_at), reference, "{lost_at} {recovery:?}");
        }
    }
}

#[test]
fn a_new_cast_without_any_color_releases_once_and_waits_for_evidence() {
    let events = simulate(|t| Ok(Some(if t < 2000 { Unknown } else { Caught })), None);
    assert_eq!(
        events,
        [(0, MOUSEEVENTF_LEFTDOWN), (160, MOUSEEVENTF_LEFTUP)]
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
    assert_eq!(events[1].0, 728);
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
