use super::*;

#[test]
fn retry_needs_an_unsent_icon_miss_and_an_idle_pointer() {
    let mut retry = IconRetry::default();
    let miss = cooking::desktop::POINTER_MOVED;
    assert_eq!(failure(miss), "pointer_moved");
    for step in [
        Step::List,
        Step::Confirm,
        Step::Closed,
        Step::Summary,
        Step::SummaryClosed,
    ] {
        assert!(!retry.begin(step, miss));
    }
    for e in [
        win::FOREGROUND,
        "manual_stop",
        cooking::desktop::POINT_BLOCKED,
        "系统未接受点击，请检查游戏与工具箱的运行权限",
    ] {
        assert!(!retry.begin(Step::Icon, e));
    }
    assert!(retry.begin(Step::Icon, miss));
    let t = Instant::now();
    let wait = crate::timing::gather::POINTER_STABLE;
    assert!(!retry.ready(t, Some((3, 4))));
    assert!(!retry.ready(t + wait, Some((4, 4))));
    assert!(!retry.ready(t + 2 * wait, None));
    assert!(!retry.ready(t + 3 * wait, Some((4, 4))));
    assert!(retry.ready(t + 4 * wait, Some((4, 4))));
    assert!(!retry.begin(Step::Icon, miss));
}

#[test]
fn whitelist_off_never_touches_the_font_and_invalid_fonts_fail_closed() {
    let mut list = GatherWhitelist {
        enabled: false,
        names: vec!["甲".into()],
    };
    assert!(Templates::load(&list, || panic!("disabled")).is_ok());
    list.enabled = true;
    assert_eq!(
        Templates::load(&list, || None).err(),
        Some("game_path_missing")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = || Some(dir.path().join("bad.ttf"));
    assert_eq!(Templates::load(&list, path).err(), Some("font_missing"));
    std::fs::write(path().unwrap(), b"invalid").unwrap();
    assert_eq!(Templates::load(&list, path).err(), Some("font_invalid"));
}

fn observe(step: Step, p: &[u8], list: &GatherWhitelist, pass: &Pass) -> Option<Review> {
    let templates =
        Templates::load(list, || std::env::var_os("GATHER_FONT").map(Into::into)).unwrap();
    Review::observe(step, p, list, pass, &templates)
}

fn panel_png(key: &str) -> Vec<u8> {
    use crate::realtime::scaler::Scaler;
    let bytes = std::fs::read(std::env::var_os(key).unwrap()).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgba).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    Scaler::new(info.width as usize, info.height as usize).normalize(&rgba)
}

#[test]
#[ignore = "本机 GATHER_LIMIT_PNG 及 GATHER_ROW_PNG、GATHER_ROW_NAME，含采集次数上限"]
fn limit_replay() {
    let panel = panel_png("GATHER_ROW_PNG");
    let toast = panel_png("GATHER_LIMIT_PNG");
    let name = std::env::var("GATHER_ROW_NAME").unwrap();
    assert!(!notice::limited(&panel));
    assert!(notice::limited(&toast));
    assert!(!notice::full(&toast));
    for list_enabled in [false, true] {
        let list = GatherWhitelist {
            enabled: list_enabled,
            names: vec![name.clone()],
        };
        for when in [Step::Confirm, Step::List] {
            let mut pass = Pass::default();
            assert!(observe(Step::List, &toast, &list, &pass).is_none());
            let first = observe(Step::List, &panel, &list, &pass).unwrap();
            let Action::Switch(1, y) = first.action else {
                panic!("first switch")
            };
            pass.selected(1, y, &first);
            let refused = observe(when, &toast, &list, &pass).unwrap();
            assert_eq!(refused.action, Action::Limited);
            pass.pending = None;
            let done = observe(Step::List, &toast, &list, &pass).unwrap();
            assert_eq!(done.action, Action::Close);
            assert_eq!(done.skipped, [(1, "already_handled")]);
            let pass = Pass::default();
            assert!(matches!(
                observe(Step::List, &panel, &list, &pass).unwrap().action,
                Action::Switch(1, _)
            ));
        }
    }
    let mut broken = toast.clone();
    for y in 176..192 {
        broken[(y * 1280 + 674) * 4..(y * 1280 + 693) * 4].fill(65);
    }
    assert!(!notice::limited(&broken));
    let mut full = panel.clone();
    for y in 254..269 {
        full.copy_within(
            (1280 * y + 395) * 4..(1280 * y + 406) * 4,
            (1280 * y + 376) * 4,
        );
    }
    assert!(notice::full(&full));
    assert_eq!(detect(Step::List, &full, 0), Some(Action::Close));
    full[280 * 5120..354 * 5120].fill(0);
    assert_eq!(detect(Step::List, &full, 0), Some(Action::Close));
    // Moving the fixed text around a longer nickname must preserve detection.
    let mut longer = toast.clone();
    for y in 174..194 {
        let col = |x: usize| (y * 1280 + x) * 4;
        longer[col(490)..col(808)].fill(65);
        longer[col(484)..col(518)].copy_from_slice(&toast[col(501)..col(535)]);
        longer[col(605)..col(779)].copy_from_slice(&toast[col(588)..col(762)]);
    }
    assert!(notice::limited(&longer));
}

