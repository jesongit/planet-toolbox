use super::*;

#[test]
fn one_run_per_sustained_banner_even_through_capture_restarts() {
    let mut trigger = Trigger::default();
    let t = Instant::now();
    assert!(!trigger.update(true, t));
    trigger.interrupt();
    assert!(!trigger.update(true, t));
    assert!(trigger.update(true, t));
    trigger.interrupt();
    assert!(!trigger.update(true, t));
    assert!(!trigger.update(false, t));
    assert!(!trigger.update(true, t));
    assert!(!trigger.update(false, t));
    assert!(!trigger.update(false, t + super::super::ABSENCE));
    assert!(!trigger.update(true, t + pace::STEP));
    assert!(trigger.update(true, t + pace::STEP + pace::SAMPLE));
}

#[test]
fn switches_are_one_shot_and_require_positive_feedback_before_close() {
    let mut rows = [
        vision::Row {
            y: 316,
            enabled: false,
        },
        vision::Row {
            y: 395,
            enabled: true,
        },
        vision::Row {
            y: 474,
            enabled: false,
        },
    ];
    assert_eq!(next_row(&[], 0), None);
    assert_eq!(next_row(&rows, 0), Some(Action::Switch(1, 316)));
    assert_eq!(next_row(&rows, 1), None);
    rows[0].enabled = true;
    assert_eq!(next_row(&rows, 1), Some(Action::Switch(3, 474)));
    assert_eq!(next_row(&rows, 3), None);
    rows[2].enabled = true;
    assert_eq!(next_row(&rows, 3), Some(Action::Close));
    assert_eq!(next_row(&rows, 0), Some(Action::Close));
    assert_eq!(next_row(&rows[..2], 3), None);
    rows[0].enabled = false;
    assert_eq!(next_row(&rows, 3), None);
}

#[test]
fn blank_and_generic_dialog_do_not_authorize() {
    for g in [0, 90, 150, 240, 255] {
        let p = vec![g; 1280 * 720 * 4];
        assert_eq!(vision::banner(&p), vision::Banner::Absent);
        assert!(!vision::confirm(&p));
        assert!(vision::panel(&p).is_none());
    }
    assert_eq!(failure(win::FOREGROUND), "focus");
    assert_eq!(failure(win::OBSCURED), "blocked");
    assert_eq!(failure("manual_stop"), "manual_stop");
}

// Optional local input. Decode into memory only. No screenshot or video in the repo.
#[test]
#[ignore = "本机 GATHER_VIDEO 访客登岛样本，需 ffmpeg"]
fn visitor_replay() {
    use crate::realtime::scaler::{Area, Scaler};
    let video = std::env::var_os("GATHER_VIDEO").unwrap();
    for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440)] {
        let raw = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-i"])
            .arg(&video)
            .args([
                "-vf",
                &format!(r"select=eq(n\,135)+eq(n\,590)+eq(n\,675)+eq(n\,750),scale={w}:{h}"),
                "-fps_mode",
                "passthrough",
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        assert!(raw.status.success());
        let full = Scaler::new(w, h);
        let frames: Vec<_> = raw
            .stdout
            .chunks_exact(w * h * 4)
            .map(|frame| {
                let mut p = vec![0; 1280 * 720 * 4];
                full.render(frame, full.crop, &mut p);
                p
            })
            .collect();
        let [home, off, confirm, on] = frames.as_slice() else {
            panic!("expected four frames")
        };
        let mut p = vec![0; 1280 * 720 * 4];
        for enabled in [false, true] {
            let plan = Scaler::assists(w, h, false, false, false).arrival(enabled);
            plan.render(&raw.stdout[..w * h * 4], Area(0, 0, w, h), &mut p);
            assert_eq!(
                vision::banner(&p) == vision::Banner::Arrival,
                enabled,
                "arrival {w}"
            );
        }
        let Some(Action::Open(x, y)) = Step::Icon.detect(home, 0) else {
            panic!("icon {w}")
        };
        assert!((120..140).contains(&x) && (33..53).contains(&y));
        assert_eq!(Step::Closed.detect(home, 1), Some(Action::Done));
        assert_eq!(Step::List.detect(home, 0), None);
        assert_eq!(Step::Confirm.detect(off, 1), None);
        assert_eq!(
            Step::Confirm.detect(confirm, 1),
            Some(Action::Allow),
            "confirm {w}"
        );
        assert_eq!(Step::List.detect(on, 1), Some(Action::Close), "on {w}");
        assert_eq!(Step::List.detect(off, 1), None);
        let mut wrong = confirm.clone();
        for y in 325..346 {
            wrong[(y * 1280 + 640) * 4..(y * 1280 + 775) * 4].fill(230);
        }
        assert!(!vision::confirm(&wrong));
        let mut mixed = off.clone();
        for (dy, source) in [(80, on), (160, off)] {
            for y in 280..353 {
                let row = |y: usize| (y * 1280 + 40) * 4..(y * 1280 + 418) * 4;
                mixed[row(y + dy)].copy_from_slice(&source[row(y)]);
            }
        }
        let rows = vision::panel(&mixed).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.enabled).collect::<Vec<_>>(),
            [false, true, false]
        );
        assert!(matches!(
            Step::List.detect(&mixed, 0),
            Some(Action::Switch(1, 314..=318))
        ));
        mixed[280 * 5120..353 * 5120].copy_from_slice(&on[280 * 5120..353 * 5120]);
        assert!(matches!(
            Step::List.detect(&mixed, 1),
            Some(Action::Switch(3, 474..=478))
        ));
        for y in 460..490 {
            mixed[(y * 1280 + 294) * 4..(y * 1280 + 353) * 4].fill(185);
        }
        assert_eq!(Step::List.detect(&mixed, 1), None);
    }
}

