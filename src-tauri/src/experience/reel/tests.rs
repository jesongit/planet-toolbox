use super::super::{vision, Edges, Prompt, REEL};
use super::*;
use crate::realtime::scaler::{Area, Scaler};

fn stroke(image: &mut [u8], start: (i32, i32), end: (i32, i32), radius: i32, color: [u8; 3]) {
    let (x, y) = start;
    let (dx, dy) = (end.0 - x, end.1 - y);
    let n = dx.abs().max(dy.abs());
    for k in 0..=n {
        for row in y + dy * k / n - radius..=y + dy * k / n + radius {
            for col in x + dx * k / n - radius..=x + dx * k / n + radius {
                let i = ((row * 1280 + col) * 4) as usize;
                image[i..i + 3].copy_from_slice(&color);
            }
        }
    }
}

#[test]
fn line_geometry_and_red_priority() {
    let mut detector = lines::Detector::default();
    let mut scene = vec![60; 1280 * 720 * 4];
    // Red clothing, bridge rail, waterfall and a wide path through the center.
    stroke(&mut scene, (590, 470), (640, 515), 26, [15, 20, 245]);
    stroke(&mut scene, (330, 253), (820, 253), 1, [25, 25, 250]);
    stroke(&mut scene, (500, 140), (500, 370), 15, [235, 255, 255]);
    stroke(&mut scene, (365, 410), (820, 505), 7, [205, 230, 233]);
    stroke(&mut scene, (235, 320), (285, 465), 1, [220, 241, 245]);
    assert_eq!(detector.color(&scene), Signal::Unknown);
    let mut shaft = vec![60; 1280 * 720 * 4];
    stroke(&mut shaft, (635, 430), (635, 500), 5, [95, 140, 200]);
    stroke(&mut shaft, (640, 430), (640, 500), 1, [174, 211, 221]);
    assert_eq!(detector.color(&shaft), Signal::Unknown);
    stroke(&mut scene, (690, 215), (615, 425), 1, [224, 243, 255]);
    assert_eq!(detector.color(&scene), Signal::White);
    for red in [[15, 20, 255], [162, 166, 228], [231, 85, 240]] {
        let mut both = scene.clone();
        stroke(&mut both, (400, 250), (840, 470), 1, red);
        assert_eq!(detector.color(&both), Signal::Red);
    }
    stroke(&mut scene, (400, 250), (840, 470), 1, [15, 20, 255]);
    detector.background(&scene);
    detector.background(&scene);
    assert_eq!(detector.color(&scene), Signal::White);
    stroke(&mut scene, (690, 215), (615, 425), 1, [15, 20, 255]);
    assert_eq!(detector.color(&scene), Signal::Red);
}

#[test]
fn shallow_lines_require_vertical_displacement_over_a_long_span() {
    let mut detector = lines::Detector::default();
    let mut image = vec![60; 1280 * 720 * 4];
    stroke(&mut image, (450, 270), (695, 246), 1, [220, 240, 250]);
    assert_eq!(detector.color(&image), Signal::White);
    stroke(&mut image, (450, 370), (695, 346), 1, [20, 30, 250]);
    assert_eq!(detector.color(&image), Signal::Red);
}

#[test]
fn nearly_level_line_needs_landing_splash() {
    let mut detector = lines::Detector::default();
    let mut image = vec![60; 1280 * 720 * 4];
    stroke(&mut image, (595, 326), (699, 318), 1, [212, 237, 251]);
    assert_eq!(detector.color(&image), Signal::Unknown);
    stroke(&mut image, (701, 280), (735, 280), 9, [212, 237, 251]);
    assert_eq!(detector.color(&image), Signal::Unknown);
    stroke(&mut image, (708, 257), (730, 257), 8, [212, 237, 251]);
    assert_eq!(detector.color(&image), Signal::White);
}

#[test]
fn short_line_requires_splash_and_rod() {
    let mut detector = lines::Detector::default();
    for (color, expected) in [
        ([215, 240, 252], Signal::White),
        ([35, 40, 232], Signal::Red),
    ] {
        let mut image = vec![65; 1280 * 720 * 4];
        stroke(&mut image, (720, 310), (710, 345), 1, color);
        assert_eq!(detector.color(&image), Signal::Unknown);
        stroke(&mut image, (688, 295), (751, 295), 2, [230, 250, 255]);
        assert_eq!(detector.color(&image), Signal::Unknown);
        stroke(&mut image, (709, 346), (675, 380), 1, [75, 154, 203]);
        assert_eq!(detector.color(&image), expected);
    }
}