#[test]
fn limit_skips_only_the_attempted_row_in_this_pass() {
    let rows = [315, 395].map(|y| vision::Row { y, enabled: false });
    for enabled in [false, true] {
        let list = GatherWhitelist {
            enabled,
            names: vec!["甲".into(), "乙".into()],
        };
        let select = |pass: &Pass| {
            Review::filter(&rows, &list, pass, |row| {
                assert!(enabled);
                Ok(if row.y == 315 {
                    "甲".into()
                } else {
                    "乙".into()
                })
            })
            .unwrap()
        };
        let mut pass = Pass::default();
        let first = select(&pass);
        pass.selected(1, 315, &first);
        pass.pending = None;
        let next = select(&pass);
        assert_eq!(next.skipped, [(1, "already_handled")]);
        assert_eq!(next.action, Action::Switch(2, 395));
        assert_eq!(select(&Pass::default()).action, Action::Switch(1, 315));
    }
}

#[test]
#[ignore = "本机 GATHER_ROW_PNG 与 GATHER_ROW_NAME，回放访客行，需 GATHER_FONT"]
fn row_templates() {
    let expected = std::env::var("GATHER_ROW_NAME").unwrap();
    let panel = panel_png("GATHER_ROW_PNG");
    let mut list = GatherWhitelist {
        enabled: true,
        names: vec![expected],
    };
    let review = observe(Step::List, &panel, &list, &Pass::default()).unwrap();
    assert!(matches!(review.action, Action::Switch(1, 314..=318)));
    assert!(observe(Step::List, &panel, &list, &Pass::default()).unwrap() == review);
    // A one-character difference of the same length is still a refusal.
    list.names[0].pop();
    list.names[0].push('※');
    let mismatch = observe(Step::List, &panel, &list, &Pass::default()).unwrap();
    assert_eq!(mismatch.action, Action::Close);
    assert_eq!(mismatch.skipped, [(1, "name_text_mismatch")]);
    check_name(&panel, "GATHER_ROW_NAME");
}

