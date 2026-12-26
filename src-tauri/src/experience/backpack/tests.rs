use super::*;

#[test]
fn focused_quantity_png_retries_only_after_two_new_frames() {
    use crate::realtime::scaler::Scaler;
    let Some(path) = std::env::var_os("SPARE_QUANTITY_PNG") else {
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgba).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let pixels = Scaler::new(info.width as usize, info.height as usize).normalize(&rgba);
    let mut s = Sequence {
        last: Some(Click::Quantity),
        next: 3,
        ..Default::default()
    };
    let start = Instant::now();
    s.sent(Click::Quantity, start);
    let view = s.read(&pixels).unwrap();
    assert_eq!(s.menu, Some(Menu::Quantity));
    assert_eq!(s.observe(view, start + pace::RETRY), Action::Wait);
    let view = s.read(&pixels).unwrap();
    assert_eq!(
        s.observe(view, start + pace::RETRY + pace::SAMPLE),
        Action::Click(Click::Quantity)
    );
    assert_eq!((s.next, s.count), (3, 0));
}

#[test]
fn diagnoses_the_exact_wait_and_route_refusal() {
    assert_eq!(reason(TIMEOUT), "timeout_spare");
    assert_eq!(reason(CANCELLED), "cancelled");
    assert_eq!(reason(LOST), "missing_spare");
    assert_eq!(reason(FULL), "no_space");
    assert_eq!(reason(input::FAILED), "input_failed");
    for (last, menu, stage, code) in [
        (None, Menu::Drop, "scan", "timeout_menu_open"),
        (
            Some(Click::Item(2)),
            Menu::Closed,
            "item",
            "timeout_drop_missing",
        ),
        (
            Some(Click::Drop),
            Menu::Drop,
            "drop_1",
            "timeout_first_visible",
        ),
        (
            Some(Click::Drop),
            Menu::DropUnclear,
            "drop_1",
            "timeout_button_unclear",
        ),
        (
            Some(Click::Quantity),
            Menu::Quantity,
            "drop_2",
            "timeout_second_visible",
        ),
    ] {
        let s = Sequence {
            last,
            menu: Some(menu),
            ..Default::default()
        };
        assert_eq!(s.stage(), stage);
        assert_eq!(reason(s.timeout()), code);
    }
}

#[test]
fn button_disappearance_advances_once_with_or_without_quantity() {
    use Action::{Click as Send, Done, Wait};
    use Menu::*;
    let mut s = Sequence::default();
    // Slot 1 stays occupied for the whole sequence. Only future slots
    // may be queried, and never while a button is still up.
    let mut pair = |menu, expected_start| {
        let view = s.candidate(menu, |start| {
            assert_eq!(Some(start), expected_start);
            match start {
                0 => Send(Click::Item(1)),
                2 => Send(Click::Item(3)),
                4 => Done,
                _ => panic!("revisited a slot"),
            }
        });
        let now = Instant::now();
        assert_eq!(s.observe(view, now), Wait);
        s.observe(view, now + pace::BUTTON_GONE)
    };
    assert_eq!(pair(Closed, Some(0)), Send(Click::Item(1)));
    assert_eq!(pair(Closed, None), Wait);
    assert_eq!(pair(Quantity, None), Wait);
    assert_eq!(pair(Drop, None), Send(Click::Drop));
    assert_eq!(pair(Drop, None), Wait);
    assert_eq!(pair(DropUnclear, None), Wait);
    assert_eq!(pair(QuantityUnclear, None), Wait);
    assert_eq!(pair(Conflict, None), Wait);
    assert_eq!(pair(Quantity, None), Send(Click::Quantity));
    assert_eq!(pair(Quantity, None), Wait);
    assert_eq!(pair(Drop, None), Wait);
    assert_eq!(pair(Closed, Some(2)), Send(Click::Item(3)));
    assert_eq!(pair(Drop, None), Send(Click::Drop));
    assert_eq!(pair(Closed, Some(4)), Done);
    assert_eq!(s.count, 2);
    assert_eq!(Click::Item(32).point(), None);
}

