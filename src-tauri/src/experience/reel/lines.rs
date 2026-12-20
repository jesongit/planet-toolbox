//! Find thin runs on sparse rows and columns. Pair runs across a fixed span,
//! then verify the whole segment, including both flanks, at full resolution.
use super::Signal;

// Near landing, only a few dozen pixels may separate the splash and the rod.
// Require both a cluster of foam above and a warm shaft below the segment.
fn near_rod(image: &[u8], x: i32, y: i32, fx: i32, fy: i32) -> bool {
    let (fx, fy) = (fx as usize, fy as usize);
    if super::bright(image, fx - 36..fx + 37, fy - 46..fy + 1) < 110 {
        return false;
    }
    let warm = |x, y| {
        let p = pixel(image, (y * 1280i32 + x) as usize);
        !matches::<false>(p)
            && p[2] > 130
            && p[2].saturating_sub(p[1]) >= 12
            && p[1].saturating_sub(p[0]) >= 24
    };
    (-4..=4).any(|slope| {
        (2..=26)
            .filter(|&n| {
                let cx = x + slope * n / 2;
                (-3..=3).any(|d| warm(cx + d, y + n))
            })
            .count()
            >= 10
    })
}

#[derive(Default)]
pub(super) struct Detector {
    background: Vec<u8>,
    first: Vec<i32>,
    second: Vec<i32>,
}
const WIDTH: usize = 1280;
const SHALLOW_SPAN: i32 = 256;
fn pixel(image: &[u8], index: usize) -> &[u8] {
    &image[index * 4..][..3]
}
fn excess(p: &[u8]) -> i16 {
    p[2] as i16 - p[0].max(p[1]) as i16
}
fn matches<const RED: bool>(p: &[u8]) -> bool {
    let (b, g, r) = (p[0], p[1], p[2]);
    if RED {
        r >= 155
            && r.saturating_sub(g) >= 44
            && (excess(p) >= 32 && b.saturating_add(32) >= g
                || b > g.saturating_add(32) && r >= b.saturating_sub(12))
    } else {
        b >= 134 && g >= 174 && r >= 174
    }
}
impl Detector {
    pub(super) fn background(&mut self, image: &[u8]) {
        self.background.resize(WIDTH * 580, 0);
        for y in 100..580 {
            for x in 80..1200 {
                let i = y * WIDTH + x;
                if matches::<true>(pixel(image, i)) {
                    self.background[i] = self.background[i].saturating_add(1);
                }
            }
        }
    }
    pub(super) fn color(&mut self, image: &[u8]) -> Signal {
        // A shallow line may only show the required vertical displacement
        // over a much longer span. Keep the same geometry and flank checks.
        if self.find::<true, 48>(image)
            || self.find::<true, 160>(image)
            || self.find::<true, 22>(image)
        {
            Signal::Red
        } else if self.find::<false, 48>(image)
            || self.find::<false, 160>(image)
            || self.find::<false, 22>(image)
        {
            Signal::White
        } else {
            self.long_line(image).unwrap_or(Signal::Unknown)
        }
    }
    // At sunset the water itself passes the wood test. Require an unbroken
    // long filament with independent contrast against both banks of samples.
    fn long_line(&self, image: &[u8]) -> Option<Signal> {
        const SPAN: i32 = 224;
        let at = |x: i32, y: i32| pixel(image, (y * 1280 + x) as usize);
        let hue = |p: &[u8]| {
            if matches::<false>(p) && p[0] >= 165 && p[1] >= 190 {
                Some(Signal::White)
            } else if p[2] >= 210 && p[1] >= 140 && p[1].saturating_sub(p[0]) >= 80 {
                Some(Signal::Yellow)
            } else {
                None
            }
        };
        for x in (248..824).step_by(24) {
            let strong = |y: i32| {
                let p = at(x, y);
                let color = hue(p)?;
                let contrast = |q: &[u8]| {
                    p[1].saturating_sub(q[1]) >= 50
                        && (color == Signal::Yellow || p[0].saturating_sub(q[0]) >= 55)
                };
                (contrast(at(x, y - 5)) && contrast(at(x, y + 5))).then_some(color)
            };
            for y in 205..460 {
                let Some(color) = strong(y) else { continue };
                for end in (y - 125).max(155)..=(y + 125).min(470) {
                    if (end - y).abs() < 5 || hue(at(x + SPAN, end)) != Some(color) {
                        continue;
                    }
                    let mut hits = 0;
                    let mut gap = 0;
                    for n in 0..=56 {
                        let u = x + 4 * n;
                        let v = y + ((end - y) * n + 28).div_euclid(56);
                        let l = at(u, v - 5);
                        let r = at(u, v + 5);
                        if (-1..=1).any(|d| {
                            let p = at(u, v + d);
                            hue(p) == Some(color)
                                && p[1].saturating_sub(l[1].max(r[1])) >= 50
                                && (color == Signal::Yellow
                                    || p[0].saturating_sub(l[0].max(r[0])) >= 55)
                        }) {
                            hits += 1;
                            gap = 0;
                        } else {
                            gap += 1;
                            if gap > 3 {
                                break;
                            }
                        }
                    }
                    if hits >= 50 && gap <= 3 {
                        return Some(color);
                    }
                }
            }
        }
        None
    }
    // A distant fish can pull almost horizontally with no landing splash.
    // Only use this path with a visible winding wheel. Require a long, sloped
    // filament and independently verify both halves against the background.
    pub(super) fn long_shallow_red(&mut self, image: &[u8]) -> bool {
        self.find::<true, SHALLOW_SPAN>(image)
    }
    fn find<const RED: bool, const SPAN: i32>(&mut self, image: &[u8]) -> bool {
        let short = SPAN < 48;
        let shallow = RED && SPAN == SHALLOW_SPAN;
        let (left, top, right, bottom) = if shallow {
            // The segment must cross the central band, clear of the HUD.
            (328, 225, 960, 521)
        } else if short {
            (410, 150, 870, 545)
        } else if RED {
            (80, 100, 1200, 580)
        } else {
            (175, 105, 1105, 560)
        };
        for vertical in [true, false] {
            if vertical && SPAN > 48 {
                continue;
            }
            let (a, b, c, d) = if vertical {
                (top, bottom, left, right)
            } else {
                (left, right, top, bottom)
            };
            let xy = |u, v| if vertical { (v, u) } else { (u, v) };
            for u in (a..b - SPAN).step_by(if short { 3 } else { 8 }) {
                let scan = |row, runs: &mut Vec<i32>| {
                    runs.clear();
                    let mut start = c;
                    for v in c..d {
                        let (x, y) = xy(row, v);
                        if matches::<RED>(pixel(image, (y * 1280 + x) as usize)) {
                            continue;
                        }
                        if (1..=8).contains(&(v - start)) {
                            runs.push((start + v - 1) / 2);
                        }
                        start = v + 1;
                    }
                };
                scan(u, &mut self.first);
                if self.first.is_empty() {
                    continue;
                }
                scan(u + SPAN, &mut self.second);
                for &center in &self.second {
                    let first = self.first.partition_point(|&n| n < center - SPAN);
                    for &n in &self.first[first..] {
                        if n > center + SPAN {
                            break;
                        }
                        let (x, y) = xy(u, n);
                        let (xx, yy) = xy(u + SPAN, center);
                        let (tip_x, tip_y, fish_x, fish_y) = if yy > y {
                            (xx, yy, x, y)
                        } else {
                            (x, y, xx, yy)
                        };
                        let rise = tip_y - fish_y;
                        if shallow {
                            if (5..=24).contains(&rise)
                                && self.verify::<true>(image, x, y, SPAN, yy - y)
                            {
                                let mid = (y + yy) / 2;
                                if self.verify::<true>(image, x, y, SPAN / 2, mid - y)
                                    && self.verify::<true>(
                                        image,
                                        x + SPAN / 2,
                                        mid,
                                        SPAN / 2,
                                        yy - mid,
                                    )
                                {
                                    return true;
                                }
                            }
                            continue;
                        }
                        if rise < 3
                            || !(461..820).contains(&tip_x)
                            || !(226..545).contains(&tip_y)
                            || !self.verify::<RED>(image, x, y, xx - x, yy - y)
                        {
                            continue;
                        }
                        if short {
                            if rise > 12 && near_rod(image, tip_x, tip_y, fish_x, fish_y) {
                                return true;
                            }
                        } else if rise > 12 {
                            return true;
                        } else {
                            // During the landing splash the bent rod can be almost level
                            // with the fish. Require foam in the direction of the line.
                            let fx = fish_x as usize;
                            let fy = fish_y as usize;
                            let water = if fish_x > tip_x {
                                fx..fx + 90
                            } else {
                                fx - 90..fx
                            };
                            // Exclude the adjacent bank or path touching the segment.
                            let foam_rows = (fy - 75..fy - 15)
                                .filter(|&row| {
                                    super::bright(image, water.clone(), row..row + 1) >= 12
                                })
                                .count();
                            if foam_rows >= 30 {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        false
    }
    fn verify<const RED: bool>(&self, image: &[u8], x: i32, y: i32, dx: i32, dy: i32) -> bool {
        let length = (dx as f32).hypot(dy as f32);
        let offset = |n: f32| {
            (dx as f32 * n / length).round() as i32 * 1280 - (dy as f32 * n / length).round() as i32
        };
        let (near, far) = (offset(1.), offset(5.));
        let (mut missing, mut thin, mut gap, mut old) = (0, 0, 0, 0);
        for k in 0..48 {
            let i = (y + (dy * k + 23).div_euclid(47)) * 1280 + x + (dx * k + 23).div_euclid(47);
            let p = |off| pixel(image, (i + off) as usize);
            let Some(core) = [0, near, -near]
                .into_iter()
                .find(|&off| matches::<RED>(p(off)))
            else {
                missing += 1;
                gap += 1;
                if missing > 9 || gap > 5 {
                    return false;
                }
                continue;
            };
            gap = 0;
            let (l, r) = (p(-far), p(far));
            if matches::<RED>(l) || matches::<RED>(r) {
                continue;
            }
            if !RED {
                // Specular highlights on the stowed rod can be thin and pale,
                // but do not stand out against both flanks like the line.
                let light = |q: &[u8]| q[0] as u16 + q[1] as u16 + q[2] as u16;
                let peak = light(p(0)).max(light(p(near))).max(light(p(-near)));
                let wood =
                    |q: &[u8]| q[2].saturating_sub(q[1]) >= 38 && q[1].saturating_sub(q[0]) >= 20;
                if peak < light(l).max(light(r)) + 100 || wood(l) || wood(r) {
                    continue;
                }
            } else {
                let strength = |q: &[u8]| excess(q).max((q[2] as i16 - q[1] as i16) / 2);
                if strength(p(core)) < strength(l).max(strength(r)) + 22 {
                    continue;
                }
                if self
                    .background
                    .get((i + core) as usize)
                    .is_some_and(|&n| n >= 2)
                {
                    old += 1;
                }
            }
            thin += 1;
        }
        thin >= 32 && old * 2 < thin
    }
}