#[test]
fn one_run_per_sustained_banner_even_through_capture_restarts() {
    let mut trigger = Latch::default();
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
fn gray_pending_requests_do_not_use_capacity_or_repeat() {
    let mut rows = [315, 395, 475, 555].map(|y| vision::Row { y, enabled: false });
    let mut pass = Pass::default();
    let all = GatherWhitelist::default();
    let select = |rows: &[vision::Row], pass: &Pass| {
        Review::filter(rows, &all, pass, |_| panic!("whitelist disabled"))
    };
    assert!(select(&[], &pass).is_none());
    for i in 0..4 {
        let review = select(&rows, &pass).unwrap();
        assert_eq!(review.action, Action::Switch(i + 1, rows[i].y));
        pass.selected(i + 1, rows[i].y, &review);
    }
    assert_eq!(select(&rows, &pass).unwrap().action, Action::Close);
    let mut pass = Pass::default();
    rows[0].enabled = true;
    rows[1].enabled = true;
    let third = select(&rows, &pass).unwrap();
    assert_eq!(third.action, Action::Switch(3, 475));
    pass.selected(3, 475, &third);
    assert_eq!(select(&rows, &pass).unwrap().action, Action::Switch(4, 555));
    rows[2].enabled = true;
    let full = select(&rows, &pass).unwrap();
    assert_eq!(full.action, Action::Close);
    assert_eq!(full.enabled, Some(3));
}

fn detect(step: Step, p: &[u8], previous: usize) -> Option<Action> {
    let mut pass = Pass::default();
    if previous > 0 {
        pass.attempted.push((previous - 1, None));
    }
    observe(step, p, &GatherWhitelist::default(), &pass).map(|r| r.action)
}

#[test]
fn summary_needs_title_and_close_on_consecutive_frames_and_only_clicks_once() {
    use crate::realtime::scaler::Scaler;
    let p = vision::summary_fixture();
    let mut plane = vec![0; p.len()];
    let plan = Scaler::assists(1280, 720, false, false, false).gather(true);
    plan.render(&p, Scaler::new(1280, 720).crop, &mut plane);
    let cover = |x: usize, y: usize, w: usize, h: usize| {
        let mut v = plane.clone();
        for line in y..y + h {
            let i = 4 * (line * 1280 + x);
            v[i..i + 4 * w].fill(0);
        }
        v
    };
    for glyph in 0..6 {
        assert_eq!(
            detect(Step::Summary, &cover(220 + glyph * 29, 104, 29, 28), 0),
            None
        );
    }
    let no_x = cover(1065, 126, 8, 8);
    let no_title = cover(220, 104, 174, 28);
    let blank = vec![0; plane.len()];
    for invalid in [&no_x, &no_title, &blank] {
        assert_eq!(detect(Step::Summary, invalid, 0), None);
        assert_eq!(detect(Step::SummaryClosed, invalid, 0), None);
    }
    assert_eq!(detect(Step::Summary, &plane, 0), Some(Action::CloseSummary));
    assert_eq!(detect(Step::SummaryClosed, &plane, 0), None);
    assert_eq!(detect(Step::List, &plane, 0), None);
    let mut trigger = Trigger::default();
    let t = Instant::now();
    let at = |i| t + pace::SAMPLE * i;
    assert_eq!(trigger.detect(&plane, t), Err(Reason::SummaryConfirm));
    trigger.interrupt();
    assert_eq!(trigger.observe(&plane, at(1)), None);
    assert_eq!(trigger.detect(&no_x, at(2)), Err(Reason::SummaryButton));
    assert_eq!(trigger.observe(&plane, at(3)), None);
    assert_eq!(trigger.observe(&plane, at(4)), Some(Request::Summary));
    trigger.interrupt();
    for i in 5..10 {
        assert_eq!(trigger.observe(&no_title, at(i)), None);
    }
    assert_eq!(
        trigger.detect(&plane, at(10)),
        Err(Reason::SummarySuppressed)
    );
    assert_eq!(trigger.observe(&blank, at(11)), None);
    assert_eq!(
        trigger.observe(&blank, at(11) + super::super::ABSENCE),
        None
    );
    assert_eq!(trigger.observe(&plane, t + pace::STEP), None);
    assert_eq!(
        trigger.observe(&plane, t + pace::STEP + pace::SAMPLE),
        Some(Request::Summary)
    );
}

#[test]
#[ignore = "本机 GATHER_SUMMARY_PNG 好友互动总结原图"]
fn native_summary_frame() {
    let p = panel_png("GATHER_SUMMARY_PNG");
    assert_eq!(detect(Step::Summary, &p, 0), Some(Action::CloseSummary));
    assert_eq!(detect(Step::SummaryClosed, &p, 0), None);
    assert_eq!(vision::SUMMARY_CLOSE, (1062, 123));
    for step in [Step::Icon, Step::List, Step::Confirm, Step::Closed] {
        assert_eq!(detect(step, &p, 0), None);
    }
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
        check_name(off, "GATHER_VIDEO_NAME");
        check_name(on, "GATHER_VIDEO_NAME");
        let mut p = vec![0; 1280 * 720 * 4];
        for enabled in [false, true] {
            let plan = Scaler::assists(w, h, false, false, false).gather(enabled);
            plan.render(&raw.stdout[..w * h * 4], Area(0, 0, w, h), &mut p);
            assert_eq!(
                vision::banner(&p) == vision::Banner::Arrival,
                enabled,
                "arrival {w}"
            );
        }
        let Some(Action::Open(x, y)) = detect(Step::Icon, home, 0) else {
            panic!("icon {w}")
        };
        assert!((120..140).contains(&x) && (33..53).contains(&y));
        assert_eq!(close::Signal::read(home), close::Signal::Home);
        assert_eq!(detect(Step::List, home, 0), None);
        assert_eq!(detect(Step::Confirm, off, 1), None);
        assert_eq!(
            detect(Step::Confirm, confirm, 1),
            Some(Action::Allow),
            "confirm {w}"
        );
        assert_eq!(detect(Step::List, on, 1), Some(Action::Close), "on {w}");
        assert_eq!(detect(Step::List, off, 1), Some(Action::Close));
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
            detect(Step::List, &mixed, 0),
            Some(Action::Switch(1, 314..=318))
        ));
        if let Ok(expected) = std::env::var("GATHER_VIDEO_NAME") {
            let list = GatherWhitelist {
                enabled: true,
                names: vec![expected],
            };
            let duplicate = observe(Step::List, &mixed, &list, &Pass::default()).unwrap();
            assert_eq!(duplicate.action, Action::Close);
            assert_eq!(
                duplicate.skipped,
                [(1, "duplicate_name"), (3, "duplicate_name")]
            );
            let mut hidden = mixed.clone();
            // The first two names are covered. Only the third switch is eligible.
            for y in (300..335).chain(380..415) {
                hidden[(1280 * y + 115) * 4..(1280 * y + 281) * 4].fill(245);
            }
            let third = observe(Step::List, &hidden, &list, &Pass::default()).unwrap();
            assert_eq!(third.skipped, [(1, "name_missing")]);
            assert_eq!(third.action, Action::Switch(3, rows[2].y));
            // The stock confirmation check never needs a name.
            let dialog = observe(Step::Confirm, confirm, &list, &Pass::default()).unwrap();
            assert!(dialog.names.is_empty());
            assert_eq!(dialog.action, Action::Allow);
        }
        mixed[280 * 5120..353 * 5120].copy_from_slice(&on[280 * 5120..353 * 5120]);
        assert!(matches!(
            detect(Step::List, &mixed, 1),
            Some(Action::Switch(3, 474..=478))
        ));
        for y in 460..490 {
            mixed[(y * 1280 + 294) * 4..(y * 1280 + 353) * 4].fill(185);
        }
        assert_eq!(detect(Step::List, &mixed, 1), None);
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
    assert_eq!(
        detect(Step::SummaryClosed, &full.normalize(&raw), 0),
        Some(Action::Done)
    );
    assert!(matches!(
        detect(Step::Icon, &full.normalize(&raw), 0),
        Some(Action::Open(..))
    ));
    for px in raw.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    for other in [false, true] {
        let plan = Scaler::assists(2560, 1440, other, other, other).gather(true);
        let Area(l, t, r, b) = plan.crop;
        let crop = (t..b)
            .flat_map(|y| raw[(y * 2560 + l) * 4..(y * 2560 + r) * 4].iter().copied())
            .collect::<Vec<_>>();
        let mut plane = vec![0; 1280 * 720 * 4];
        plan.render(&crop, plan.crop, &mut plane);
        let mut trigger = Trigger::default();
        let now = Instant::now();
        assert_eq!(trigger.observe(&plane, now), None);
        assert_eq!(
            trigger.observe(&plane, now + pace::SAMPLE),
            Some(Request::Visitors)
        );
        assert_eq!(trigger.observe(&plane, now + pace::SAMPLE * 2), None);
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
    assert_eq!(detect(Step::SummaryClosed, &panel, 0), Some(Action::Done));
    check_name(&panel, "GATHER_PNG_NAME");
    assert!(matches!(
        detect(Step::List, &panel, 0),
        Some(Action::Switch(1, 314..=318))
    ));
    let dialog = full.normalize(&load("181717-831"));
    assert_eq!(detect(Step::Confirm, &dialog, 1), Some(Action::Allow));
    for p in [
        panel,
        dialog,
        full.normalize(&load("171249-937")),
        full.normalize(&load("171247-097")),
    ] {
        assert_ne!(vision::banner(&p), vision::Banner::Arrival);
    }
}

