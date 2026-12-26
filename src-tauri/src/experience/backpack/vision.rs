//! Fixed 1280 × 720 client coordinates. No item names or inventory data are saved.
use super::{slot, Action, Click, Menu, SLOTS};

fn rgb(a: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (1280 * y + x) * 4;
    [a[i + 2], a[i + 1], a[i]]
}

fn paper([r, g, b]: [u8; 3]) -> bool {
    (218..=239).contains(&r) && (215..=233).contains(&g) && (189..=214).contains(&b)
}

// Close cross and search lens, including the negative space inside each.
fn panel(a: &[u8]) -> bool {
    a.len() == 1280 * 720 * 4
        && [
            (1217, 24),
            (1229, 24),
            (1217, 35),
            (1229, 35),
            (1213, 675),
            (1229, 675),
            (1221, 668),
            (1221, 684),
            (1233, 689),
        ]
        .into_iter()
        .all(|(x, y)| rgb(a, x, y)[1] < 130)
        && rgb(a, 1223, 30)[1] > 200
        && [(1221, 676), (935, 12), (980, 28), (1190, 54), (1180, 610)]
            .into_iter()
            .all(|(x, y)| paper(rgb(a, x, y)))
}

// Hand-set 16-column stroke maps, MSB at left. Test both strokes and
// counters in every character, allowing one pixel of raster rounding.
type Glyph = [u16; 16];
#[rustfmt::skip]
const SPARE: [Glyph;2] = [
    // 备 用
    [0x0600,0x0ffc,0x1ffe,0x7c1c,0x7e38,0x0ff0,0x1ffc,0xff7f,0x7fff,0x3ffe,0x31ce,0x3ffe,0x3ffe,0x318e,0x3ffe,0x3ffc],
    [0,0x7ffe,0x7ffe,0x719e,0x618e,0x7ffe,0x7ffe,0x718e,0x618e,0x7ffe,0x7ffe,0x718e,0x618e,0xe1be,0xe1be,0x401c],
];
// Legacy synthetic fixture, independent of the production label masks.
#[cfg(test)]
#[rustfmt::skip]
const DROP: [Glyph;4] = [
    // 丢 在 地 上
    [0,0x7ffe,0x7ffe,0x7fc0,0x0180,0x7ffe,0x7ffe,0x03c0,0x03c0,0xffff,0xffff,0x0e38,0x1c3c,0x7ffe,0x7fff,0x3fc6],
    [0x0600,0x0f00,0xfffe,0xfffe,0xff80,0x3c60,0x7860,0xf0f0,0xf7fe,0xf7fe,0xf0e0,0x7060,0x7060,0x77fe,0x77fe,0x37fe],
    [0x6060,0x7270,0x7770,0x777e,0xf7fe,0xfffe,0xfff6,0x7776,0x777e,0x777e,0x777e,0x7f72,0xff07,0xff87,0xe3ff,0x01fe],
    [0x0380,0x0380,0x0380,0x0380,0x0380,0x03fe,0x03fe,0x03fc,0x0380,0x0380,0x0380,0x0380,0x0380,0xffff,0xffff,0xffff],
];
#[rustfmt::skip]
const SPACE: [Glyph;4] = [
    // 周 … 间 … 品 了
    [0,0x7ffe,0x7ffe,0x71c6,0x77f6,0x77f6,0x71c6,0x7ff6,0x7ff6,0x77e6,0x77f6,0x7676,0x77f6,0x67fe,0xe7fe,0xe01e],
    [0x2000,0x73ff,0x7fff,0x3bcf,0x6007,0xeff7,0xeff7,0xee77,0xeff7,0xeff7,0xee77,0xee77,0xeff7,0xefff,0xe01f,0xe01f],
    [0,0x3ffe,0x3ffe,0x380e,0x380e,0x3ffe,0x3ffe,0,0x3f7f,0x7f7f,0x7f7f,0x7767,0x7367,0x7f7f,0x7f7f,0x7f7f],
    [0,0x3fff,0x3fff,0x3fff,0x001e,0x007c,0x00f0,0x00e0,0x00e0,0x00e0,0x00e0,0x00e0,0x00e0,0x0fe0,0x0fe0,0x0fe0],
];

