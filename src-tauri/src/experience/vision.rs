//! Match UI glyphs inside the opaque buttons, never the world behind them.
const W: usize = 1280;
const H: usize = 720;
const ICONS: &[u8; 3168] = include_bytes!("icons.bin");
const PIN: usize = 28 * 28;
const SHELL: &[u8; PIN] = include_bytes!("shell.bin");

#[inline(always)]
fn gold(p: &[u8]) -> bool {
    let [b, g, r] = [p[0], p[1], p[2]];
    r >= 177 && g >= 127 && r.saturating_sub(b) >= 88 && g.saturating_sub(b) >= 51 && r > g
}

#[inline(always)]
fn pixel(frame: &[u8], x: usize, y: usize) -> &[u8] {
    &frame[(y * W + x) * 4..]
}

// Compare both bright and dark features. Early rejection is important for gold scenery.
fn matches(frame: &[u8], cx: usize, cy: usize, icon: usize, scale: i32) -> bool {
    let (tile, side, channel, threshold, tolerance) = match icon {
        0 => (&ICONS[..PIN], 28, 1, 151, 25),
        1 => (&ICONS[PIN..2 * PIN], 28, 1, 151, 25),
        2 => (&SHELL[..], 28, 1, 151, 25),
        _ => (&ICONS[2 * PIN..], 40, 0, 120, 30),
    };
    let mut err = 0;
    let mut wrong = 0;
    let mut index = [0; 40];
    for (i, at) in index[..side].iter_mut().enumerate() {
        *at = ((i as i32 - side as i32 / 2) * scale + 50).div_euclid(100);
    }
    // Visit the middle rows first: the pin border alone cannot distinguish the three actions.
    for n in 0..side {
        let j = (n + side / 4) % side;
        let y = (cy as i32 + index[j]) as usize;
        let row = &frame[y * W * 4..][..W * 4];
        for i in 0..side {
            let x = (cx as i32 + index[i]) as usize;
            let value = row[4 * x + channel];
            let expected = tile[j * side + i];
            wrong += usize::from((value < threshold) != (expected < threshold));
            err += usize::from(value.abs_diff(expected));
        }
        if wrong * 100 > side * side * 7 || err > side * side * tolerance {
            return false;
        }
    }
    true
}

fn pins(frame: &[u8]) -> [bool; 3] {
    let mut found = [false; 3];
    // All three glyphs have a dark stroke near (+3,-7). Never test the color outside
    // the pin, which may move over golden scenery or the character itself.
    for y in (95..=575).step_by(3) {
        for x in (285..=995).step_by(3) {
            let stroke = pixel(frame, x + 3, y - 7);
            if !(56..=138).contains(&stroke[1])
                || !(75..=166).contains(&stroke[2])
                || stroke[0] > 103
                || !gold(pixel(frame, x - 15, y))
                || !gold(pixel(frame, x + 14, y))
                || !gold(pixel(frame, x, y - 17))
                || !gold(pixel(frame, x, y + 16))
            {
                continue;
            }
            for scale in [100, 90, 110] {
                for cy in y - 1..=y + 1 {
                    for cx in x - 1..=x + 1 {
                        for (i, hit) in found.iter_mut().enumerate() {
                            if !*hit && matches(frame, cx, cy, i, scale) {
                                *hit = true;
                            }
                        }
                    }
                }
            }
        }
    }
    // Preserve collisions for Edges. Treating a conflict as absence can rearm a held action.
    found
}

fn obstacle(frame: &[u8]) -> bool {
    for cy in 425..501 {
        for cx in 1186..=1243 {
            if pixel(frame, cx, cy - 7)[0] < 150 {
                continue;
            }
            for scale in [100, 90, 110] {
                let radius = (35 * scale + 50) as usize / 100;
                if cx + radius >= W {
                    continue;
                }
                // Check the upper arc only. The key label overlays the bottom of the ring.
                let diag = (25 * scale + 50) as usize / 100;
                let ring = |x, y| {
                    let p = pixel(frame, x, y);
                    gold(p) && p[1] >= 150
                };
                if ring(cx - radius, cy)
                    && ring(cx + radius, cy)
                    && ring(cx, cy - radius)
                    && ring(cx - diag, cy - diag)
                    && ring(cx + diag, cy - diag)
                    && matches(frame, cx, cy, 3, scale)
                {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn detect(frame: &[u8]) -> [bool; 4] {
    if frame.len() != W * H * 4 {
        return [false; 4];
    }
    let [fish, catch, shell] = pins(frame);
    [fish, catch, obstacle(frame), shell]
}