fn check_name(p: &[u8], key: &str) {
    let Ok(expected) = std::env::var(key) else {
        return;
    };
    let rows = vision::panel(p).unwrap();
    let mut list = GatherWhitelist {
        enabled: true,
        names: vec![expected],
    };
    let review = observe(Step::List, p, &list, &Pass::default()).unwrap();
    assert!(review.names[0].as_ref().ok() == list.names.first());
    assert_eq!(
        review.action,
        if rows[0].enabled {
            Action::Close
        } else {
            Action::Switch(1, rows[0].y)
        }
    );
    if rows[0].enabled {
        return;
    }
    list.names[0].pop();
    let denied = observe(Step::List, p, &list, &Pass::default()).unwrap();
    assert_eq!(denied.action, Action::Close);
    assert_eq!(denied.skipped, [(1, "name_length_mismatch")]);
    list.enabled = false;
    let all = observe(Step::List, p, &list, &Pass::default()).unwrap();
    assert!(all.names.is_empty());
    assert_eq!(all.action, Action::Switch(1, rows[0].y));
}

#[test]
fn whitelist_binds_each_switch_to_its_own_full_name() {
    let mut rows = [316, 396, 476].map(|y| vision::Row { y, enabled: false });
    let mut list = GatherWhitelist {
        enabled: true,
        names: vec![],
    };
    assert_eq!(
        Review::filter(&rows, &list, &Pass::default(), |_| panic!("empty list"))
            .unwrap()
            .action,
        Action::Close
    );
    list.names = vec!["小星".into(), "星星".into()];
    let read = |row: &vision::Row| {
        Ok(match row.y {
            316 => "小星星",
            396 => "小星",
            _ => "星星",
        }
        .to_owned())
    };
    let allowed = Review::filter(&rows, &list, &Pass::default(), read).unwrap();
    assert_eq!(allowed.action, Action::Switch(2, 396));
    assert_eq!(allowed.skipped, [(1, "name_length_mismatch")]);
    let swapped = Review::filter(&rows, &list, &Pass::default(), |row| {
        Ok(match row.y {
            316 => "小星星",
            396 => "星星",
            _ => "小星",
        }
        .to_owned())
    })
    .unwrap();
    assert!(swapped != allowed);
    let mut pass = Pass::default();
    pass.selected(2, 396, &allowed);
    let next = Review::filter(&rows, &list, &pass, read).unwrap();
    assert_eq!(next.action, Action::Switch(3, 476));
    rows[1].enabled = true;
    assert_eq!(
        Review::filter(&rows, &list, &pass, read).unwrap().action,
        Action::Switch(3, 476)
    );
    pass.selected(3, 476, &next);
    assert_eq!(
        Review::filter(&rows, &list, &pass, read).unwrap().action,
        Action::Close
    );
}