fn matches(
    a: &[u8],
    glyph: &Glyph,
    x: usize,
    y: usize,
    size: usize,
    dark: bool,
    errors: u32,
) -> bool {
    (y - 1..=y + 1).any(|top| {
        (x - 1..=x + 1).any(|left| {
            let mut diff = 0;
            let mut ink = 0;
            for (j, &expected) in glyph.iter().enumerate() {
                let mut row = 0u16;
                for i in 0..16 {
                    let g = rgb(
                        a,
                        left + (2 * i + 1) * size / 32,
                        top + (2 * j + 1) * size / 32,
                    )[1];
                    row = (row << 1) | u16::from(if dark { g < 145 } else { g > 150 });
                }
                ink += row.count_ones();
                diff += (expected ^ row).count_ones();
                if diff > errors {
                    return false;
                }
            }
            let total: u32 = glyph.iter().map(|r| r.count_ones()).sum();
            ink.abs_diff(total) <= errors.min(total / 3)
        })
    })
}

pub(super) fn spare(a: &[u8]) -> bool {
    panel(a)
        && rgb(a, 921, 27)[1] < 120
        && matches(a, &SPARE[0], 935, 19, 16, true, 32)
        && matches(a, &SPARE[1], 953, 19, 16, true, 32)
}

// The banner can remain over either menu. A dark banner with unreadable
// text is also a stop, but must not be reported as a confirmed space error.
pub(super) fn banner(a: &[u8]) -> Option<&'static str> {
    if ![167, 201].into_iter().all(|y| {
        (558..=722)
            .step_by(8)
            .filter(|&x| rgb(a, x, y)[1] < 155)
            .count()
            >= 19
    }) {
        return None;
    }
    let line = (0..11).all(|col| {
        let x = 545 + col * 173 / 10;
        (176..192)
            .filter(|&y| (x..x + 16).any(|u| rgb(a, u, y)[1] > 175))
            .count()
            >= 10
    });
    if line
        && SPACE
            .iter()
            .zip([545, 632, 701, 718])
            .all(|(glyph, x)| matches(a, glyph, x, 176, 16, false, 48))
    {
        return Some(super::FULL);
    }
    // Dark scenery in the world behind the closed detail card isn't a toast.
    (line || detail(a)).then_some(super::PROMPT)
}

fn dark([r, g, b]: [u8; 3]) -> bool {
    (30..=78).contains(&r) && (23..=70).contains(&g) && (21..=67).contains(&b)
}

// Check the button face away from the label and cursor. Both normal
// and hover colors still require the complete label before clicking.
fn face(a: &[u8], y: usize, color: fn([u8; 3]) -> bool) -> bool {
    [y - 16, y + 16].into_iter().all(|v| {
        (695..=815)
            .step_by(8)
            .filter(|&x| color(rgb(a, x, v)))
            .count()
            >= 12
    })
}

fn highlighted([r, g, b]: [u8; 3]) -> bool {
    r >= 244 && g >= 230 && (147..=220).contains(&b)
}

#[path = "labels.rs"]
mod labels;

struct Label {
    width: usize,
    rows: &'static [u128],
}

impl Label {
    fn fits(&self, strip: &[u128], left: usize) -> bool {
        let width = self.width;
        let mask = (1u128 << width) - 1;
        let mut errors = 0;
        let limit = (width * self.rows.len() * 15 / 100) as u32;
        for (&row, &expected) in strip.iter().zip(self.rows) {
            errors += (((row >> left) & mask) ^ expected).count_ones();
            if errors > limit {
                return false;
            }
        }
        // A low whole-line error must not hide a missing or covered part.
        // All four regions use the same offset, scale and polarity.
        (0..4).all(|i| {
            let start = width * i / 4;
            let len = width * (i + 1) / 4 - start;
            let part = ((1u128 << len) - 1) << start;
            let (mut ink, mut target, mut diff) = (0u32, 0u32, 0u32);
            for (&row, &expected) in strip.iter().zip(self.rows) {
                let actual = (row >> left) & part;
                ink += actual.count_ones();
                target += (expected & part).count_ones();
                diff += ((actual ^ expected) & part).count_ones();
            }
            diff * 256 <= (len * self.rows.len() * 50) as u32 && ink.abs_diff(target) * 3 <= target
        })
    }
}