#[test]
fn long_shallow_red_needs_both_halves_and_new_foreground_evidence() {
    let mut detector = lines::Detector::default();
    let red = [125, 95, 220];
    for (dy, radius) in [(0, 1), (9, 6)] {
        let mut image = vec![50; 1280 * 720 * 4];
        stroke(&mut image, (480, 362), (880, 362 + dy), radius, red);
        assert!(!detector.long_shallow_red(&image));
    }
    let mut image = vec![50; 1280 * 720 * 4];
    stroke(&mut image, (480, 362), (880, 374), 1, red);
    assert_eq!(detector.color(&image), Signal::Unknown);
    assert!(detector.long_shallow_red(&image));
    detector.background(&image);
    detector.background(&image);
    assert!(!detector.long_shallow_red(&image));
    let mut broken = vec![50; 1280 * 720 * 4];
    stroke(&mut broken, (480, 332), (610, 336), 1, red);
    stroke(&mut broken, (745, 340), (880, 344), 1, red);
    assert!(!detector.long_shallow_red(&broken));
}

#[test]
fn white_is_held_across_brightness_changes_without_a_display_mode_branch() {
    let start = Instant::now();
    let mut reel = Reel::new(start);
    let mut detector = Detector::default();
    let mut image = vec![65; 1280 * 720 * 4];
    for seq in 1..=65 {
        let elapsed = Duration::from_millis(seq * 100);
        let now = start + elapsed;
        let white = if seq % 2 == 0 {
            [255; 3]
        } else {
            [145, 184, 186]
        };
        stroke(&mut image, (620, 175), (695, 408), 1, white);
        let signal = detector.detect(&image, elapsed);
        assert_eq!(
            signal,
            if elapsed < LIFT {
                Signal::Lift
            } else {
                Signal::White
            }
        );
        assert_eq!(
            reel.observe(
                now,
                true,
                Frame {
                    seq,
                    captured: now,
                    signal
                }
            ),
            Action::Keep
        );
    }
}
#[test]
fn delayed_lift_ignores_an_old_frame_and_accepts_the_next_fresh_one() {
    let start = Instant::now();
    let mut reel = Reel::new(start);
    let at = |ms| start + Duration::from_millis(ms);
    let frame = |seq, ms, signal| Frame {
        seq,
        captured: at(ms),
        signal,
    };
    assert_eq!(
        reel.observe(at(40), true, frame(1, 31, Signal::Lift)),
        Action::Keep
    );
    // The observed 219 ms lift with a 188 ms gap must not end the cast.
    assert_eq!(reel.expired(at(219)), None);
    assert_eq!(
        reel.observe(at(240), true, frame(2, 45, Signal::Red)),
        Action::Keep
    );
    assert_eq!(reel.latest, at(31));
    assert_eq!(reel.effective_signal(), Signal::Lift);
    assert!(reel.waiting);
    assert_eq!(
        reel.observe(at(300), true, frame(3, 269, Signal::Lift)),
        Action::Keep
    );
    assert!(!reel.waiting);
    assert_eq!(reel.latest, at(269));
    assert_eq!(reel.expired(at(630)), Some("frame_timeout"));
}

#[test]
fn only_fresh_post_release_observations_authorize_down() {
    let start = Instant::now();
    let mut reel = Reel::new(start);
    reel.changed = start + Duration::from_millis(20);
    let now = start + Duration::from_millis(100);
    let frame = |seq, captured| Frame {
        seq,
        captured,
        signal: Signal::White,
    };
    assert_eq!(reel.observe(now, false, frame(1, start)), Action::Keep);
    assert_eq!(
        reel.observe(
            now,
            false,
            frame(2, reel.changed + RELEASE - Duration::from_millis(1))
        ),
        Action::Keep
    );
    assert_eq!(
        reel.observe(now, false, frame(3, reel.changed + RELEASE)),
        Action::Down
    );
    assert_eq!(
        reel.observe(now, false, frame(3, now)),
        Action::End("invalid_frame")
    );
    assert_eq!(
        reel.observe(now + STALE + Duration::from_millis(1), false, frame(4, now)),
        Action::Keep
    );
    assert!(reel.waiting);
    assert_eq!(reel.latest, reel.changed + RELEASE);
    assert_eq!(
        reel.observe(now + MAX_GAP, false, frame(5, now)),
        Action::End("frame_timeout")
    );
}

