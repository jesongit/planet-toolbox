//! Fixed HUD strokes in the 1280×720 assist frame. Only the panel row can supply a name.
pub(super) struct Frame<'a>(pub(super) &'a [u8]);
impl Frame<'_> {
    fn rgb(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let i = (1280 * y + x) * 4;
        (self.0[i + 2], self.0[i + 1], self.0[i])
    }
    pub(super) fn g(&self, x: usize, y: usize) -> u8 {
        self.rgb(x, y).1
    }
    fn light(&self, x: usize, y: usize) -> bool {
        self.g(x, y) > 200
    }
    fn dark(&self, x: usize, y: usize) -> bool {
        self.g(x, y) < 95
    }
    // Check both strokes and counters. Allow subpixel rounding at different scales.
    fn text(
        &self,
        x: usize,
        y: usize,
        ink: &[(usize, usize)],
        gaps: &[(usize, usize)],
        bright: bool,
    ) -> bool {
        (x - 1..=x + 1).any(|left| {
            (y - 1..=y + 1).any(|top| {
                let hit = |&(dx, dy): &(usize, usize)| {
                    let g = self.g(left + dx, top + dy);
                    if bright {
                        g > 144
                    } else {
                        g < 158
                    }
                };
                // Bright captions need strokes in each character separately.
                (if bright {
                    ink.chunks_exact(5)
                        .all(|glyph| glyph.iter().filter(|p| hit(p)).count() >= 4)
                } else {
                    ink.iter().filter(|p| hit(p)).count() * 5 >= ink.len() * 4
                }) && gaps.iter().filter(|p| !hit(p)).count() * 5 >= gaps.len() * 4
            })
        })
    }
}

// Fixed 好友互动总结 title only. Five strokes per glyph plus the spaces
// between strokes, relative to (220, 104) in the normalized client.
#[rustfmt::skip]
const SUMMARY_INK: &[(usize, usize)] = &[
    (7, 3), (11, 12), (8, 18), (24, 6), (21, 23),
    (34, 6), (38, 13), (52, 15), (46, 20), (54, 24),
    (75, 4), (66, 8), (71, 18), (80, 21), (63, 24),
    (95, 4), (93, 17), (99, 22), (106, 11), (112, 18),
    (122, 9), (134, 6), (139, 12), (126, 21), (136, 24),
    (151, 5), (154, 17), (165, 8), (159, 21), (170, 24),
];
#[rustfmt::skip]
const SUMMARY_GAPS: &[(usize, usize)] = &[
    (17, 8), (16, 20), (35, 11), (46, 15), (70, 14), (73, 21),
    (95, 8), (109, 18), (130, 10), (130, 21), (161, 9), (165, 21),
];

pub(super) fn summary_title(p: &[u8]) -> bool {
    let f = Frame(p);
    // Dark blue header on both sides. Do not inspect the avatars or names.
    [216, 400].into_iter().all(|x| {
        let (r, g, b) = f.rgb(x, 116);
        r.abs_diff(28) < 18 && g.abs_diff(54) < 20 && b.abs_diff(79) < 22 && r < g && g < b
    }) && f.text(220, 104, SUMMARY_INK, SUMMARY_GAPS, true)
}

pub(super) const SUMMARY_CLOSE: (i32, i32) = (1062, 123);

pub(super) fn summary_button(p: &[u8]) -> bool {
    let f = Frame(p);
    let (x, y) = SUMMARY_CLOSE;
    let at = |dx, dy| f.rgb((x + dx) as usize, (y + dy) as usize);
    // The white X, its dark circular backing and the teal tab. The
    // neighboring help button has neither the X nor this tab.
    [(0, 0), (-7, -7), (7, -7), (-7, 7), (7, 7)]
        .into_iter()
        .all(|(dx, dy)| {
            let (r, g, b) = at(dx, dy);
            r > 210 && g > 210 && b > 170
        })
        && [(0, -12), (0, 12), (-13, 0), (13, 0)]
            .into_iter()
            .all(|(dx, dy)| at(dx, dy).1 < 85)
        && [-21, 21].into_iter().all(|dx| {
            let (r, g, b) = at(dx, 0);
            r.abs_diff(43) < 25 && g.abs_diff(108) < 25 && b.abs_diff(118) < 25
        })
}