fn button(a: &[u8], x: usize, y: usize, labels: &[Label]) -> bool {
    // Pack the 100 × 29 search region once per visible polarity. The centre
    // can move a single normalized pixel when the focus ring animates.
    for (color, inverse) in [(dark as fn([u8; 3]) -> bool, false), (highlighted, true)] {
        let centers: [bool; 9] = std::array::from_fn(|dy| face(a, y - 4 + dy, color));
        if !centers.contains(&true) {
            continue;
        }
        let rows: [u128; 29] = std::array::from_fn(|j| {
            let mut bits = 0;
            for i in 0..100 {
                let g = rgb(a, x - 50 + i, y - 14 + j)[1];
                let ink = if inverse { g < 145 } else { g > 150 };
                if ink {
                    bits |= 1u128 << i;
                }
            }
            bits
        });
        for (dy, valid) in centers.into_iter().enumerate() {
            if !valid {
                continue;
            }
            for label in labels {
                let top = 10 + dy - label.rows.len() / 2;
                let strip = &rows[top..top + label.rows.len()];
                if (45..=55).any(|cx| label.fits(strip, cx - label.width / 2)) {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn detail(a: &[u8]) -> bool {
    [(650, 330), (650, 375), (820, 330), (820, 375)]
        .into_iter()
        .all(|(x, y)| paper(rgb(a, x, y)))
}

fn covered_button(a: &[u8], y: usize) -> bool {
    let light = if face(a, y, dark) {
        true
    } else if face(a, y, highlighted) {
        false
    } else {
        return false;
    };
    // A plain strip of dark scenery isn't a button. Look for contrasting
    // ink on the face even when the pointer masks part of the label.
    (y - 7..=y + 7)
        .filter(|&v| {
            (716..792)
                .step_by(2)
                .filter(|&x| {
                    let g = rgb(a, x, v)[1];
                    if light {
                        g > 175
                    } else {
                        g < 195
                    }
                })
                .count()
                >= 5
        })
        .count()
        >= 6
}

pub(super) fn menu(a: &[u8]) -> Menu {
    match (
        button(a, 764, 475, labels::DETAIL),
        button(a, 752, 553, labels::QUANTITY),
    ) {
        (true, true) => Menu::Conflict,
        (true, false) => Menu::Drop,
        (false, true) => Menu::Quantity,
        (false, false) if covered_button(a, 553) => Menu::QuantityUnclear,
        (false, false) if covered_button(a, 475) => Menu::DropUnclear,
        _ => Menu::Closed,
    }
}

// Scan only ahead of the last clicked item. Nothing in a processed cell
// (including an unchanged icon) can prevent the next click.
pub(super) fn next_item(a: &[u8], start: u32) -> Action {
    for index in start..SLOTS {
        if occupied(a, index) {
            return Action::Click(Click::Item(index));
        }
    }
    Action::Done
}

pub(super) fn occupied(a: &[u8], index: u32) -> bool {
    let Some((x, y)) = slot(index) else {
        return false;
    };
    // An empty slot is bare paper. Allow a small cursor over the paper
    // (at least 400 of 529 samples remain). No icon or rim is required.
    let mut blank = 0;
    for dy in (-26i32..=26).step_by(2) {
        for dx in (-26i32..=26).step_by(2) {
            if dx * dx + dy * dy <= 26 * 26 && paper(rgb(a, (x + dx) as usize, (y + dy) as usize)) {
                blank += 1;
            }
        }
    }
    blank < 400
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(a: &mut [u8], x: usize, y: usize, c: [u8; 3]) {
        let i = 4 * (1280 * y + x);
        a[i..i + 3].copy_from_slice(&c);
    }

    #[test]
    fn only_bare_paper_is_skipped_regardless_of_item_color_or_rim() {
        let mut a = [203, 224, 228, 255].repeat(1280 * 720);
        let fill = |a: &mut [u8], index, size, color| {
            let (x, y) = slot(index).unwrap();
            for j in y - size..y + size {
                for i in x - size..x + size {
                    paint(a, i as usize, j as usize, color);
                }
            }
        };
        fill(&mut a, 0, 10, [255; 3]); // cursor on an empty cell
        assert_eq!(next_item(&a, 0), Action::Done);
        fill(&mut a, 2, 27, [198; 3]);
        fill(&mut a, 2, 18, [242; 3]); // pale icon
        fill(&mut a, 4, 27, [10, 142, 220]); // full-bleed icon
        assert_eq!(next_item(&a, 0), Action::Click(Click::Item(2)));
        assert_eq!(next_item(&a, 3), Action::Click(Click::Item(4)));
        assert_eq!(next_item(&a, 5), Action::Done);
    }

    #[test]
    fn focused_quantity_label_requires_one_complete_unambiguous_line() {
        // Independent reference from the production scaler on the lossless
        // 2561 x 1439 screenshot. Normalized crop (709,543), size 87 x 21.
        #[rustfmt::skip]
        const FOCUSED: [u128; 21] = [
            0x001c000701c00040000000, 0x001c000701c001e007ffe0, 0x001c000731c3fff007fffc,
            0x001c000731c3ffff87fffc, 0x001c00ff31c3ffff800e00, 0x001c00fff3e01fff800e00,
            0x1ffc00fffff0003c07fffc, 0x1ffc00e7fff01c3c07fffc, 0x1ffc00e77fe01c1e07fffc,
            0x003c006739c03c0f000e00, 0x001c007731c3ffef800e00, 0x001c007f31c3ffefdfffff,
            0x001c007731c03fcf9fffff, 0x001c006731c01c0e9ffffe, 0x001c004733c01c0e01e3e0,
            0x001c00e23fe01c0e03e1f0, 0x003c00e077f3fe0e07e0f8, 0x7ffffcfff3f3ffee0ffffc,
            0x7ffffcfff023ffee0ffffc, 0x7ffffcffe0007fce0603f8, 0x000000000000000e000000,
        ];
        for (face, ink) in [
            ([42, 44, 51], [215, 249, 255]),
            ([204, 253, 255], [42, 44, 51]),
        ] {
            let mut a = inventory_chrome();
            title(&mut a, 935, 0);
            title(&mut a, 953, 1);
            for shift in [0, 1, 3] {
                for missing in 0..=4 {
                    for row in 528..580 {
                        for x in 635..838 {
                            paint(&mut a, x, row, face);
                        }
                    }
                    for (j, row) in FOCUSED.iter().enumerate() {
                        for i in 0..87 {
                            if i * 4 / 87 != missing && row & (1 << i) != 0 {
                                paint(&mut a, 709 + shift + i, 543 + j, ink);
                            }
                        }
                    }
                    assert_eq!(
                        menu(&a),
                        if missing == 4 {
                            Menu::Quantity
                        } else {
                            Menu::QuantityUnclear
                        }
                    );
                }
            }
            // A second plausible control may not win by evaluation order.
            for row in 451..500 {
                for x in 635..838 {
                    paint(&mut a, x, row, face);
                }
            }
            for (index, glyph) in DROP.iter().enumerate() {
                for j in 0..16 {
                    for i in 0..16 {
                        if glyph[j] & (0x8000 >> i) != 0 {
                            paint(&mut a, [730, 748, 765, 782][index] + i, 467 + j, ink);
                        }
                    }
                }
            }
            assert_eq!(menu(&a), Menu::Conflict);
            for row in 528..580 {
                for x in 635..838 {
                    paint(&mut a, x, row, [203, 224, 228]);
                }
            }
            assert_eq!(menu(&a), Menu::Drop);
        }
    }

    #[test]
    fn lower_button_alone_is_enough_even_when_shifted() {
        for (face, ink) in [
            ([42, 44, 51], [215, 249, 255]),
            ([204, 253, 255], [42, 44, 51]),
        ] {
            let mut a = [92, 112, 110, 255].repeat(1280 * 720);
            let y = 556;
            for row in y - 25..=y + 25 {
                for x in 635..838 {
                    paint(&mut a, x, row, face);
                }
            }
            assert_eq!(menu(&a), Menu::Closed);
            for (index, glyph) in DROP.iter().enumerate() {
                for j in 0..19 {
                    for i in 0..19 {
                        if glyph[j * 16 / 19] & (0x8000 >> (i * 16 / 19)) != 0 {
                            paint(&mut a, 714 + 21 * index + i, y - 9 + j, ink);
                        }
                    }
                }
                if index < 3 {
                    assert_ne!(menu(&a), Menu::Quantity);
                }
            }
            assert_eq!(menu(&a), Menu::Quantity);
        }
    }

    fn inventory_chrome() -> Vec<u8> {
        let mut a = [203, 224, 228, 255].repeat(1280 * 720);
        for (x, y) in [
            (1217, 24),
            (1229, 24),
            (1217, 35),
            (1229, 35),
            (1213, 675),
            (1229, 675),
            (1221, 668),
            (1221, 684),
            (1233, 689),
            (921, 27),
        ] {
            paint(&mut a, x, y, [52, 70, 87]);
        }
        assert!(panel(&a));
        a
    }

    fn title(a: &mut [u8], left: usize, index: usize) {
        for (y, row) in SPARE[index].iter().enumerate() {
            for x in 0..16 {
                if row & (0x8000 >> x) != 0 {
                    paint(a, left + x, 19 + y, [52, 70, 87])
                }
            }
        }
    }

    #[test]
    fn inventory_chrome_is_not_authority_without_both_title_glyphs() {
        let mut a = inventory_chrome();
        let base = a.clone();
        for (first, second, allow) in [
            (None, None, false),
            (Some(0), None, false),
            (None, Some(1), false),
            (Some(1), Some(0), false),
            (Some(0), Some(1), true),
        ] {
            a.copy_from_slice(&base);
            for (left, index) in [(935, first), (953, second)] {
                if let Some(index) = index {
                    title(&mut a, left, index);
                }
            }
            assert_eq!(spare(&a), allow);
            assert_eq!(super::super::check(&a).is_ok(), allow);
        }
        assert_eq!(next_item(&a, 0), Action::Done);
        paint(&mut a, 1229, 35, [203, 224, 228]);
        assert!(!spare(&a));
    }

    #[test]
    fn missed_slot_six_retries_only_until_details_appear() {
        use super::super::{pace, Sequence, LOST, MISSING, NO_DIALOG};
        use std::time::Instant;
        let mut a = inventory_chrome();
        title(&mut a, 935, 0);
        title(&mut a, 953, 1);
        // Background behind the dialog, then two neighboring items.
        paint(&mut a, 650, 330, [150; 3]);
        let blank = a.clone();
        for i in [5, 6] {
            let (x, y) = slot(i).unwrap();
            for v in y - 22..y + 22 {
                for u in x - 22..x + 22 {
                    paint(&mut a, u as usize, v as usize, [190; 3]);
                }
            }
        }
        let item = Click::Item(5);
        let mut s = Sequence {
            last: Some(item),
            next: 6,
            count: 5,
            ..Default::default()
        };
        let start = Instant::now();
        s.sent(item, start);
        assert_eq!(s.read(&blank), Ok(Action::Wait));
        assert_eq!(s.read(&[]), Err(LOST));
        let mut now = start;
        for _ in 0..3 {
            let retry = s.read(&a).unwrap();
            assert_eq!(retry, Action::Click(item));
            assert_eq!(s.observe(retry, now + pace::SAMPLE), Action::Wait);
            assert_eq!(
                s.observe(retry, now + pace::RETRY - pace::SAMPLE),
                Action::Wait
            );
            now += pace::RETRY;
            assert_eq!(s.observe(retry, now), retry);
            assert_eq!((s.next, s.count), (6, 5));
            now += pace::PRESS;
            s.sent(item, now);
        }
        assert_eq!(s.timeout(), NO_DIALOG);
        assert!(!s.expired(start + pace::STEP - pace::SAMPLE));
        assert!(!s.expired(start + pace::STEP));
        assert!(s.expired(now + pace::STEP));
        // The panel appears before its label is legible. Even a subsequent
        // gap must not let us click the item again.
        paint(&mut a, 650, 330, [203, 224, 228]);
        assert_eq!(s.read(&a), Ok(Action::Wait));
        assert_eq!(s.menu, Some(Menu::Detail));
        assert_eq!(s.timeout(), MISSING);
        paint(&mut a, 650, 330, [150; 3]);
        assert_eq!(s.read(&a), Ok(Action::Wait));
        let drop = s.candidate(Menu::Drop, |_| unreachable!());
        assert_eq!(s.observe(drop, now + pace::SAMPLE), Action::Wait);
        assert_eq!(
            s.observe(drop, now + pace::SAMPLE * 2),
            Action::Click(Click::Drop)
        );
        s.sent(Click::Drop, now + pace::SAMPLE * 2);
        assert!(!s.expired(start + pace::STEP));
        assert_eq!(s.retry_at, Some(now + pace::SAMPLE * 2 + pace::RETRY));
    }
}