#[test]
fn a_catch_like_sleeve_cannot_finish_a_winding_cast_during_a_badge_gap() {
    let mut image = vec![65; 1280 * 720 * 4];
    stroke(&mut image, (5, 384), (126, 384), 1, [120; 3]);
    stroke(&mut image, (42, 404), (96, 420), 2, [230; 3]);
    assert!(caught(&image));
    assert!(!spool::visible(&image) && !spool::rod(&image));
    assert_ne!(Detector::default().detect(&image, LIFT), Signal::Caught);
    // Even if the precise outline is obscured, the side of the drum remains.
    stroke(&mut image, (1201, 669), (1205, 669), 2, [238; 3]);
    stroke(&mut image, (25, 15), (50, 15), 2, [238; 3]);
    let mut detector = Detector {
        spool_seen: true,
        ..Default::default()
    };
    for i in 0..3 {
        assert!(!matches!(
            detector.detect(&image, LIFT + FRAME * i),
            Signal::Caught | Signal::Idle | Signal::Rod
        ));
    }
    // The reel guard must not suppress safety stops.
    stroke(&mut image, (25, 15), (50, 15), 2, [65; 3]);
    assert_eq!(detector.detect(&image, LIFT + FRAME * 3), Signal::Blocked);
}

#[test]
fn wheel_loss_requires_continuous_evidence_and_never_releases_on_a_single_gap() {
    let mut image = vec![65; 1280 * 720 * 4];
    stroke(&mut image, (25, 15), (50, 15), 2, [238; 3]);
    let mut detector = Detector {
        spool_seen: true,
        ..Default::default()
    };
    let start = Instant::now();
    let mut reel = Reel::new(start);
    reel.latest = start + LIFT;
    for i in 0..6 {
        // Two blank samples, the wheel returns, then three clear samples.
        let color = if i == 2 { [235; 3] } else { [65; 3] };
        stroke(&mut image, (1201, 669), (1205, 669), 2, color);
        let elapsed = LIFT + FRAME * i;
        let captured = start + elapsed;
        let signal = detector.detect(&image, elapsed);
        let action = reel.observe(
            captured,
            true,
            Frame {
                seq: i as u64 + 1,
                captured,
                signal,
            },
        );
        assert_eq!(
            action,
            if i == 5 {
                Action::End("idle")
            } else {
                Action::Keep
            }
        );
    }
}

