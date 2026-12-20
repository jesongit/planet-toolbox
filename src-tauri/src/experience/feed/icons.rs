//! Fixed HUD slots in the 1280×720 BGRX plane. Only check the glyphs above
//! the mouse badges. Neither the item count nor the scene behind them is fixed.

type Point = (i32, i32);
struct Icon {
    x: i32,
    // Every part must be visible. A bright patch in a different part cannot
    // compensate for a missing stroke, eye or opening.
    parts: &'static [&'static [Point]],
    gaps: &'static [Point],
}

const RUNNER: Icon = Icon {
    x: 1221,
    parts: &[
        // Swept head, back of the face, chin.
        &[
            (-1, -13),
            (4, -11),
            (9, -9),
            (-3, -8),
            (-3, -4),
            (1, -5),
            (5, -4),
            (5, 1),
            (9, 1),
        ],
        // Shoulder, bent arm and trailing foot.
        &[
            (-4, 5),
            (-2, 7),
            (-10, 7),
            (-11, 9),
            (-12, 12),
            (-12, 15),
            (-3, 11),
        ],
        // Forward stride and raised toe.
        &[
            (2, 8),
            (4, 10),
            (5, 13),
            (6, 15),
            (9, 16),
            (11, 14),
            (13, 12),
        ],
    ],
    gaps: &[
        (8, -5),
        (8, -3),
        (12, -5),
        (12, -3), // two eye slits
        (-8, -7),
        (-8, 0),
        (10, 5),
        (8, 8),
        (-8, 14),
        (-5, 15),
        (0, 14),
        (16, 4),
    ],
};
const CUP: Icon = Icon {
    x: 1152,
    parts: &[
        // Sparkle, separate from the angled rim.
        &[(11, -14), (8, -12), (11, -12), (14, -12), (11, -9)],
        &[
            (1, -14),
            (-4, -12),
            (-8, -10),
            (-11, -8),
            (-15, -5),
            (-16, -2),
        ],
        // Two sides of the glass and the sloping foot.
        &[
            (-15, 3),
            (-13, 7),
            (-11, 11),
            (-9, 14),
            (-6, 16),
            (7, 15),
            (12, 12),
            (13, 8),
            (14, 4),
            (13, 0),
        ],
        // Wave inside the bowl.
        &[(-7, 1), (-6, 4), (-4, 8), (-2, 10), (0, 5), (4, 7), (7, 4)],
    ],
    gaps: &[
        (-12, -13),
        (6, -16),
        (16, -7),
        (-10, -4),
        (-5, -6),
        (0, -8),
        (3, -4),
        (7, -2),
        (-12, 2),
        (-10, 8),
        (0, 13),
        (9, 9),
        (11, 4),
    ],
};

impl Icon {
    fn visible(&self, frame: &[u8]) -> bool {
        if frame.len() != 1280 * 720 * 4 {
            return false;
        }
        // Allow subpixel rounding of the whole symbol, never its parts separately.
        (664..=668).any(|y| {
            (self.x - 2..=self.x + 2).any(|x| {
                let sample = |points: &[Point], solid: bool, mut tolerance: u8| {
                    let mut sum = 0;
                    for &(dx, dy) in points {
                        let offset = (((y + dy) * 1280 + x + dx) * 4) as usize;
                        let p = &frame[offset..];
                        let (b, g, r) = (p[0], p[1], p[2]);
                        let ink = r >= 185
                            && g >= 185
                            && b >= 155
                            && r.abs_diff(g) <= 28
                            && b.abs_diff(g) <= 45;
                        if ink != solid {
                            tolerance = tolerance.checked_sub(1)?;
                        }
                        sum += b as i32 + g as i32 + r as i32;
                    }
                    Some(sum / points.len() as i32)
                };
                // Reject low-contrast noise straddling the white cutoff.
                let mut weakest = i32::MAX;
                for part in self.parts {
                    let Some(value) = sample(part, true, 1) else {
                        return false;
                    };
                    weakest = weakest.min(value);
                }
                sample(self.gaps, false, 2).is_some_and(|bg| weakest - bg >= 3 * 27)
            })
        })
    }
}

pub(crate) fn running(frame: &[u8]) -> bool {
    RUNNER.visible(frame)
}
pub(crate) fn cup(frame: &[u8]) -> bool {
    CUP.visible(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(frame: &mut [u8], icon: &Icon, center: i32, skip: Option<usize>) {
        for (index, part) in icon.parts.iter().enumerate() {
            if skip == Some(index) {
                continue;
            }
            for &(x, y) in *part {
                let i = (((666 + y) * 1280 + center + x) * 4) as usize;
                frame[i..i + 3].copy_from_slice(&[213, 230, 234]);
            }
        }
    }
    #[test]
    fn independent_slots_require_whole_glyphs() {
        let mut frame = vec![0; 1280 * 720 * 4];
        draw(&mut frame, &RUNNER, RUNNER.x + 1, None);
        assert!(running(&frame) && !cup(&frame));
        draw(&mut frame, &CUP, CUP.x - 1, None);
        assert!(running(&frame) && cup(&frame));
        for icon in [&CUP, &RUNNER] {
            for index in 0..icon.parts.len() {
                frame.fill(0);
                draw(&mut frame, icon, icon.x, Some(index));
                assert!(!running(&frame) && !cup(&frame));
            }
        }
        frame.fill(0);
        draw(&mut frame, &RUNNER, CUP.x, None);
        draw(&mut frame, &CUP, RUNNER.x, None);
        assert!(!running(&frame) && !cup(&frame));
    }
    #[test]
    fn rejects_faint_background_straddling_the_ink_cutoff() {
        let mut frame = vec![184; 1280 * 720 * 4];
        for icon in [&CUP, &RUNNER] {
            draw(&mut frame, icon, icon.x, None);
        }
        for p in &mut frame {
            *p = (*p).min(190);
        }
        assert!(!running(&frame) && !cup(&frame));
    }
    #[test]
    fn rejects_blank_bright_filled_or_incomplete_frames() {
        let mut frame = vec![0; 1280 * 720 * 4];
        for shade in [0, 128, 234, 255] {
            frame.fill(shade);
            assert!(!running(&frame) && !cup(&frame));
        }
        assert!(!running(&[]) && !cup(&frame[4..]));
    }
}
