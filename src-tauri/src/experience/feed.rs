//! Independent HUD checks for stamina and an empty food slot, both anchored to Z.
mod contrast;
mod icons;
mod readiness;
pub(crate) use readiness::{read, Availability, Icons, Readiness};
// 17×21 masks for 1..=9 from lossless PNGs. 3 is the native 720p stamina
// glyph. The other digits are scaled from collection counters and loot text.
const DIGITS: &[u8; 9 * 17 * 21] = include_bytes!("stamina.bin");
const CUTLERY: &[u8; 31 * 31] = include_bytes!("cutlery.bin");
const GLYPHS: &[u8; 582] = include_bytes!("feed.bin");
const STRIDE: usize = 1280 * 4;

fn orange(frame: &[u8], x: usize, y: usize) -> bool {
    let pixel = &frame[y * STRIDE + 4 * x..];
    let (b, g, r) = (pixel[0] as i32, pixel[1] as i32, pixel[2] as i32);
    r >= 125 && r - g >= 40 && g - b >= 17
}

fn isolated_sides(frame: &[u8], x: usize, y: usize) -> bool {
    // An adjacent digit disqualifies the digit, even when the last digit is right-aligned.
    for side in [x - 23, x + 8] {
        let mut ink = 0;
        for row in y - 8..=y + 8 {
            for col in side..side + 16 {
                ink += orange(frame, col, row) as usize;
                if ink >= 8 {
                    return false;
                }
            }
        }
    }
    true
}

fn isolated(frame: &[u8], x: usize, y: usize) -> bool {
    if !isolated_sides(frame, x, y) {
        return false;
    }
    let mut center = 0;
    for row in y - 2..=y + 2 {
        for col in x - 2..=x + 2 {
            center += orange(frame, col, row) as usize;
        }
    }
    center <= 3
}

fn matches(
    frame: &[u8],
    x: usize,
    y: usize,
    glyph: &[u8],
    w: usize,
    digit: bool,
    threshold: f64,
) -> bool {
    match_plane(frame, x, y, glyph, w, threshold, |p| {
        // Red minus blue isolates orange ink even against a light scene.
        if digit {
            p[2] as i64 - p[0] as i64
        } else {
            p[1] as i64
        }
    })
}

fn match_plane(
    frame: &[u8],
    x: usize,
    y: usize,
    glyph: &[u8],
    w: usize,
    threshold: f64,
    value: impl Fn(&[u8]) -> i64,
) -> bool {
    let h = glyph.len() / w;
    let (mut sx, mut sy, mut xx, mut yy, mut xy) = (0i64, 0i64, 0i64, 0i64, 0i64);
    for (j, row) in glyph.chunks_exact(w).enumerate() {
        let offset = (y + j - h / 2) * STRIDE + (x - w / 2) * 4;
        for (i, &v) in row.iter().enumerate() {
            let p = &frame[offset + i * 4..];
            let a = value(p);
            let b = v as i64;
            sx += a;
            sy += b;
            xx += a * a;
            yy += b * b;
            xy += a * b;
        }
    }
    let n = glyph.len() as i64;
    let variance = n * xx - sx * sx;
    variance > n * n * 18 * 18
        && (n * xy - sx * sy) as f64
            >= threshold * ((variance as f64) * ((n * yy - sy * sy) as f64)).sqrt()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stamina {
    #[default]
    NoInk,
    Bounds,
    Adjacent,
    Uncertain,
    MissingZ,
    Low,
    Aligned,
    ContrastLow,
    ContrastBounds,
    ContrastAdjacent,
    ContrastUncertain,
    ContrastHigh,
}
impl Stamina {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NoInk => "no_ink",
            Self::Bounds => "bounds",
            Self::Adjacent => "adjacent",
            Self::Uncertain => "uncertain",
            Self::MissingZ => "missing_z",
            Self::Low => "low",
            Self::Aligned => "low_aligned",
            Self::ContrastLow => "contrast_low",
            Self::ContrastBounds => "contrast_bounds",
            Self::ContrastAdjacent => "contrast_adjacent",
            Self::ContrastUncertain => "contrast_uncertain",
            Self::ContrastHigh => "contrast_high",
        }
    }
    pub(super) fn low(self) -> bool {
        matches!(self, Self::Low | Self::Aligned | Self::ContrastLow)
    }
}