// Two anglers on screen. The other player's sleeve satisfies the old catch
// heuristic while the reel is still turning. This test never sends input.
#[test]
#[ignore = "set REEL_PAIR_VIDEO to the local 30fps two-angler recording"]
fn replay_two_anglers() {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };
    let source = std::env::var_os("REEL_PAIR_VIDEO").unwrap();
    let width: usize = std::env::var("REEL_WIDTH")
        .unwrap_or_else(|_| "1920".into())
        .parse()
        .unwrap();
    let height: usize = std::env::var("REEL_HEIGHT")
        .map(|value| value.parse().unwrap())
        .unwrap_or(width * 9 / 16);
    let filters = format!(
        "trim=start_frame=210:end_frame=390,setpts=PTS-STARTPTS,scale={width}:{height}:flags=area"
    );
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "2", "-i"])
        .arg(source)
        .args([
            "-vf",
            &filters,
            "-fps_mode",
            "passthrough",
            "-frames:v",
            "180",
        ])
        .args(["-pix_fmt", "bgra", "-f", "rawvideo", "-"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stream = child.stdout.take().unwrap();
    let mut raw = vec![0; width * height * 4];
    let mut image = vec![0; 1280 * 720 * 4];
    let scale = Scaler::new(width, height);
    let start = Instant::now();
    let mut edges = Edges::default();
    let mut detector = Detector::default();
    let mut cast: Option<Reel> = None;
    let mut held = false;
    let mut events = Vec::new();
    let mut result = None;
    let mut false_catches = 0;
    let mut red_frames = Vec::new();
    for i in 210..390 {
        stream.read_exact(&mut raw).unwrap();
        if result.is_some() {
            continue;
        }
        scale.render(&raw, Area(0, 0, width, height), &mut image);
        let now = start + Duration::from_secs_f64(i as f64 / 30.0);
        let Some(state) = cast.as_mut() else {
            if edges.observe(vision::detect(&image), REEL, now) == Some(Prompt::Reel) {
                cast = Some(Reel::new(now));
                held = true;
                events.push((i, Signal::Lift, Action::Down));
            }
            continue;
        };
        if (240..360).contains(&i) && caught(&image) {
            false_catches += 1;
        }
        let signal = detector.detect(&image, now - state.start);
        if signal == Signal::Red {
            red_frames.push(i);
        }
        let frame = Frame {
            seq: state.seq + 1,
            captured: now,
            signal,
        };
        let action = state.observe(now, held, frame);
        match action {
            Action::Keep => continue,
            Action::End(reason) => result = Some((i, reason)),
            Action::Up => held = false,
            Action::Down => held = true,
        }
        state.changed = now;
        events.push((i, signal, action));
    }
    assert!(child.wait().unwrap().success());
    eprintln!("{width} false catch candidates={false_catches} actions={events:?}");
    eprintln!("red frames {red_frames:?}");
    assert!(red_frames.iter().all(|i| (302..=339).contains(i)));
    assert_eq!(result, Some((361, "rod")));
    assert!(matches!(
        events.get(1),
        Some((302..=308, Signal::Red, Action::Up))
    ));
    assert!(events
        .iter()
        .any(|(i, _, a)| *i > 310 && *a == Action::Down));
}

// Optional local fixture. Only the decoder reads the recording. No desktop
// capture or system input is used, including during hook confirmation.
#[test]
#[ignore = "set REEL_VIDEO to the 1080p30 five-bite recording and install ffmpeg"]
fn replay_bites() {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };
    let path = std::env::var_os("REEL_VIDEO").unwrap();
    let scale = Scaler::new(1920, 1080);
    let mut raw = vec![0; 1920 * 1080 * 4];
    let mut image = vec![0; 1280 * 720 * 4];
    let mut passed = 0;
    for offset in [52, 67, 86, 100, 115] {
        let mut child = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-threads",
                "2",
                "-ss",
                &offset.to_string(),
                "-i",
            ])
            .arg(&path)
            .args(["-t", "6.5", "-pix_fmt", "bgra", "-f", "rawvideo", "-"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut reader = child.stdout.take().unwrap();
        let mut edges = Edges::default();
        let mut detector = Detector::default();
        let mut reel: Option<Reel> = None;
        let mut down = false;
        let mut actions = vec![];
        let mut end = None;
        let mut idle_seen = false;
        let base = Instant::now();
        for n in 0..195 {
            reader.read_exact(&mut raw).unwrap();
            let now = base + Duration::from_secs_f64(n as f64 / 30.);
            let time = offset as f64 + n as f64 / 30.;
            if end.is_some() && (idle_seen || n % 6 != 0) {
                continue;
            }
            scale.render(&raw, Area(0, 0, 1920, 1080), &mut image);
            if end.is_some() {
                idle_seen = idle(&image);
                continue;
            }
            if let Some(state) = reel.as_mut() {
                let signal = detector.detect(&image, now - state.start);
                if signal != state.signal {
                    eprintln!("{time:.3} {signal:?}");
                }
                match state.observe(
                    now,
                    down,
                    Frame {
                        seq: state.seq + 1,
                        captured: now,
                        signal,
                    },
                ) {
                    Action::Keep => continue,
                    Action::End(reason) => {
                        end = Some(reason);
                        if !down {
                            continue;
                        }
                        down = false;
                    }
                    Action::Up => down = false,
                    Action::Down => down = true,
                }
                state.changed = now;
            } else if edges.observe(vision::detect(&image), REEL, now) == Some(Prompt::Reel) {
                reel = Some(Reel::new(now));
                down = true;
            } else {
                continue;
            }
            actions.push((time, down));
        }
        assert!(child.wait().unwrap().success());
        eprintln!("{offset} {actions:?} end={end:?} idle_seen={idle_seen}");
        if actions.len() == 2 && actions[0].1 && !actions[1].1 && end == Some("caught") && idle_seen
        {
            passed += 1;
        }
    }
    assert_eq!(passed, 5);
}

#[test]
fn sunset_long_lines_need_two_clear_flanks_and_a_slope() {
    let mut detector = lines::Detector::default();
    let water = [60, 85, 152, 255].repeat(1280 * 720);
    for (color, expected) in [
        ([226, 242, 253], Signal::White),
        ([42, 208, 251], Signal::Yellow),
    ] {
        let mut image = water.clone();
        stroke(&mut image, (390, 375), (780, 362), 1, color);
        assert_eq!(detector.color(&image), expected);
        for (y, radius) in [(375, 1), (362, 9)] {
            let mut scene = water.clone();
            stroke(&mut scene, (390, 375), (780, y), radius, color);
            assert_eq!(detector.color(&scene), Signal::Unknown);
        }
        stroke(&mut image, (400, 250), (840, 470), 1, [20, 25, 245]);
        assert_eq!(detector.color(&image), Signal::Red);
    }
}
