use super::vision::{detect, Screen};
use super::{trace::Trace, Action, Session};
use crate::diagnostics::shop_log;
use crate::realtime::scaler::Scaler;
use std::time::{Duration, Instant};
use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
};

fn load(path: &Path) -> Vec<u8> {
    let mut reader = png::Decoder::new(BufReader::new(fs::File::open(path).unwrap()))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    Scaler::new(info.width as usize, info.height as usize).normalize(&buf[..info.buffer_size()])
}
fn samples(path: PathBuf) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    files.sort();
    files
}

#[test]
fn purchase_log_separates_input_from_game_feedback() {
    let store = |coins| Screen::Store {
        coins,
        slots: [Some((1, 2)), None, None],
    };
    let popup = |quantity| Screen::Dialog {
        item: 0,
        coins: 12345,
        quantity,
        plus: true,
    };
    let events = shop_log(|log| {
        let mut session = Session::new([true, false, false], 2);
        let mut trace = Trace::new(log);
        trace.begin(&session);
        let mut time = Instant::now();
        let mut deadline = time;
        for screen in [
            store(12345),
            popup(1),
            popup(2),
            Screen::Reward(0),
            store(12325),
        ] {
            for second in [false, true] {
                time += Duration::from_millis(180);
                let action = trace.observe(&mut session, Some(screen), time).unwrap();
                if !second {
                    assert_eq!(action, Action::Wait);
                } else if let Action::Click(x, y) = action {
                    session.click_sent((x, y), time, &mut deadline);
                    trace.accepted(&session);
                } else {
                    assert_eq!(action, Action::Complete);
                }
            }
        }
        trace.finish(Ok(()));
    });
    let inputs: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "sent")
        .map(|e| e["stage"].as_str().unwrap())
        .collect();
    assert_eq!(inputs, ["item", "plus", "pay", "dismiss"]);
    assert!(events
        .iter()
        .all(|e| e["run_id"] == events[0]["run_id"] && e["elapsed_ms"].is_number()));
    assert!(events
        .iter()
        .take_while(|e| e["reason"] != "debit")
        .all(|e| e["done"] == 0));
    assert_eq!(events.last().unwrap()["event"], "complete");
    assert_eq!(events.last().unwrap()["done"], 2);
    assert!(events
        .iter()
        .all(|e| e.get("coins").is_none() && e.get("screen").is_none()));
}

#[test]
fn second_item_retries_until_dialog_without_repeating_payment_or_extending_timeout() {
    let store = |coins| Screen::Store {
        coins,
        slots: [Some((1, 2)), Some((3, 4)), None],
    };
    let popup = |item, coins| Screen::Dialog {
        item,
        coins,
        quantity: 1,
        plus: true,
    };
    let events = shop_log(|log| {
        let mut session = Session::new([true, true, false], 1);
        let mut trace = Trace::new(log);
        trace.begin(&session);
        let start = Instant::now();
        let mut deadline = start;
        use Action::*;
        for (ms, view, expected) in [
            (100, store(100), Wait),
            (200, store(100), Click(1, 2)),
            (300, popup(0, 100), Wait),
            (500, popup(0, 100), Click(767, 519)),
            (600, Screen::Reward(0), Wait),
            (700, Screen::Reward(0), Click(640, 659)),
            (800, store(100), Wait),
            (900, store(100), Wait),
            (1000, store(90), Wait),
            (1100, store(90), Click(3, 4)),
            (1200, store(90), Wait),
            (1399, store(90), Wait),
            (1400, store(90), Click(3, 4)),
            (1700, store(90), Wait),
            (1800, store(90), Click(3, 4)),
            (1950, popup(1, 90), Wait),
            (2100, popup(1, 90), Click(767, 519)),
            (2200, popup(1, 90), Wait),
            (2300, popup(1, 90), Wait),
            (2400, Screen::Reward(1), Wait),
            (2500, Screen::Reward(1), Click(640, 659)),
            (2600, store(80), Wait),
            (2700, store(80), Complete),
        ] {
            let time = start + Duration::from_millis(ms);
            let actual = trace.observe(&mut session, Some(view), time).unwrap();
            assert_eq!(actual, expected, "{ms}");
            if let Click(x, y) = actual {
                session.click_sent((x, y), time, &mut deadline);
                trace.accepted(&session);
            }
            if (1100..2100).contains(&ms) {
                assert_eq!(
                    deadline,
                    start + Duration::from_millis(1100) + crate::timing::buy::STEP_TIMEOUT
                );
                assert_eq!(session.done, [1, 0, 0]);
            }
        }
        assert_eq!(session.done, [1, 1, 0]);
        trace.finish(Ok(()));
    });
    let inputs: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "sent")
        .map(|e| e["stage"].as_str().unwrap())
        .collect();
    assert_eq!(
        inputs,
        [
            "item",
            "pay",
            "dismiss",
            "item",
            "item_retry",
            "item_retry",
            "pay",
            "dismiss"
        ]
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e["stage"] == "item_retry" && e["event"] == "plan" && e["item"] == 1)
            .count(),
        2
    );
}