// Diagnostic measurements only. Never use this independent keycap search
// to authorize a press when the relative digit-to-key alignment failed.
pub(super) fn evidence(
    frame: &[u8],
    stamina: Stamina,
    active: bool,
) -> Option<(bool, [u16; 5], u16)> {
    if !active && stamina == Stamina::NoInk {
        return None;
    }
    let key = stamina.low()
        || (600..=604).any(|y| {
            (1090..=1092).any(|x| matches(frame, x, y, &GLYPHS[17 * 21..], 15, false, 0.87))
        });
    if !active && !key && stamina != Stamina::MissingZ {
        return None;
    }
    let (left, top, right, bottom, ink) = orange_bounds(frame);
    let bounds = if ink == 0 {
        [0; 5]
    } else {
        [
            left as u16,
            top as u16,
            right as u16,
            bottom as u16,
            ink as u16,
        ]
    };
    Some((key, bounds, ink_bounds(frame, contrast::ink).4 as u16))
}

#[cfg(test)]
pub(super) fn detect(frame: &[u8]) -> bool {
    probe(frame).low()
}

pub(super) fn probe(frame: &[u8]) -> Stamina {
    if frame.len() != 720 * STRIDE {
        return Stamina::NoInk;
    }
    match zero_with_z(frame) {
        Stamina::Low => Stamina::Low,
        zero => {
            let other = one_to_five(frame);
            if zero == Stamina::MissingZ && !other.low() {
                zero
            } else if matches!(other, Stamina::Bounds | Stamina::Adjacent) {
                contrast::probe(frame, other)
            } else {
                other
            }
        }
    }
}

// Keep the original zero probes, center-hole check and Z placement. Also
// accept the exact relative offset seen on the newer native 720p HUD.
fn zero_with_z(frame: &[u8]) -> Stamina {
    let mut result = Stamina::NoInk;
    let (zero, z) = GLYPHS.split_at(17 * 21);
    for y in 570..=574 {
        for x in 1027..=1033 {
            if !orange(frame, x - 5, y)
                || !orange(frame, x + 5, y)
                || !orange(frame, x, y - 7)
                || !orange(frame, x, y + 7)
            {
                continue;
            }
            if !matches(frame, x, y, zero, 17, true, 0.88) || !isolated(frame, x, y) {
                continue;
            }
            result = Stamina::MissingZ;
            if x >= 1029 && matches(frame, x + 60, y + 29, z, 15, false, 0.87) {
                return Stamina::Low;
            }
            if x <= 1031
                && (y + 30..=y + 32).any(|zy| {
                    (x + 61..=x + 63).any(|zx| matches(frame, zx, zy, z, 15, false, 0.87))
                })
            {
                return Stamina::Low;
            }
        }
    }
    result
}

fn orange_bounds(frame: &[u8]) -> (usize, usize, usize, usize, usize) {
    ink_bounds(frame, orange)
}

fn ink_bounds(
    frame: &[u8],
    ink_at: impl Fn(&[u8], usize, usize) -> bool,
) -> (usize, usize, usize, usize, usize) {
    let mut left = usize::MAX;
    let mut right = 0;
    let mut top = usize::MAX;
    let mut bottom = 0;
    let mut ink = 0;
    for y in 561..=583 {
        for x in 1019..=1041 {
            if ink_at(frame, x, y) {
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
                ink += 1;
            }
        }
    }
    (left, top, right, bottom, ink)
}

// The narrower 3 in a native 720p frame is centered at (1031, 572),
// with Z at (1091, 601). Check both glyphs at their relative positions.
fn one_to_five(frame: &[u8]) -> Stamina {
    let (left, top, right, bottom, ink) = orange_bounds(frame);
    if ink < 40 {
        return Stamina::NoInk;
    }
    if !(5..=14).contains(&(right - left + 1)) || !(14..=19).contains(&(bottom - top + 1)) {
        return Stamina::Bounds;
    }
    let x = (left + right) / 2;
    let y = (top + bottom) / 2;
    if !(1027..=1033).contains(&x) || !(570..=574).contains(&y) {
        return Stamina::Bounds;
    }
    if !isolated_sides(frame, x, y) {
        return Stamina::Adjacent;
    }
    let fits = |glyph: &[u8]| {
        (x - 1..=x + 1)
            .any(|cx| (y - 1..=y + 1).any(|cy| matches(frame, cx, cy, glyph, 17, true, 0.88)))
    };
    let (low, high) = DIGITS.split_at(5 * 17 * 21);
    // Veto similar high digits even if a low template also matches.
    if !low.chunks_exact(17 * 21).any(fits)
        || high.chunks_exact(17 * 21).any(fits)
        || fits(&GLYPHS[..17 * 21])
    {
        return Stamina::Uncertain;
    }
    let z = &GLYPHS[17 * 21..];
    if (y + 29..=y + 32)
        .any(|zy| (x + 59..=x + 63).any(|zx| matches(frame, zx, zy, z, 15, false, 0.87)))
    {
        return Stamina::Low;
    }
    // 3840×2160 HUD: the left toe of 5 shifts the ink midpoint to 1027.
    // Re-anchor Z only on the full glyph at 1028, keeping the 63 px limit.
    if x == 1027
        && isolated_sides(frame, x + 1, y)
        && matches(frame, x + 1, y, &low[4 * 17 * 21..], 17, true, 0.88)
        && !low[..4 * 17 * 21].chunks_exact(17 * 21).any(fits)
        && (y + 29..=y + 32).any(|zy| matches(frame, 1091, zy, z, 15, false, 0.87))
    {
        return Stamina::Aligned;
    }
    Stamina::MissingZ
}