#[test]
fn uncertain_and_duplicate_rows_never_match() {
    let rows = [316, 396, 476].map(|y| vision::Row { y, enabled: false });
    let list = GatherWhitelist {
        enabled: true,
        names: vec!["星".into()],
    };
    let review = Review::filter(&rows, &list, &Pass::default(), |row| {
        if row.y == 316 {
            Err("name_obscured")
        } else {
            Ok("星".into())
        }
    })
    .unwrap();
    assert_eq!(review.action, Action::Close);
    assert_eq!(
        review.skipped,
        [
            (1, "name_obscured"),
            (2, "duplicate_name"),
            (3, "duplicate_name")
        ]
    );
    let review = Review::filter(&rows, &list, &Pass::default(), |_| Err("font_missing")).unwrap();
    assert_eq!(review.action, Action::Close);
    assert_eq!(review.skipped.len(), 3);
    assert_eq!(
        Templates::default().identify(&vec![255; 1280 * 720 * 4], &rows[0]),
        Err("name_missing")
    );
}

#[test]
fn policy_edit_cancels_pending_input_and_failed_edits_retain_the_list() {
    let state = Control::default();
    let mut ready = super::super::Persistence::default();
    ready.settings_ready = true;
    let list = GatherWhitelist {
        enabled: true,
        names: vec!["测试".into()],
    };
    let settings = super::super::Experience {
        gather: true,
        ..Default::default()
    };
    state.restore(ready.clone(), Some((settings, GatherWhitelist::default())));
    let lease = state.reserve(state.gate.load(SeqCst)).unwrap();
    let status = state.configure_whitelist(list.clone(), |_| Ok(())).unwrap();
    assert!(status.gather && !lease.valid());
    assert!(state
        .configure_whitelist(GatherWhitelist::default(), |_| Err("只读".into()))
        .is_err());
    assert_eq!(state.status().whitelist, Some(list));
    let damaged = Control::default();
    damaged.restore(ready, None);
    assert!(damaged
        .configure(settings, |_| panic!("must not overwrite"))
        .is_err());
    assert!(!damaged.status().gather);
}