#[test]
#[ignore = "本机 GATHER_PNG_DIR 无损原图，覆盖真实监控裁剪和变长昵称"]
fn native_gather_frames() {
    use crate::realtime::scaler::{Area, Scaler};
    let dir = std::path::PathBuf::from(std::env::var_os("GATHER_PNG_DIR").unwrap());
    let load = |id: &str| {
        let bytes = std::fs::read(dir.join(format!("星布谷地-20261223-{id}.png"))).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut rgba).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (2560, 1440, png::ColorType::Rgba)
        );
        rgba
    };
    let full = Scaler::new(2560, 1440);
    let mut raw = load("181702-047");
    assert!(matches!(
        Step::Icon.detect(&full.normalize(&raw), 0),
        Some(Action::Open(..))
    ));
    for px in raw.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    for other in [false, true] {
        let plan = Scaler::assists(2560, 1440, other, other, other).arrival(true);
        let Area(l, t, r, b) = plan.crop;
        let crop = (t..b)
            .flat_map(|y| raw[(y * 2560 + l) * 4..(y * 2560 + r) * 4].iter().copied())
            .collect::<Vec<_>>();
        let mut plane = vec![0; 1280 * 720 * 4];
        plan.render(&crop, plan.crop, &mut plane);
        let mut trigger = Trigger::default();
        let now = Instant::now();
        assert!(!trigger.observe(&plane, now));
        assert!(trigger.observe(&plane, now + pace::SAMPLE));
        assert!(!trigger.observe(&plane, now + pace::SAMPLE * 2));
        // Replay a stacked and horizontally displaced notice, without the avatar.
        let mut shifted = vec![0; plane.len()];
        for y in 165..240 {
            let start = (1280 * y + 990) * 4;
            let dst = start + 4 * (1280 * 92 + 17);
            shifted[dst..dst + 235 * 4].copy_from_slice(&plane[start..start + 235 * 4]);
        }
        assert_eq!(vision::banner(&shifted), vision::Banner::Arrival);
        for y in 296..313 {
            shifted[(1280 * y + 1017) * 4..(1280 * y + 1033) * 4].fill(105);
        }
        assert_eq!(vision::banner(&shifted), vision::Banner::Other);
    }
    let panel = full.normalize(&load("181708-957"));
    assert!(matches!(
        Step::List.detect(&panel, 0),
        Some(Action::Switch(1, 314..=318))
    ));
    let dialog = full.normalize(&load("181717-831"));
    assert_eq!(Step::Confirm.detect(&dialog, 1), Some(Action::Allow));
    for p in [
        panel,
        dialog,
        full.normalize(&load("171249-937")),
        full.normalize(&load("171247-097")),
    ] {
        assert_ne!(vision::banner(&p), vision::Banner::Arrival);
    }
}
