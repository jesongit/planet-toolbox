//! Right-hand fishing slot in the normalized BGRX plane. Ignore the adjacent
//! action slot and the mouse badge below the glyph.

type Point = (i32, i32);
struct Slot<'a> {
    image: &'a [u8],
    center: i32,
}
impl Slot<'_> {
    fn pixel(&self, (dx, dy): Point) -> (u8, u8, u8) {
        let i = ((self.center + dy * 1280 + dx) * 4) as usize;
        (self.image[i], self.image[i + 1], self.image[i + 2])
    }
    fn ink(&self, point: Point) -> bool {
        let (b, g, r) = self.pixel(point);
        // The rod can be lit by a yellow action flash. Its bright ivory core
        // remains distinct from the saturated yellow channel in the spool.
        (r >= 177 && g >= 175 && b >= 155 && r.max(g).max(b) - r.min(g).min(b) <= 54)
            || (r >= 215 && g >= 210 && (174..=210).contains(&b) && r.abs_diff(g) <= 28)
    }
    fn hits(&self, points: &[Point]) -> usize {
        points.iter().filter(|&&p| self.ink(p)).count()
    }
    // A thin line downsampled to 576p blends with the water. Accept a mixed
    // pixel only on the expected arc and only on a ridge above both flanks.
    fn arc_hits(&self, points: &[Point]) -> usize {
        points
            .iter()
            .filter(|&&(x, y)| {
                if self.ink((x, y)) {
                    return true;
                }
                let (b, g, r) = self.pixel((x, y));
                let low = b.min(g).min(r);
                if g < 165 || low < 125 || b.max(g).max(r) - low > 70 {
                    return false;
                }
                let (dx, dy) = if x <= -16 && y <= -16 { (3, 0) } else { (0, 3) };
                [(x - dx, y - dy), (x + dx, y + dy)].into_iter().all(|p| {
                    let (b, g, r) = self.pixel(p);
                    low >= b.min(g).min(r).saturating_add(36)
                })
            })
            .count()
    }
}
fn matches_slot(image: &[u8], matches: impl Fn(Slot<'_>) -> bool) -> bool {
    image.len() == 1280 * 720 * 4
        && (667..=671).any(|y| {
            (1219..=1223).any(|x| {
                matches(Slot {
                    image,
                    center: y * 1280 + x,
                })
            })
        })
}

// Thirteen spokes at 22.5° intervals, omitting the lower sector occupied by
// the button hint. Probe the hub, channel, drum, narrow gap and outer rim.
#[rustfmt::skip]
const SPOKES: [[Point;5];13] = [
    [(-4, 4), (-7, 7), (-13, 13), (-17, 17), (-18, 18)],
    [(-6, 2), (-9, 4), (-17,  7), (-22,  9), (-24, 10)],
    [(-6, 0), (-10,0), (-18,  0), (-24,  0), (-26,  0)],
    [(-6,-2), (-9,-4), (-17, -7), (-22, -9), (-24,-10)],
    [(-4,-4), (-7,-7), (-13,-13), (-17,-17), (-18,-18)],
    [(-2,-6), (-4,-9), ( -7,-17), ( -9,-22), (-10,-24)],
    [( 0,-6), ( 0,-10),(  0,-18), (  0,-24), (  0,-26)],
    [( 2,-6), ( 4,-9), (  7,-17), (  9,-22), ( 10,-24)],
    [( 4,-4), ( 7,-7), ( 13,-13), ( 17,-17), ( 18,-18)],
    [( 6,-2), ( 9,-4), ( 17, -7), ( 22, -9), ( 24,-10)],
    [( 6, 0), (10, 0), ( 18,  0), ( 24,  0), ( 26,  0)],
    [( 6, 2), ( 9, 4), ( 17,  7), ( 22,  9), ( 24, 10)],
    [( 4, 4), ( 7, 7), ( 13, 13), ( 17, 17), ( 18, 18)],
];

pub(super) fn visible(image: &[u8]) -> bool {
    matches_slot(image, |slot| {
        if !slot.ink((0, -18)) || !slot.ink((-18, 0)) || !slot.ink((18, 0)) || slot.ink((0, 0)) {
            return false;
        }
        let mut counts = [0u8; 5];
        for spoke in SPOKES {
            for (n, point) in counts.iter_mut().zip(spoke) {
                *n += slot.ink(point) as u8;
            }
        }
        // A rotating crank can bridge the colored channel and hide some rim.
        // The broad drum stays intact in both yellow and teal states.
        let [hub, channel, drum, gap, rim] = counts;
        hub >= 8 && channel <= 5 && drum >= 12 && gap <= 4 && rim >= 7
    })
}

// Absence requires loss of the broad drum on all three sides, not merely a
// failed shape match. Keep out of the crank center and the mouse badge.
pub(super) fn absent(image: &[u8]) -> bool {
    let band = |x: usize, y: usize| super::bright(image, x - 3..x + 4, y - 3..y + 4);
    band(1203, 669) < 15 && band(1239, 669) < 15 && band(1221, 651) < 15
}

pub(super) fn rod(image: &[u8]) -> bool {
    // Tapered rod rises right from the grip. The line loops back above the
    // shaft to a hook on the left. Both arcs must be visible in the same slot.
    #[rustfmt::skip]
    const SHAFT: &[Point] = &[
        (-12,18), (-10,14), (-9,11), (-5,5), (-4,2), (2,-3), (4,-5), (8,-8), (15,-10), (18,-11),
    ];
    #[rustfmt::skip]
    const HOOK: &[Point] = &[
        (-14,-20), (-16,-18), (-18,-16), (-17,-10), (-14,-9), (-11,-9), (-7,-9), (-3,-10),
    ];
    #[rustfmt::skip]
    const LINE: &[Point] = &[
        (2,-12), (4,-13), (6,-14), (9,-15), (11,-16), (15,-17), (18,-17), (20,-17),
    ];
    #[rustfmt::skip]
    const GAPS: &[Point] = &[
        (-12,-14), (-6,-15), (-8,-4), (0,-8), (8,-11), (-14,3), (4,3), (10,0), (7,11), (15,8),
    ];
    matches_slot(image, |s| {
        s.ink((-11, 16))
            && s.ink((-4, 4))
            && s.ink((3, -4))
            && s.hits(SHAFT) >= 9
            && s.arc_hits(HOOK) >= 5
            && s.arc_hits(LINE) >= 5
            && s.hits(GAPS) <= 2
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const IVORY: [u8; 3] = [212, 230, 235];
    fn paint(cx: i32, cy: i32, pixel: impl Fn(i32, i32) -> [u8; 3]) -> Vec<u8> {
        let mut image = vec![0; 1280 * 720 * 4];
        for y in -30..=20 {
            for x in -30..=30 {
                let offset = (((cy + y) * 1280 + cx + x) * 4) as usize;
                image[offset..offset + 3].copy_from_slice(&pixel(x, y));
            }
        }
        image
    }
    #[test]
    fn spool_survives_crank_rotation_in_both_states() {
        for color in [[48, 210, 222], [125, 134, 41]] {
            for direction in [-1, 1] {
                let image = paint(1220, 670, |x, y| {
                    let r = x * x + y * y;
                    if matches!(r, 16..=56 | 170..=484 | 625..=729)
                        || (x * direction >= 4 && y.abs() <= 4)
                    {
                        IVORY
                    } else {
                        color
                    }
                });
                assert!(visible(&image));
                assert!(!rod(&image));
            }
        }
    }
    #[test]
    fn ordinary_rod_needs_both_the_bent_shaft_and_line_loop() {
        for (shaft, line) in [(true, true), (true, false), (false, true)] {
            let image = paint(1222, 668, |x, y| {
                let grip = (-14..=-7).contains(&x) && y >= 9;
                let shaft_curve =
                    (-8..=20).contains(&x) && (y - (x - 21).pow(2) / 32 + 12).abs() <= 2;
                let hook = (-19..=-13).contains(&x) && (y + 20 + (x + 14)).abs() <= 2;
                let loop_left = (-18..=-2).contains(&x) && (y + 9).abs() <= 1;
                let loop_right = (0..=23).contains(&x) && (y + 12 + x.min(15) / 3).abs() <= 1;
                if (shaft && (grip || shaft_curve)) || (line && (hook || loop_left || loop_right)) {
                    IVORY
                } else {
                    [0; 3]
                }
            });
            assert_eq!(rod(&image), shaft && line);
            assert!(!visible(&image));
        }
    }
    #[test]
    fn downscaled_line_requires_local_contrast_on_both_sides() {
        let arc = [(4, -13), (9, -15), (15, -17)];
        for (top, bottom, expected) in [
            (true, true, 3),
            (true, false, 0),
            (false, true, 0),
            (false, false, 0),
        ] {
            let image = paint(1221, 669, |x, y| {
                let line = -12 - x.min(15) / 3;
                if (top && y < line) || (bottom && y > line) {
                    [124, 134, 47]
                } else {
                    [195, 193, 164]
                }
            });
            let slot = Slot {
                image: &image,
                center: 669 * 1280 + 1221,
            };
            assert_eq!(slot.hits(&arc), 0);
            assert_eq!(slot.arc_hits(&arc), expected);
            assert!(!rod(&image) && !visible(&image));
        }
    }

    #[test]
    fn rejects_missing_frames_disks_and_rings_without_channels() {
        assert!(!visible(&[]) && !rod(&[]));
        for hole in [0, 4, 12, 24] {
            let image = paint(1221, 669, |x, y| {
                if (hole * hole..=27 * 27).contains(&(x * x + y * y)) {
                    IVORY
                } else {
                    [0; 3]
                }
            });
            assert!(!visible(&image) && !rod(&image));
        }
    }
}