#[cfg(test)]
pub(super) fn summary_fixture() -> Vec<u8> {
    let mut p = [79, 54, 28, 255].repeat(1280 * 720);
    let mut set = |x: usize, y: usize, color: [u8; 4]| {
        let i = (y * 1280 + x) * 4;
        p[i..i + 4].copy_from_slice(&color);
    };
    for &(dx, dy) in SUMMARY_INK {
        set(220 + dx, 104 + dy, [216, 232, 237, 255]);
    }
    for x in 1038usize..1087 {
        for y in 106usize..141 {
            let (dx, dy) = (x.abs_diff(1062), y.abs_diff(123));
            let color = if dx.abs_diff(dy) <= 3 && dx + dy <= 18 {
                [216, 250, 255, 255]
            } else if dx * dx + dy * dy <= 16 * 16 {
                [42, 46, 53, 255]
            } else {
                [118, 108, 43, 255]
            };
            set(x, y, color);
        }
    }
    p
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Banner {
    Absent,
    Other,
    Arrival,
}

// Stacked notifications move the caption. Locate it from the horizontal bar
// in 上 and the paper next to the caption, never from the avatar or name.
pub(super) fn banner(p: &[u8]) -> Banner {
    let f = Frame(p);
    let mut result = Banner::Absent;
    for y in 112..=530 {
        // The right-hand side of the bubble is clear of both lines of text.
        let paper = |x, y| {
            let (r, g, b) = f.rgb(x, y);
            r.abs_diff(145) < 20 && g.abs_diff(103) < 18 && b.abs_diff(62) < 18
        };
        if !(1040..=1240)
            .step_by(40)
            .any(|x| paper(x, y) && paper(x, y + 18) && paper(x, y - 6))
        {
            continue;
        }
        for x in 928..=1156 {
            if !paper(x - 5, y + 8) || !paper(x + 88, y + 8) || !paper(x + 48, y + 19) {
                continue;
            }
            result = Banner::Other;
            if f.g(x + 20, y + 14) > 144
                && f.g(x + 29, y + 14) > 144
                && f.g(x + 24, y + 9) > 144
                && f.g(x + 20, y + 9) <= 144
                && f.g(x + 29, y + 9) <= 144
                && caption(&f, x, y)
            {
                return Banner::Arrival;
            }
        }
    }
    result
}

fn caption(f: &Frame, x: usize, y: usize) -> bool {
    // 登上了星球
    f.text(
        x,
        y,
        &[
            (4, 2),
            (6, 6),
            (4, 9),
            (10, 11),
            (6, 14),
            (24, 3),
            (24, 9),
            (29, 6),
            (20, 14),
            (29, 14),
            (36, 2),
            (45, 2),
            (41, 7),
            (41, 12),
            (38, 14),
            (52, 2),
            (60, 4),
            (55, 6),
            (57, 10),
            (61, 14),
            (68, 4),
            (68, 10),
            (73, 4),
            (76, 8),
            (75, 13),
        ],
        &[
            (8, 10),
            (5, 7),
            (20, 6),
            (28, 10),
            (35, 6),
            (37, 10),
            (45, 10),
            (54, 3),
            (60, 13),
            (71, 6),
            (78, 13),
        ],
        true,
    )
}

pub(super) fn confirm(p: &[u8]) -> bool {
    let f = Frame(p);
    // Require the paired cancel and accept buttons, including the right-hand tick.
    if ![
        (481, 207),
        (788, 208),
        (500, 450),
        (606, 449),
        (705, 450),
        (822, 449),
        (676, 442),
        (685, 456),
    ]
    .iter()
    .all(|&(x, y)| f.dark(x, y))
        || ![
            (502, 286),
            (800, 390),
            (447, 444),
            (459, 455),
            (447, 455),
            (459, 444),
            (669, 450),
            (674, 454),
            (684, 446),
        ]
        .iter()
        .all(|&(x, y)| f.light(x, y))
    {
        return false;
    }
    // Centered sentence. Anchor on 是, then mirror around the center to skip
    // the variable-length name. Never accept the inverse or a generic prompt.
    let Some(start) = (409..520).find(|&x| (327..344).any(|y| f.g(x, y) < 154)) else {
        return false;
    };
    // 是否确认允许
    f.text(start-1,327,&[
        (3,2),(13,5),(8,9),(12,11),(5,14),
        (20,2),(26,6),(22,10),(30,10),(28,15),
        (38,3),(40,12),(44,5),(49,6),(47,12),
        (55,2),(55,9),(62,3),(62,8),(65,13),
        (77,2),(72,7),(81,7),(78,12),(82,14),
        (89,3),(89,10),(94,4),(99,9),(98,13)
    ],&[(7,3),(12,13),(22,12),(29,12),(38,10),(44,7),(59,6),(64,4),(73,9),(81,10),(94,7),(102,13)],false) &&
    // 在星球收集资源
    f.text(2*640 - (start-1) - 139,327,&[
        (6,2),(12,3),(3,12),(10,8),(12,14),
        (21,2),(25,6),(23,9),(26,11),(29,15),
        (37,3),(37,10),(45,4),(45,10),(44,14),
        (53,4),(57,8),(60,5),(65,4),(63,12),
        (72,2),(77,4),(75,7),(81,9),(77,13),
        (89,2),(96,2),(94,6),(90,9),(94,13),
        (104,2),(109,7),(116,5),(115,11),(109,13)
    ],&[(12,6),(7,12),(26,3),(29,13),(42,6),(48,14),(55,6),(63,7),(83,13),(92,11),(101,5),(114,6)],false)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) struct Row {
    pub y: i32,
    pub enabled: bool,
}

pub(super) const PANEL_CLOSE: (i32, i32) = (408, 94);

// Full 26×26 X and its negative space, green > 155 at (395,81) after
// normalizing the lossless 2026-12-23 18:17:08.957 owner panel to 720p.
const CLOSE_MASK: [u32; 26] = [
    0x0, 0x0, 0x7c01f0, 0xff03f8, 0xff8ff8, 0x1fffffc, 0x1fffffc, 0xfffffc, 0xfffff8, 0x7ffff0,
    0x7ffff0, 0x3fffe0, 0x1fffc0, 0x1fffe0, 0x3fffe0, 0x7ffff0, 0xfffff8, 0xfffff8, 0x1fffffc,
    0x1fffffc, 0xffcffc, 0xff07f8, 0x7e01f0, 0x0, 0x0, 0x0,
];

pub(super) fn close_button(p: &[u8]) -> bool {
    let f = Frame(p);
    let mut errors = [0u32; 4];
    for (dy, mask) in CLOSE_MASK.iter().enumerate() {
        let row = (0..26).fold(0u32, |bits, dx| {
            bits | (u32::from(f.g(395 + dx, 81 + dy) > 155) << dx)
        });
        let diff = row ^ mask;
        let band = if dy < 13 { 0 } else { 2 };
        errors[band] += (diff & 0x1fff).count_ones();
        errors[band + 1] += (diff >> 13).count_ones();
    }
    errors.iter().all(|&n| n <= 9) && errors.iter().sum::<u32>() <= 24
}

pub(super) fn owner(p: &[u8]) -> bool {
    let f = Frame(p);
    // Top X and the hollow settings gear distinguish the owner's panel from
    // the guest panel (back arrow), which must never be acted upon.
    [
        (402, 87),
        (414, 87),
        (402, 100),
        (414, 100),
        (408, 94),
        (59, 599),
        (72, 599),
        (66, 593),
        (66, 605),
        (260, 250),
    ]
    .iter()
    .all(|&(x, y)| f.light(x, y))
        && [
            (394, 93),
            (423, 93),
            (66, 599),
            (83, 599),
            (219, 597),
            (404, 599),
        ]
        .iter()
        .all(|&(x, y)| f.dark(x, y))
}

pub(super) fn panel(p: &[u8]) -> Option<Vec<Row>> {
    if !owner(p) {
        return None;
    }
    let f = Frame(p);
    let mut rows = Vec::new();
    // Locate each row by its three-dot menu. A partly covered switch must not
    // count as on or as evidence that the list is finished.
    for y in 298..=555 {
        if !f.dark(387, y - 10)
            || !f.dark(387, y + 10)
            || ![377, 387, 397]
                .iter()
                .all(|&x| f.light(x, y) && f.dark(x, y - 5) && f.dark(x, y + 5))
        {
            continue;
        }
        if rows
            .last()
            .is_some_and(|r: &Row| r.y.abs_diff(y as i32) < 8)
        {
            continue;
        }
        let grey = |x, y| {
            let (r, g, b) = f.rgb(x, y);
            g.abs_diff(208) < 14 && r.abs_diff(g) < 10 && b.abs_diff(183) < 17
        };
        let gold = |x, y| {
            let (r, g, b) = f.rgb(x, y);
            r > 188 && g > 135 && r.saturating_sub(g) > 14 && g.saturating_sub(b) > 45
        };
        let off = [(324, y), (331, y - 7), (331, y + 7), (345, y), (346, y + 6)]
            .iter()
            .all(|&(x, y)| grey(x, y))
            && [(301, y), (307, y - 7), (314, y), (312, y + 6)]
                .iter()
                .all(|&(x, y)| f.g(x, y) > 230)
            && (302..312).any(|x| grey(x, y));
        let on = [(301, y), (308, y - 6), (308, y + 6), (322, y), (340, y - 6)]
            .iter()
            .all(|&(x, y)| gold(x, y));
        if off == on {
            return None;
        }
        rows.push(Row {
            y: y as i32,
            enabled: on,
        });
    }
    (!rows.is_empty()).then_some(rows)
}