// Match the cream spoon bowl, fork and both handles against their darker gaps.
// The source patch excludes inventory, stamina arc, digits and keycap.
fn cutlery(frame: &[u8], x: usize, y: usize) -> bool {
    for (dx, dy) in [(8, 8), (18, 11), (8, 23), (22, 23)] {
        let i = (y + dy - 15) * STRIDE + (x + dx - 15) * 4;
        let [b, g, r] = [frame[i], frame[i + 1], frame[i + 2]];
        if g < 160 || r < 160 || b < 125 || r.abs_diff(g) > 45 || g.abs_diff(b) > 65 {
            return false;
        }
    }
    matches(frame, x, y, CUTLERY, 31, false, 0.85)
}

pub(super) fn no_food(frame: &[u8]) -> bool {
    if frame.len() != 720 * STRIDE {
        return false;
    }
    let z = &GLYPHS[17 * 21..];
    for y in 570..=574 {
        for x in 1089..=1093 {
            if !cutlery(frame, x, y) {
                continue;
            }
            for zy in y + 29..=y + 32 {
                for zx in x - 1..=x + 1 {
                    if matches(frame, zx, zy, z, 15, false, 0.87) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_digit(frame: &mut [u8], digit: usize, x: usize) {
        let glyph = if digit == 0 {
            &GLYPHS[..17 * 21]
        } else {
            &DIGITS[(digit - 1) * 17 * 21..digit * 17 * 21]
        };
        for (i, &v) in glyph.iter().enumerate() {
            let offset = (562 + i / 17) * STRIDE + (x + i % 17 - 8) * 4;
            for (channel, color) in [42u16, 98, 191].into_iter().enumerate() {
                let value = 30 + (color - 30) * u16::from(v.saturating_sub(18)) / 173;
                frame[offset + channel] = frame[offset + channel].max(value as u8);
            }
        }
    }

    fn draw_z(frame: &mut [u8], x: usize, y: usize) {
        for (i, &v) in GLYPHS[17 * 21..].iter().enumerate() {
            let offset = (y + i / 15 - 7) * STRIDE + (x + i % 15 - 7) * 4;
            frame[offset..offset + 3].fill(v);
        }
    }

    // Synthetic compositing for regression only. The production templates
    // remain the original lossless glyph masks.
    fn on_orange(frame: &mut [u8], bg: [u8; 3], digits: &[(usize, usize)]) {
        for p in frame[555 * STRIDE..615 * STRIDE].chunks_exact_mut(4) {
            p[..3].copy_from_slice(&bg);
        }
        for &(digit, x) in digits {
            let glyph = if digit == 0 {
                &GLYPHS[..357]
            } else {
                &DIGITS[(digit - 1) * 357..digit * 357]
            };
            for (i, &v) in glyph.iter().enumerate() {
                let offset = (562 + i / 17) * STRIDE + (x + i % 17 - 8) * 4;
                let alpha = u16::from(v.saturating_sub(18));
                for (ch, fg) in [42u16, 98, 191].into_iter().enumerate() {
                    let prev = u16::from(frame[offset + ch]);
                    frame[offset + ch] = ((prev * (173 - alpha) + fg * alpha + 86) / 173) as u8;
                }
            }
        }
    }

    #[test]
    fn orange_scenery_requires_single_low_digit_and_matching_key() {
        let mut frame = vec![0; 720 * STRIDE];
        for bg in [[55, 90, 142], [85, 145, 215], [20, 55, 132], [80, 118, 180]] {
            for digit in 0..=9 {
                on_orange(&mut frame, bg, &[(digit, 1029)]);
                assert!(!detect(&frame));
                draw_z(&mut frame, 1091, 603);
                assert_eq!(orange_bounds(&frame).4, 529);
                let result = probe(&frame);
                assert_eq!(
                    result.low(),
                    digit <= 5,
                    "{bg:?}, digit {digit}, {result:?}"
                );
                if digit <= 5 {
                    assert_eq!(result, Stamina::ContrastLow);
                }
            }
        }
    }

    #[test]
    fn mixed_orange_background_keeps_the_digit_separate_from_scene_ink() {
        let mut frame = vec![0; 720 * STRIDE];
        // Reproduce only the reported orange counts, without assuming that
        // the original scene or the actual digit can be recovered from logs.
        for count in [413, 420, 500, 513] {
            on_orange(&mut frame, [55, 90, 142], &[(5, 1029)]);
            draw_z(&mut frame, 1091, 603);
            let mut remaining = 529 - count;
            for y in 561..=583 {
                for x in 1019..=1041 {
                    if remaining > 0 && (!(1021..=1037).contains(&x) || y == 561 || y == 583) {
                        let offset = y * STRIDE + x * 4;
                        frame[offset..offset + 3].fill(60);
                        remaining -= 1;
                    }
                }
            }
            assert_eq!(one_to_five(&frame), Stamina::Bounds);
            let result = probe(&frame);
            assert_eq!(result, Stamina::ContrastLow);
            let (key, bounds, strokes) = evidence(&frame, result, false).unwrap();
            assert_eq!(bounds[4], count);
            assert!(key && (40..=150).contains(&strokes));
        }
    }

    #[test]
    fn background_edges_do_not_replace_or_obscure_stroke_evidence() {
        let mut frame = vec![0; 720 * STRIDE];
        for digit in 0..=9 {
            on_orange(&mut frame, [55, 90, 142], &[(digit, 1029)]);
            for row in 561..=583 {
                for col in 1019..=1041 {
                    if !(1023..=1035).contains(&col) || !(563..=581).contains(&row) {
                        let start = row * STRIDE + col * 4;
                        frame[start..start + 3].copy_from_slice(&[85, 145, 215]);
                    }
                }
            }
            draw_z(&mut frame, 1091, 603);
            assert_eq!(detect(&frame), digit <= 5, "digit {digit}");
        }
    }

    #[test]
    fn orange_scenery_never_hides_a_neighbor_or_replaces_missing_strokes() {
        let mut frame = vec![0; 720 * STRIDE];
        let bg = [55, 90, 142];
        for digit in 0..=5 {
            for neighbor in 0..=9 {
                for nx in [1014, 1044] {
                    on_orange(&mut frame, bg, &[(digit, 1029), (neighbor, nx)]);
                    draw_z(&mut frame, 1091, 603);
                    assert!(!detect(&frame), "{digit}, neighbor {neighbor} at {nx}");
                }
            }
            on_orange(&mut frame, bg, &[(digit, 1029)]);
            draw_z(&mut frame, 1097, 603);
            assert!(!detect(&frame));
            for first in [563, 570, 577] {
                on_orange(&mut frame, bg, &[(digit, 1029)]);
                draw_z(&mut frame, 1091, 603);
                for p in frame[first * STRIDE..(first + 5) * STRIDE].chunks_exact_mut(4) {
                    p[..3].copy_from_slice(&bg);
                }
                assert!(!detect(&frame), "partial {digit} at {first}");
            }
        }
        for blank in [bg, [42, 98, 191], [43, 102, 190]] {
            on_orange(&mut frame, blank, &[]);
            draw_z(&mut frame, 1091, 603);
            assert!(!detect(&frame));
        }
    }

    #[test]
    fn left_edge_five_needs_full_aligned_glyph_key_and_clear_sides() {
        let mut frame = vec![30; 720 * STRIDE];
        draw_digit(&mut frame, 5, 1028);
        let (_, _, right, _, _) = orange_bounds(&frame);
        let toe = 579 * STRIDE + (2055 - right) * 4;
        frame[toe..toe + 3].copy_from_slice(&[42, 98, 191]);
        let (left, _, right, _, _) = orange_bounds(&frame);
        assert_eq!((left + right) / 2, 1027);
        assert_eq!(probe(&frame), Stamina::MissingZ);
        draw_z(&mut frame, 1092, 603);
        assert!(!detect(&frame));
        frame[590 * STRIDE..620 * STRIDE].fill(30);
        draw_z(&mut frame, 1091, 603);
        assert_eq!(probe(&frame), Stamina::Aligned);
        let (key, bounds, _) = evidence(&frame, probe(&frame), false).unwrap();
        assert!(key && bounds[0] == left as u16);
        draw_digit(&mut frame, 1, 1013);
        assert!(!detect(&frame));
        for digit in [1, 2, 3, 4, 6, 7, 8, 9] {
            frame[550 * STRIDE..590 * STRIDE].fill(30);
            draw_digit(&mut frame, digit, 1027);
            assert_ne!(probe(&frame), Stamina::Aligned);
        }
    }
    #[test]
    fn only_single_orange_zero_through_five_with_z() {
        let mut frame = vec![30; 720 * STRIDE];
        for digit in 0..=9 {
            frame[550 * STRIDE..620 * STRIDE].fill(30);
            draw_digit(&mut frame, digit, 1029);
            assert!(!detect(&frame));
            draw_z(&mut frame, 1091, 603);
            assert_eq!(detect(&frame), digit <= 5, "digit {digit}");
            draw_digit(&mut frame, 1, 1014);
            assert!(!detect(&frame), "1{digit}");
            draw_digit(&mut frame, 2, 999);
            assert!(!detect(&frame), "21{digit}");
            frame[550 * STRIDE..590 * STRIDE].fill(30);
            draw_digit(&mut frame, digit, 1029);
            draw_digit(&mut frame, 5, 1044);
            assert!(!detect(&frame), "{digit}5");
        }
    }

    #[test]
    fn zero_also_accepts_the_native_three_alignment() {
        let mut frame = vec![30; 720 * STRIDE];
        draw_digit(&mut frame, 0, 1031);
        draw_z(&mut frame, 1091, 601);
        assert!(detect(&frame));
        draw_digit(&mut frame, 1, 1016);
        assert!(!detect(&frame));
    }

    #[test]
    fn native_three_alignment_rejects_displaced_keycap_and_hidden_hud() {
        let mut frame = vec![30; 720 * STRIDE];
        draw_digit(&mut frame, 3, 1031);
        draw_z(&mut frame, 1091, 601);
        assert!(detect(&frame));
        frame[590 * STRIDE..620 * STRIDE].fill(30);
        draw_z(&mut frame, 1098, 601);
        assert!(!detect(&frame));
        frame[550 * STRIDE..620 * STRIDE].fill(30);
        draw_z(&mut frame, 1091, 601);
        assert!(!detect(&frame));
        draw_digit(&mut frame, 3, 1031);
        for pixel in frame[562 * STRIDE..583 * STRIDE].chunks_exact_mut(4) {
            pixel[0] = pixel[2];
            pixel[1] = pixel[2];
        }
        assert!(!detect(&frame));
    }

    #[test]
    fn cutlery_needs_z_but_not_zero() {
        let mut frame = vec![0; 720 * STRIDE];
        assert!(!no_food(&frame[..100]));
        for (i, &v) in CUTLERY.iter().enumerate() {
            let offset = (557 + i / 31) * STRIDE + (1076 + i % 31) * 4;
            frame[offset..offset + 3].fill(v);
        }
        assert!(!no_food(&frame));
        for (i, &v) in GLYPHS[17 * 21..].iter().enumerate() {
            let offset = (595 + i / 15) * STRIDE + (1084 + i % 15) * 4;
            frame[offset..offset + 3].fill(v);
        }
        assert!(no_food(&frame));
        assert!(!detect(&frame));
        frame[557 * STRIDE..588 * STRIDE].fill(220);
        assert!(!no_food(&frame));
    }

    #[test]
    fn requires_both_glyphs_and_no_adjacent_digit() {
        let mut frame = vec![0; 720 * STRIDE];
        assert!(!detect(&frame[..100]));
        let (zero, z) = GLYPHS.split_at(17 * 21);
        for (i, &v) in zero.iter().enumerate() {
            let offset = (562 + i / 17) * STRIDE + (1021 + i % 17) * 4;
            frame[offset..offset + 3].copy_from_slice(&[42, 98, v]);
        }
        assert!(!detect(&frame));
        for (i, &v) in z.iter().enumerate() {
            let offset = (595 + i / 15) * STRIDE + (1084 + i % 15) * 4;
            frame[offset..offset + 3].fill(v);
        }
        assert!(detect(&frame));
        for y in 564..=580 {
            let offset = y * STRIDE + 1016 * 4;
            frame[offset..offset + 3].copy_from_slice(&[42, 98, 191]);
        }
        assert!(!detect(&frame));
        frame[562 * STRIDE..583 * STRIDE].fill(0);
        assert!(!detect(&frame));
    }
}