#[test]
fn purchase_log_preserves_failure_step_and_coalesces_waits() {
    for (failure, expected, stage) in [
        (None, "dialog_timeout", "dialog"),
        (Some("已手动停止"), "manual_stop", "dialog"),
        (Some("游戏已失焦"), "focus_lost", "dialog"),
        (
            Some("点击已取消，请松开按键并保持光标稳定"),
            "input_busy",
            "item",
        ),
    ] {
        let events = shop_log(|log| {
            let mut session = Session::new([true, false, false], 1);
            let mut trace = Trace::new(log);
            trace.begin(&session);
            let store = Some(Screen::Store {
                coins: 100,
                slots: [Some((1, 2)), None, None],
            });
            let start = Instant::now();
            for i in 0..2 {
                trace
                    .observe(&mut session, store, start + Duration::from_millis(80 * i))
                    .unwrap();
            }
            if stage == "dialog" {
                let mut deadline = start;
                session.click_sent((1, 2), start + Duration::from_millis(80), &mut deadline);
                trace.accepted(&session);
                for i in 2..100 {
                    assert_eq!(
                        trace.observe(&mut session, None, start + Duration::from_millis(80 * i)),
                        Ok(Action::Wait)
                    );
                }
            }
            trace.finish(Err(failure.unwrap_or(session.timeout())));
        });
        let stop = events.last().unwrap();
        assert_eq!(stop["event"], "stop");
        assert_eq!(stop["reason"], expected);
        assert_eq!(stop["stage"], stage);
        assert_eq!(
            events.iter().filter(|e| e["event"] == "sent").count(),
            usize::from(stage == "dialog")
        );
        assert!(events.len() <= 7);
    }
    let rejected = shop_log(|log| log.reject("busy"));
    assert_eq!(rejected[0]["reason"], "busy");
}
#[test]
fn retry_failures_distinguish_missing_changed_and_dialog_mismatches() {
    let original = Screen::Store {
        coins: 100,
        slots: [None, Some((3, 4)), None],
    };
    let dialog = |item, coins| Screen::Dialog {
        item,
        coins,
        quantity: 1,
        plus: true,
    };
    for (view, reason) in [
        (
            Screen::Store {
                coins: 100,
                slots: [None; 3],
            },
            "retry_item_timeout",
        ),
        (
            Screen::Store {
                coins: 90,
                slots: [None, Some((3, 4)), None],
            },
            "retry_balance_changed",
        ),
        (
            Screen::Store {
                coins: 100,
                slots: [None, Some((1, 2)), None],
            },
            "retry_slot_changed",
        ),
        (dialog(0, 100), "dialog_item_mismatch"),
        (dialog(1, 90), "dialog_balance_mismatch"),
    ] {
        let events = shop_log(|log| {
            let mut s = Session::new([false, true, false], 10);
            let mut trace = Trace::new(log);
            trace.begin(&s);
            let now = Instant::now();
            let at = |ms| now + Duration::from_millis(ms);
            let mut deadline = now;
            assert_eq!(
                trace.observe(&mut s, Some(original), at(0)),
                Ok(Action::Wait)
            );
            assert_eq!(
                trace.observe(&mut s, Some(original), at(100)),
                Ok(Action::Click(3, 4))
            );
            s.click_sent((3, 4), at(100), &mut deadline);
            trace.accepted(&s);
            assert_eq!(trace.observe(&mut s, Some(view), at(300)), Ok(Action::Wait));
            let error = match trace.observe(&mut s, Some(view), at(416)) {
                Ok(Action::ClearHover(3, 4)) => {
                    trace.hover_result(false);
                    s.reset();
                    for time in [500, 600, 950, 10000] {
                        assert_eq!(
                            trace.observe(&mut s, Some(view), at(time)),
                            Ok(Action::Wait)
                        );
                    }
                    s.timeout()
                }
                Err(error) => error,
                unexpected => panic!("{unexpected:?}"),
            };
            trace.finish(Err(error));
        });
        assert_eq!(events.last().unwrap()["reason"], reason);
        assert_eq!(events.iter().filter(|e| e["event"] == "sent").count(), 1);
    }
}