#[test]
fn visible_target_keeps_clicking_until_it_changes_without_counting_retries() {
    let mut s = Sequence::default();
    let mut now = Instant::now();
    let item = Click::Item(0);
    for (target, menu) in [
        (item, Menu::Closed),
        (Click::Drop, Menu::Drop),
        (Click::Quantity, Menu::Quantity),
    ] {
        let action = s.candidate(menu, |_| Action::Click(item));
        assert_eq!(s.observe(action, now), Action::Wait);
        now += pace::SAMPLE;
        assert_eq!(s.observe(action, now), Action::Click(target));
        assert!(s.retry_at.is_none());
        let started = now;
        for _ in 0..12 {
            s.sent(target, now);
            let repeat = if target == item {
                action
            } else {
                s.candidate(menu, |_| unreachable!())
            };
            assert_eq!(s.observe(repeat, now + pace::SAMPLE), Action::Wait);
            assert_eq!(
                s.observe(repeat, now + pace::RETRY - pace::SAMPLE),
                Action::Wait
            );
            now += pace::RETRY;
            assert!(!s.expired(now));
            assert_eq!(s.observe(repeat, now), Action::Click(target));
            assert_eq!((s.next, s.count), (1, 0));
            now += pace::PRESS;
        }
        assert!(now.duration_since(started) > pace::STEP);
        s.sent(target, now);
        now += pace::SAMPLE;
    }
    let gap = s.candidate(Menu::Closed, |_| Action::Click(Click::Item(1)));
    assert_eq!(s.observe(gap, now), Action::Wait);
    assert_eq!(s.observe(gap, now + pace::BUTTON_GONE), gap);
    assert_eq!((s.next, s.count), (2, 1));
    assert_eq!(s.retry_at, None);
}

#[test]
fn first_button_flash_before_no_space_is_not_a_fresh_click() {
    let mut s = Sequence {
        last: Some(Click::Quantity),
        next: 8,
        ..Default::default()
    };
    let start = Instant::now();
    s.sent(Click::Quantity, start);
    let returned = s.candidate(Menu::Drop, |_| unreachable!());
    let flash = start + pace::RETRY + pace::SAMPLE;
    assert_eq!(s.observe(returned, flash), Action::Wait);
    assert_eq!(s.observe(returned, flash + pace::BUTTON_GONE), Action::Wait);
    assert_eq!(s.last, Some(Click::Quantity));
    assert_eq!(
        s.observe(returned, flash + pace::RETRY),
        Action::Click(Click::Drop)
    );
    assert_eq!((s.next, s.count), (8, 0));
}

#[test]
fn unclear_or_changing_button_cannot_reuse_a_previous_confirmation() {
    let mut s = Sequence {
        last: Some(Click::Quantity),
        next: 1,
        ..Default::default()
    };
    let start = Instant::now();
    s.sent(Click::Quantity, start);
    let mut frame = |menu, elapsed| {
        let view = s.candidate(menu, |_| Action::Done);
        s.observe(view, start + elapsed)
    };
    assert_eq!(frame(Menu::Drop, pace::SAMPLE), Action::Wait);
    assert_eq!(frame(Menu::Drop, pace::SAMPLE * 2), Action::Wait);
    assert_eq!(frame(Menu::DropUnclear, pace::RETRY), Action::Wait);
    assert_eq!(frame(Menu::Conflict, pace::RETRY), Action::Wait);
    assert_eq!(frame(Menu::QuantityUnclear, pace::RETRY), Action::Wait);
    assert_eq!(
        frame(Menu::Quantity, pace::RETRY + pace::SAMPLE),
        Action::Wait
    );
    assert_eq!(
        frame(Menu::Closed, pace::RETRY + pace::SAMPLE * 2),
        Action::Wait
    );
    assert_eq!(
        frame(Menu::Quantity, pace::RETRY + pace::SAMPLE * 3),
        Action::Wait
    );
    assert_eq!(
        frame(Menu::Quantity, pace::RETRY + pace::SAMPLE * 4),
        Action::Click(Click::Quantity)
    );
}

