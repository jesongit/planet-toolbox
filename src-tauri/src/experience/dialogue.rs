//! The animated dialogue marker has a pale yellow core and a dark brown outline.
//! Zeroes in the template are ignored, including the scene below the bubble.
const MASK: &[u8; 20 * 16] = include_bytes!("dialogue.bin");
const WIDTH: usize = 1280;

fn pixel(frame: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let p = (y * WIDTH + x) * 4;
    (frame[p + 2], frame[p + 1], frame[p])
}

fn ink((r, g, b): (u8, u8, u8)) -> u8 {
    if r >= 211 && g >= 194 && r.abs_diff(g) <= 43 && b >= 98 && g.saturating_sub(b) >= 53 {
        1
    } else if (48..=178).contains(&r) && g < 150 && r >= g && g >= b && r - b >= 17 {
        2
    } else {
        0
    }
}

fn panel(frame: &[u8]) -> bool {
    // Blank bottom margin of the cream dialogue panel on both sides of the arrow.
    [560, 700].into_iter().all(|left| {
        let mut count = 0;
        for y in [683, 688, 693] {
            for x in (left..=left + 20).step_by(5) {
                let (r, g, b) = pixel(frame, x, y);
                if r >= 207
                    && g >= 203
                    && b >= 176
                    && r.abs_diff(g) <= 16
                    && (8..=43).contains(&g.saturating_sub(b))
                {
                    count += 1;
                }
            }
        }
        count >= 12
    })
}

pub(super) fn detect(frame: &[u8]) -> Option<(i32, i32)> {
    if frame.len() != WIDTH * 720 * 4 || !panel(frame) {
        return None;
    }
    let mut best = None;
    let mut score = 0;
    for y in 688..=711 {
        for x in 632..=648 {
            // Side probes still work when the pointer tip covers the centre.
            if ink(pixel(frame, x - 4, y - 2)) != 1 && ink(pixel(frame, x + 3, y - 2)) != 1 {
                continue;
            }
            let mut yellow = 0;
            let mut brown = 0;
            for (j, row) in MASK.chunks_exact(20).enumerate() {
                for (i, &want) in row.iter().enumerate() {
                    if want != 0 && ink(pixel(frame, x + i - 10, y + j - 7)) == want {
                        if want == 1 {
                            yellow += 1
                        } else {
                            brown += 1
                        }
                    }
                }
            }
            // Require both colours independently. A small cursor may obscure part of either.
            let total = yellow + 2 * brown;
            if yellow >= 92 && brown >= 48 && total >= 215 && total > score {
                score = total;
                best = Some((x as i32, y as i32));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_marker_needs_both_inks_and_the_panel() {
        assert_eq!(detect(&[]), None);
        for (x, y) in [(632, 688), (640, 702), (648, 711)] {
            let mut f = [212u8, 234, 236, 255].repeat(WIDTH * 720);
            for &part in &[1, 2] {
                for (i, &kind) in MASK.iter().enumerate() {
                    if kind == part {
                        let p = 4 * ((y + i / 20 - 7) * WIDTH + x + i % 20 - 10);
                        f[p..p + 3].copy_from_slice(if part == 1 {
                            &[149, 239, 255]
                        } else {
                            &[50, 71, 90]
                        });
                    }
                }
                if part == 1 {
                    assert_eq!(detect(&f), None);
                }
            }
            assert_eq!(detect(&f), Some((x as i32, y as i32)));
            for row in f.chunks_exact_mut(WIDTH * 4) {
                row[560 * 4..581 * 4].fill(0);
            }
            assert_eq!(detect(&f), None);
        }
    }
}