#[test]
fn replay_small_store_and_reject_incomplete_egg_evidence() {
    let Some(path) = std::env::var_os("SHOP_BUY_SMALL_SCREENSHOT") else {
        eprintln!("未提供 1461 × 820 商店回放样本");
        return;
    };
    let frame = load(Path::new(&path));
    let Some(Screen::Store { slots, .. }) = detect(&frame) else {
        panic!("未识别商店");
    };
    assert_eq!(
        slots,
        [Some((988, 201)), Some((1148, 201)), Some((668, 386))]
    );
    let mut session = Session::new([false, true, false], 10);
    let time = Instant::now();
    let next = time + Duration::from_millis(100);
    let _events = shop_log(|log| {
        let mut trace = Trace::new(log);
        trace.begin(&session);
        assert_eq!(
            trace.observe_frame(&mut session, &frame, time),
            Ok(Action::Wait)
        );
        assert_eq!(
            trace.observe_frame(&mut session, &frame, next),
            Ok(Action::Click(1148, 201))
        );
        trace.finish(Err("已手动停止"));
    });
    for (x, y, w, h, fill, expected) in [
        (1132, 187, 32, 28, 0, "icon_uncertain"),
        (1140, 260, 16, 19, 255, "name_uncertain"),
        (1127, 291, 13, 11, 0, "coin_uncertain"),
        (1144, 287, 31, 19, 0, "price_uncertain"),
    ] {
        let mut covered = frame.clone();
        for j in y..y + h {
            covered[(j * 1280 + x) * 4..(j * 1280 + x + w) * 4].fill(fill);
        }
        let events = shop_log(|log| {
            let mut s = Session::new([true; 3], 10);
            let mut trace = Trace::new(log);
            trace.begin(&s);
            assert_eq!(
                trace.observe_frame(&mut s, &covered, time),
                Ok(Action::Wait)
            );
            let err = trace.observe_frame(&mut s, &covered, next).unwrap_err();
            trace.finish(Err(err));
        });
        assert!(events
            .iter()
            .any(|e| e["event"] == "slot_check" && e["item"] == 1 && e["reason"] == expected));
        assert!(!events.iter().any(|e| e["event"] == "plan"));
    }
}

#[test]
fn replay_shop() {
    let root = if let Some(dir) = std::env::var_os("SHOP_BUY_SCREENSHOTS") {
        PathBuf::from(dir)
    } else {
        let Some(dir) = dirs::picture_dir() else {
            return;
        };
        let root = dir.join("星笺工具箱");
        if !root.join("商店购买").is_dir() || !root.join("自动上架格连商店").is_dir() {
            eprintln!("未提供本机商店回放样本");
            return;
        }
        root
    };
    let images = samples(root.join("商店购买"));
    let store = Screen::Store {
        coins: 9445,
        slots: [Some((988, 201)), Some((1148, 201)), Some((668, 386))],
    };
    let mut menu = load(&images[0]);
    assert_eq!(detect(&menu), Some(store));
    // Mask the egg's unit price while retaining the shop and balance anchors.
    let mut covered = menu.clone();
    for y in 287..306 {
        covered[(y * 1280 + 1144) * 4..(y * 1280 + 1175) * 4].fill(0);
    }
    let obscured = detect(&covered);
    assert_eq!(
        obscured,
        Some(Screen::Store {
            coins: 9445,
            slots: [Some((988, 201)), None, Some((668, 386))]
        })
    );
    let events = shop_log(|log| {
        let mut s = Session::new([false, true, false], 10);
        let mut trace = Trace::new(log);
        trace.begin(&s);
        let start = Instant::now();
        let mut deadline = start;
        use Action::*;
        for (ms, view, action) in [
            (0, Some(store), Wait),
            (100, Some(store), Click(1148, 201)),
            (183, Some(store), Wait),
            (300, obscured, Wait),
            (416, obscured, ClearHover(1148, 201)),
            (500, obscured, Wait),
            (600, obscured, Wait),
            (700, Some(store), Wait),
            (800, Some(store), Click(1148, 201)),
        ] {
            let time = start + Duration::from_millis(ms);
            assert_eq!(trace.observe(&mut s, view, time), Ok(action));
            match action {
                Click(x, y) => {
                    s.click_sent((x, y), time, &mut deadline);
                    trace.accepted(&s);
                }
                ClearHover(..) => {
                    trace.hover_result(true);
                    s.reset();
                }
                _ => {}
            }
        }
        assert_eq!(
            deadline,
            start + Duration::from_millis(100) + crate::timing::buy::STEP_TIMEOUT
        );
        trace.finish(Err("已手动停止"));
    });
    assert_eq!(
        events
            .iter()
            .filter(|e| e["reason"] == "clear_hover")
            .count(),
        1
    );
    assert!(events
        .iter()
        .any(|e| e["stage"] == "item_retry" && e["event"] == "sent"));
    let mut popup = load(&images[1]);
    assert_eq!(
        detect(&popup),
        Some(Screen::Dialog {
            coins: 9445,
            item: 0,
            quantity: 1,
            plus: true
        })
    );
    assert_eq!(detect(&load(&images[2])), Some(Screen::Reward(0)));
    for y in 440..465 {
        popup[(y * 1280 + 820) * 4..(y * 1280 + 892) * 4].fill(0)
    }
    assert_eq!(detect(&popup), None);
    for y in 25..55 {
        menu[(y * 1280 + 920) * 4..(y * 1280 + 1175) * 4].fill(0)
    }
    assert_eq!(detect(&menu), None);
    let mut seen = 0;
    for path in samples(root.join("自动上架格连商店")) {
        let name = path.file_name().unwrap().to_string_lossy();
        let expected = if name.contains("170903-310") {
            Some(store)
        } else if ["备忘所需", "170906-683", "170911-610", "170914-626"]
            .iter()
            .any(|v| name.contains(*v))
        {
            None
        } else {
            continue;
        };
        assert_eq!(detect(&load(&path)), expected, "{name}");
        seen += 1;
    }
    assert_eq!(seen, 5);
}