#[test]
fn close_waits_for_two_new_frames_per_retry_with_one_deadline() {
    use close::{Check, Signal::*};
    let start = Instant::now();
    let mut check = Check::new(start);
    let deadline = check.deadline;
    let mut sent = start;
    for _ in 0..3 {
        let ready = sent + crate::timing::gather::CLOSE_RETRY;
        assert_eq!(check.observe(Panel, ready - pace::SAMPLE, |_| {}), None);
        assert_eq!(check.observe(Panel, ready, |_| {}), None);
        let at = ready + pace::SAMPLE;
        assert_eq!(check.observe(Panel, at, |_| {}), Some(Action::Close));
        assert_eq!(check.timeout(), "timeout_close_visible");
        sent = at + pace::HOVER;
        check.sent(sent);
        assert_eq!(check.deadline, deadline);
    }
    assert_eq!(check.observe(Panel, deadline - pace::SAMPLE, |_| {}), None);
    assert_eq!(check.observe(Panel, deadline, |_| {}), None);
}

#[test]
fn interrupted_pairs_and_disappearance_never_authorize_a_stray_click() {
    use close::{Check, Signal::*};
    let t = Instant::now();
    let at = |i| t + pace::STEP / 5 + pace::SAMPLE * i;
    for gap in [
        NoFrame, Stale, OwnerUncertain, ButtonUncertain, ListUncertain, Absent,
    ] {
        let mut check = Check::new(t);
        for (i, signal) in [Panel, gap, Panel].into_iter().enumerate() {
            assert_eq!(check.observe(signal, at(i as u32), |_| {}), None);
        }
        assert_eq!(check.observe(Panel, at(3), |_| {}), Some(Action::Close));
    }
    for transition in [
        [Home, OwnerUncertain],
        [Absent, Absent],
        [Conflict, ButtonUncertain],
    ] {
        let mut check = Check::new(t);
        for (i, signal) in [Panel, transition[0], transition[1], Panel, Panel, Home]
            .into_iter()
            .enumerate()
        {
            assert_eq!(check.observe(signal, at(i as u32), |_| {}), None);
        }
        assert_eq!(check.observe(Home, at(6), |_| {}), Some(Action::Done));
    }
    let mut check = Check::new(t);
    assert_eq!(check.observe(Panel, at(0), |_| {}), None);
    assert_eq!(check.observe(Panel, at(0), |_| {}), None);
    assert_eq!(check.observe(Panel, at(1) + pace::GAP, |_| {}), None);
    let mut events = vec![];
    for i in 0..5 {
        assert_eq!(
            check.observe(Absent, at(i + 2) + pace::GAP, |s| events.push(s)),
            None
        );
    }
    assert_eq!(events, ["panel_absent", "retry_disarmed"]);
    assert_eq!(check.timeout(), "timeout_close_home");
}