#[test]
fn transient_gap_cannot_skip_the_quantity_button() {
    let mut s = Sequence {
        last: Some(Click::Drop),
        next: 1,
        ..Default::default()
    };
    let gap = s.candidate(Menu::Closed, |next| Action::Click(Click::Item(next)));
    let confirm = Action::Click(Click::Quantity);
    let mut now = Instant::now();
    for view in [confirm, gap, gap, confirm] {
        assert_eq!(s.observe(view, now), Action::Wait);
        now += pace::SAMPLE;
    }
    assert_eq!(s.observe(confirm, now), confirm);
    assert_eq!(check(&[]), Err(LOST));
    assert_eq!(check(&vec![0; 1280 * 720 * 4]), Err(LOST));
}

// Optional local replay, normalized headerless BGRA, 30 fps. Never sends input.
#[test]
fn spare_bag_replay() {
    use std::io::Read;
    let Some(path) = std::env::var_os("SPARE_BAG_REPLAY") else {
        return;
    };
    let mut stream = std::fs::File::open(path).unwrap();
    let mut a = vec![0; 1280 * 720 * 4];
    let mut s = Sequence::default();
    let mut clicks = vec![];
    let mut stopped = None;
    let mut i = 0;
    let start = Instant::now();
    while stream.read_exact(&mut a).is_ok() {
        let v = s.read(&a);
        if (661..=690).contains(&i) {
            assert_eq!(v, Err(FULL));
        }
        if matches!(i, 76 | 100 | 125 | 450 | 625) {
            assert_eq!(check(&a), Ok(()));
            assert_eq!(crate::experience::dialogue::detect(&a), None);
            for (l, r) in [(934, 952), (952, 970), (934, 970)] {
                let mut covered = a.clone();
                for y in 18..36 {
                    covered[(y * 1280 + l) * 4..(y * 1280 + r) * 4].fill(224);
                }
                assert_eq!(s.read(&covered), Err(LOST));
                assert_eq!(check(&covered), Err(LOST));
            }
        }
        if i < 50 {
            assert_eq!(v, Err(LOST))
        }
        if i >= 76 && stopped.is_none() {
            let now = start + std::time::Duration::from_millis(i * 1000 / 30);
            assert!(!s.expired(now));
            match v.map(|view| s.observe(view, now)) {
                Ok(Action::Click(click)) => {
                    if matches!(click, Click::Drop | Click::Quantity) {
                        // The landing point and its immediate surroundings must
                        // stay inside the button, clear of the changing label.
                        let (x, y) = click.point().unwrap();
                        for row in y - 4..=y + 4 {
                            for col in x - 4..=x + 4 {
                                let g = a[((row * 1280 + col) * 4 + 1) as usize];
                                assert!(g < 80 || g > 225, "frame {i} {click:?} ({col}, {row})");
                            }
                        }
                    }
                    if let Some(due) = s.retry_at {
                        assert!(now >= due);
                        assert_eq!(
                            s.menu,
                            Some(match click {
                                Click::Item(_) => Menu::Closed,
                                Click::Drop => Menu::Drop,
                                Click::Quantity => Menu::Quantity,
                            })
                        );
                        assert_eq!(clicks.last(), Some(&click));
                        println!("retry {i} {click:?}");
                    } else {
                        println!("click {i} {click:?}");
                        clicks.push(click);
                    }
                    s.sent(click, now);
                }
                Ok(Action::Wait) => {}
                Ok(Action::Done) => panic!("early finish"),
                Err(reason) => stopped = Some((i, reason)),
            }
        }
        i += 1;
    }
    println!("{i} frames, {stopped:?} {clicks:?}");
    assert!(i >= 750);
    assert!(matches!(stopped, Some((650..=660, FULL | PROMPT))));
    let mut expected = vec![];
    for i in 0..9 {
        expected.extend([Click::Item(i), Click::Drop]);
        if matches!(i, 0 | 3 | 5 | 6 | 7 | 8) {
            expected.push(Click::Quantity)
        }
    }
    assert_eq!(clicks, expected);
    assert_eq!(s.count, 8);
}
