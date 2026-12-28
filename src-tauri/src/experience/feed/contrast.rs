//! Fallback for orange scenery that joins the digit to its surroundings.
//! Keep the original glyphs, key placement and minimum contrast.
use super::{ink_bounds, match_plane, matches, Stamina, DIGITS, GLYPHS, STRIDE};

const SIZE: usize = 17 * 21;
const STROKE: u16 = 24;
// Saturate distant colors so a change of scenery at the edge of the
// template cannot dominate the correlation of the antialiased strokes.
const BACKGROUND: u16 = 4 * STROKE;

// Solid stroke BGR measured in the lossless 2026-12-15 10:43, 10:49 and
// 13:21 HUDs and the 2026-12-14 11:57 native 720p HUD.
fn distance(p: &[u8]) -> u16 {
    u16::from(p[0].abs_diff(42)) + u16::from(p[1].abs_diff(98)) + u16::from(p[2].abs_diff(191))
}

pub(super) fn ink(frame: &[u8], x: usize, y: usize) -> bool {
    distance(&frame[y * STRIDE + 4 * x..]) <= STROKE
}

fn clear_sides(frame: &[u8], x: usize, y: usize) -> bool {
    // Include antialiased strokes in the veto, even when only an edge of
    // an adjacent digit survives. Never discard a second connected component.
    for left in [x - 23, x + 8] {
        let mut count = 0;
        for row in y - 8..=y + 8 {
            for col in left..left + 16 {
                if distance(&frame[row * STRIDE + col * 4..]) <= 40 {
                    count += 1;
                    if count >= 8 {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn complete(frame: &[u8], x: usize, y: usize, digit: usize, glyph: &[u8]) -> bool {
    if digit == 0 {
        if ![(x - 5, y), (x + 5, y), (x, y - 7), (x, y + 7)]
            .iter()
            .all(|&(cx, cy)| ink(frame, cx, cy))
        {
            return false;
        }
        let hole = (y - 2..=y + 2).flat_map(|cy| (x - 2..=x + 2).map(move |cx| (cx, cy)));
        if hole.filter(|&(cx, cy)| ink(frame, cx, cy)).count() > 3 {
            return false;
        }
    }
    // Require real orange strokes across the whole digit, including the
    // top and bottom. A matching fragment alone cannot authorize input.
    for (band, rows) in glyph.chunks_exact(7 * 17).enumerate() {
        let mut total = 0;
        let mut solid = 0;
        for (i, &v) in rows.iter().enumerate() {
            if v >= 160 {
                total += 1;
                solid += ink(frame, x - 8 + i % 17, y - 10 + band * 7 + i / 17) as usize;
            }
        }
        if total == 0 || solid * 2 < total {
            return false;
        }
    }
    true
}

pub(super) fn probe(frame: &[u8], original: Stamina) -> Stamina {
    let (left, top, right, bottom, count) = ink_bounds(frame, ink);
    if count < 40 {
        return original;
    }
    let (x, y) = ((left + right) / 2, (top + bottom) / 2);
    if !(5..=14).contains(&(right - left + 1))
        || !(14..=19).contains(&(bottom - top + 1))
        || !(1027..=1033).contains(&x)
        || !(570..=574).contains(&y)
    {
        return Stamina::ContrastBounds;
    }
    if !clear_sides(frame, x, y) {
        return Stamina::ContrastAdjacent;
    }
    let (zero, z) = GLYPHS.split_at(SIZE);
    let key_at = |zx, zy| matches(frame, zx, zy, z, 15, false, 0.87);
    // Anchor on the complete keycap before scanning possible glyph positions.
    let Some((zx, zy)) =
        (600..=604).find_map(|zy| (1090..=1092).find(|&zx| key_at(zx, zy)).map(|zx| (zx, zy)))
    else {
        return Stamina::MissingZ;
    };
    let mut found = None;
    let mut aligned = false;
    for (digit, glyph) in std::iter::once(zero)
        .chain(DIGITS.chunks_exact(SIZE))
        .enumerate()
    {
        for cy in y - 1..=y + 1 {
            for cx in x - 1..=x + 1 {
                // Keep the original high-digit veto too. Color distance
                // provides contrast when both scene and text are orange.
                if digit > 5 && matches(frame, cx, cy, glyph, 17, true, 0.88) {
                    return Stamina::ContrastHigh;
                }
                if !match_plane(frame, cx, cy, glyph, 17, 0.88, |p| {
                    i64::from(BACKGROUND.saturating_sub(distance(p)))
                }) {
                    continue;
                }
                if digit > 5 {
                    return Stamina::ContrastHigh;
                }
                if found.is_some_and(|previous| previous != digit) {
                    return Stamina::ContrastUncertain;
                }
                found = Some(digit);
                if !(1027..=1033).contains(&cx)
                    || !(570..=574).contains(&cy)
                    || !complete(frame, cx, cy, digit, glyph)
                    || !clear_sides(frame, cx, cy)
                {
                    continue;
                }
                let (dx, dy) = (zx - cx, zy - cy);
                aligned |= if digit == 0 {
                    (cx >= 1029 && (dx, dy) == (60, 29))
                        || (cx <= 1031 && (61..=63).contains(&dx) && (30..=32).contains(&dy))
                } else {
                    (59..=63).contains(&dx) && (29..=32).contains(&dy)
                };
            }
        }
    }
    if aligned {
        Stamina::ContrastLow
    } else {
        Stamina::ContrastUncertain
    }
}