#[test]
fn incomplete_close_checks_report_the_missing_evidence_without_retrying() {
    use close::{Check, Signal::*};
    for (signal, reason, timeout) in [
        (OwnerUncertain, "owner_uncertain", "timeout_close_owner"),
        (ButtonUncertain, "close_button_uncertain", "timeout_close_button"),
        (ListUncertain, "visitor_list_uncertain", "timeout_close_list"),
    ] {
        let start = Instant::now();
        let mut check = Check::new(start);
        let mut events = vec![];
        let mut at = start + pace::SETTLE;
        while at < check.deadline {
            assert_eq!(check.observe(signal, at, |s| events.push(s)), None);
            at += pace::SAMPLE;
        }
        assert_eq!(events, [reason]);
        assert_eq!(check.timeout(), timeout);
    }
}

#[test]
#[ignore = "本机 GATHER_PNG_DIR 访客面板、确认框和主界面无损原图"]
fn native_close_frames() {
    use close::Signal;
    let dir = std::path::PathBuf::from(std::env::var_os("GATHER_PNG_DIR").unwrap());
    let load = |id: &str| {
        let bytes = std::fs::read(dir.join(format!("星布谷地-20261223-{id}.png"))).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut rgba).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        crate::realtime::scaler::Scaler::new(info.width as usize, info.height as usize)
            .normalize(&rgba)
    };
    let mut panel = load("181708-957");
    let home = load("181702-047");
    assert_eq!(Signal::read(&panel), Signal::Panel);
    assert_eq!(Signal::read(&home), Signal::Home);
    assert_eq!(Signal::read(&load("171249-937")), Signal::OwnerUncertain);
    assert_eq!(Signal::read(&load("181717-831")), Signal::Conflict);
    // Transfer only the existing 3 from the right side of the counter.
    for y in 254..269 {
        panel.copy_within(
            (1280 * y + 395) * 4..(1280 * y + 406) * 4,
            (1280 * y + 376) * 4,
        );
    }
    panel[280 * 5120..354 * 5120].fill(0);
    assert!(notice::full(&panel));
    assert_eq!(Signal::read(&panel), Signal::Panel);
    let mut no_list = panel.clone();
    no_list[254 * 5120..269 * 5120].fill(0);
    assert_eq!(Signal::read(&no_list), Signal::ListUncertain);
    let mut conflict = panel.clone();
    conflict[..70 * 5120].copy_from_slice(&home[..70 * 5120]);
    assert_eq!(Signal::read(&conflict), Signal::Conflict);
    for y in 88..94 {
        panel[(y * 1280 + 399) * 4..(y * 1280 + 407) * 4].fill(65);
    }
    assert!(!vision::close_button(&panel));
    assert_eq!(Signal::read(&panel), Signal::ButtonUncertain);
    for y in 85..88 {
        panel[(y * 1280 + 399) * 4..(y * 1280 + 407) * 4].fill(65);
    }
    assert_eq!(Signal::read(&panel), Signal::Absent);
}
