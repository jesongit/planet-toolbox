//! Normalized BGRA frames only. See scripts/cooking_demo.py and scripts/cooking_templates.py.
mod feast;
// Empty lower part of a verified showcase, as in cooking_demo.py.
pub(crate) const FEAST_X: i32 = 600;
pub(crate) const FEAST_Y: i32 = 660;
use std::sync::OnceLock;

const STRIDE: usize = 1280 * 4;
const FRAME: usize = STRIDE * 720;
const QUALITY: f64 = 0.76;
const MATCH: f64 = 0.88;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Start(i32, i32),
    Skip(i32, i32),
    Feast,
    Reward(i32, i32),
    Quality,
    Confirm(i32, i32),
    Missing,
    Conflict,
    Wait,
}

#[derive(Clone, Copy)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}
impl Area {
    fn offset(self) -> usize {
        self.y * STRIDE + self.x * 4
    }
    fn center(self) -> (i32, i32) {
        ((self.x + self.w / 2) as i32, (self.y + self.h / 2) as i32)
    }
}

type Color = [f64; 3];
fn dot(a: Color, b: Color) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn color(pixel: &[u8]) -> Color {
    [pixel[0] as f64, pixel[1] as f64, pixel[2] as f64]
}

#[derive(Clone, Copy, Default)]
struct Moments {
    sum: [i32; 3],
    square: i64,
}
impl Moments {
    #[inline]
    fn add(&mut self, pixel: &[u8]) {
        for (s, &p) in self.sum.iter_mut().zip(pixel) {
            *s += i32::from(p);
            self.square += i64::from(p) * i64::from(p);
        }
    }
    fn mean(self, count: f64) -> Color {
        self.sum.map(|x| x as f64 / count)
    }
    fn energy(self, n: f64) -> f64 {
        let sum = self.sum.map(f64::from);
        self.square as f64 - dot(sum, sum) / n
    }
}

// Four corner indices into a zero-padded integral image of the search region.
#[derive(Clone, Copy)]
struct Rect {
    start: usize,
    width: usize,
    rows: usize,
    count: f64,
}
impl Rect {
    fn new(x: usize, y: usize, w: usize, h: usize, pitch: usize) -> Self {
        Self {
            start: y * pitch + x,
            width: w,
            rows: h * pitch,
            count: (w * h) as f64,
        }
    }
    #[inline(always)]
    fn get(self, table: &[Moments], pos: usize) -> Moments {
        let p = pos + self.start;
        let (a, b, c, d) = (
            table[p],
            table[p + self.width],
            table[p + self.rows],
            table[p + self.rows + self.width],
        );
        Moments {
            sum: [
                d.sum[0] - c.sum[0] - b.sum[0] + a.sum[0],
                d.sum[1] - c.sum[1] - b.sum[1] + a.sum[1],
                d.sum[2] - c.sum[2] - b.sum[2] + a.sum[2],
            ],
            square: d.square - c.square - b.square + a.square,
        }
    }
}
struct Block {
    rect: Rect,
    mean: Color,
}
struct Template {
    roi: Area,
    w: usize,
    h: usize,
    pixels: &'static [u8],
    mean: Color,
    energy: f64,
    blocks: Vec<Block>,
    residual: f64,
}
struct Sample {
    offset: usize,
    bgr: [u8; 3],
    gray: u8,
}
struct Icon {
    samples: Vec<Sample>,
    stats: Moments,
}
struct Templates {
    plain: [Template; 8],
    prompt: Area,
    w: usize,
    h: usize,
    icons: [Icon; 9],
}

// Only reads the trusted, compile-time embedded binary. Alpha masks and all eight
// half-pixel resamplings are taken directly from the Python demo at generation.
struct Reader(&'static [u8]);
impl Reader {
    fn take(&mut self, n: usize) -> &'static [u8] {
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        head
    }
    fn word(&mut self) -> usize {
        let b = self.take(2);
        usize::from(b[0]) + 256 * usize::from(b[1])
    }
    fn header(&mut self) -> (Area, usize, usize) {
        let (x, y) = (self.word(), self.word());
        let roi = Area {
            x,
            y,
            w: self.word() - x,
            h: self.word() - y,
        };
        (roi, self.word(), self.word())
    }
    fn template(&mut self) -> Template {
        let (roi, w, h) = self.header();
        let rects: [[usize; 4]; 24] = std::array::from_fn(|_| std::array::from_fn(|_| self.word()));
        let pixels = self.take(w * h * 3);
        let mut stats = Moments::default();
        for p in pixels.chunks_exact(3) {
            stats.add(p);
        }
        let mean = stats.mean((w * h) as f64);
        let energy = stats.energy((w * h) as f64);
        let mut residual = 0.0;
        let blocks = rects
            .into_iter()
            .map(|[x, y, bw, bh]| {
                let rect = Rect::new(x, y, bw, bh, roi.w + 1);
                let mut part = Moments::default();
                for row in y..y + bh {
                    let i = (row * w + x) * 3;
                    for p in pixels[i..i + bw * 3].chunks_exact(3) {
                        part.add(p);
                    }
                }
                residual += part.energy(rect.count);
                Block {
                    rect,
                    mean: part.mean(rect.count),
                }
            })
            .collect();
        Template {
            roi,
            w,
            h,
            pixels,
            mean,
            energy,
            blocks,
            residual,
        }
    }
    fn icon(&mut self) -> Icon {
        let mut stats = Moments::default();
        let samples = (0..self.word())
            .map(|_| {
                let p = self.take(6);
                stats.add(&p[2..]);
                Sample {
                    offset: p[1] as usize * STRIDE + p[0] as usize * 4,
                    bgr: [p[2], p[3], p[4]],
                    gray: p[5],
                }
            })
            .collect();
        Icon { samples, stats }
    }
}
fn templates() -> &'static Templates {
    static DATA: OnceLock<Templates> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut r = Reader(include_bytes!("vision.bin"));
        assert_eq!(r.take(5), b"COOK1");
        let plain = std::array::from_fn(|_| r.template());
        let (prompt, w, h) = r.header();
        let icons = std::array::from_fn(|_| r.icon());
        assert!(r.0.is_empty());
        Templates {
            plain,
            prompt,
            w,
            h,
            icons,
        }
    })
}

fn integral(frame: &[u8], roi: Area, table: &mut Vec<Moments>) {
    let pitch = roi.w + 1;
    table.resize(pitch * (roi.h + 1), Moments::default());
    table[..pitch].fill(Moments::default());
    for y in 0..roi.h {
        let mut row = Moments::default();
        let i = roi.offset() + y * STRIDE;
        let base = pitch * (y + 1);
        table[base] = row;
        for (x, p) in frame[i..i + roi.w * 4].chunks_exact(4).enumerate() {
            row.add(p);
            let up = table[base + x + 1 - pitch];
            table[base + x + 1] = Moments {
                sum: std::array::from_fn(|j| row.sum[j] + up.sum[j]),
                square: row.square + up.square,
            };
        }
    }
}
impl Template {
    fn rows<'a>(&'a self, frame: &'a [u8], at: Area) -> impl Iterator<Item = (&'a [u8], &'a [u8])> {
        self.pixels
            .chunks_exact(self.w * 3)
            .enumerate()
            .map(move |(y, row)| {
                let i = at.offset() + y * STRIDE;
                (row, &frame[i..i + self.w * 4])
            })
    }
    fn bright(&self, frame: &[u8], at: Area) -> bool {
        let mut error = 0;
        for (r, p) in self.rows(frame, at) {
            for (a, b) in r.chunks_exact(3).zip(p.chunks_exact(4)) {
                for c in 0..3 {
                    error += a[c].abs_diff(b[c]) as usize;
                }
            }
        }
        error < self.w * self.h * 3 * 20
    }
    fn peak(&self, frame: &[u8], table: &[Moments], threshold: f64) -> Option<Area> {
        let pitch = self.roi.w + 1;
        let full = Rect::new(0, 0, self.w, self.h, pitch);
        let mut best = threshold;
        let mut result = None;
        for y in 0..=self.roi.h - self.h {
            for x in 0..=self.roi.w - self.w {
                let pos = y * pitch + x;
                let stats = full.get(table, pos);
                let energy = stats.energy(full.count);
                if energy <= 0.0 {
                    continue;
                }
                let norm = (energy * self.energy).sqrt();
                let centering = dot(stats.sum.map(f64::from), self.mean);
                // Project both patches onto the same disjoint constant-color blocks.
                // Cauchy-Schwarz bounds the remaining dot product without sampling
                // or relaxing the threshold. Every surviving position gets full NCC.
                let mut projected = -centering;
                let mut residual = stats.square as f64;
                for block in &self.blocks {
                    let [b, g, r] = block.rect.get(table, pos).sum;
                    let sums = [b as f64, g as f64, r as f64];
                    projected += dot(sums, block.mean);
                    residual -= dot(sums, sums) / block.rect.count;
                }
                if projected + (self.residual * residual.max(0.0)).sqrt() + 0.01 < best * norm {
                    continue;
                }
                let at = Area {
                    x: self.roi.x + x,
                    y: self.roi.y + y,
                    w: self.w,
                    h: self.h,
                };
                let mut raw = 0u32;
                for (r, p) in self.rows(frame, at) {
                    for (a, b) in r.chunks_exact(3).zip(p.chunks_exact(4)) {
                        for c in 0..3 {
                            raw += u32::from(a[c]) * u32::from(b[c]);
                        }
                    }
                }
                let score = (raw as f64 - centering) / norm;
                if score > best || (score == best && result.is_none()) {
                    best = score;
                    result = Some(at);
                }
            }
        }
        result
    }
}

impl Icon {
    fn score(&self, frame: &[u8], base: usize) -> f64 {
        let mut stats = Moments::default();
        let mut raw = 0u32;
        for s in &self.samples {
            let i = base + s.offset;
            // Keep the three channels explicit: the size-optimized desktop build
            // otherwise emits two inner iterator loops for every masked sample.
            let (b, g, r) = (frame[i] as u32, frame[i + 1] as u32, frame[i + 2] as u32);
            stats.sum[0] += b as i32;
            stats.sum[1] += g as i32;
            stats.sum[2] += r as i32;
            stats.square += (b * b + g * g + r * r) as i64;
            raw += b * s.bgr[0] as u32 + g * s.bgr[1] as u32 + r * s.bgr[2] as u32;
        }
        let n = self.samples.len() as f64;
        let norm = (stats.energy(n) * self.stats.energy(n)).sqrt();
        let score = (raw as f64 - dot(stats.sum.map(f64::from), self.stats.mean(n))) / norm;
        if score.is_finite() && score <= 1.001 {
            score
        } else {
            -1.0
        }
    }
    fn contrast(&self, frame: &[u8], base: usize) -> bool {
        let mut sums = [0u32; 2];
        let mut counts = [0u32; 2];
        for s in &self.samples {
            let k = match s.gray {
                236..=255 => 0,
                0..=189 => 1,
                _ => continue,
            };
            let i = base + s.offset;
            sums[k] += frame[i..i + 3].iter().map(|&v| u32::from(v)).sum::<u32>();
            counts[k] += 3;
        }
        counts[0] > 0
            && counts[1] > 0
            && sums[0] as f64 / counts[0] as f64 - sums[1] as f64 / counts[1] as f64 >= 40.0
    }
    fn pixels_match(&self, frame: &[u8], base: usize) -> bool {
        let mut error = 0.0;
        let mut square = 0.0;
        for s in &self.samples {
            let i = base + s.offset;
            let p = color(&frame[i..]);
            let diff = std::array::from_fn(|j| p[j] - f64::from(s.bgr[j]));
            error += dot(diff, diff);
            square += dot(p, p);
        }
        let normalized = error / (square * self.stats.square as f64).sqrt();
        normalized.is_finite() && normalized <= 0.20
    }
}
impl Templates {
    fn skip(&self, frame: &[u8]) -> Option<Signal> {
        let mut at = Area {
            w: self.w,
            h: self.h,
            ..self.prompt
        };
        let mut best = -1.0;
        let mut icon = &self.icons[0];
        for y in self.prompt.y..=self.prompt.y + self.prompt.h - self.h {
            for x in self.prompt.x..=self.prompt.x + self.prompt.w - self.w {
                let score = icon.score(frame, y * STRIDE + x * 4);
                if score > best {
                    best = score;
                    at.x = x;
                    at.y = y;
                }
            }
        }
        if best < MATCH {
            for variant in &self.icons[1..] {
                let fit = variant.score(frame, at.offset());
                if fit >= MATCH && fit > best && variant.contrast(frame, at.offset()) {
                    best = fit;
                    icon = variant;
                }
            }
        }
        let (x, y) = at.center();
        (best >= MATCH && icon.pixels_match(frame, at.offset())).then_some(Signal::Skip(x, y))
    }
}

impl Signal {
    pub(crate) fn is_skip(self) -> bool {
        matches!(self, Self::Skip(..) | Self::Feast)
    }
}
// Reject idle frames before evaluating the modal/menu templates. A candidate
// must still pass the same conflict checks used by cooking.
pub(crate) fn skip_prompt(frame: &[u8]) -> Option<Signal> {
    if frame.len() != FRAME {
        return None;
    }
    let t = templates();
    // The triangular head and the separated vertical bar both have a bright
    // core. Check their geometry cheaply before scanning every masked pixel.
    // This filter can only veto a frame, never authorize a click.
    let potential = (t.prompt.y..=t.prompt.y + t.prompt.h - t.h).any(|y| {
        (t.prompt.x..=t.prompt.x + t.prompt.w - t.w).any(|x| {
            let green = |dx: usize, dy: usize| frame[(y + dy) * STRIDE + (x + dx) * 4 + 1];
            green(6, 10) >= 180
                && green(17, 10) >= 180
                && [6, 10, 14].into_iter().all(|dy| {
                    let bar = green(17, dy);
                    bar >= 160
                        && bar.saturating_sub(green(15, dy).max(green(20, dy))) >= 12
                        && green(6, dy).saturating_sub(green(2, dy)) >= 12
                })
        })
    });
    let feast = feast::visible(frame);
    if !potential && !feast {
        return None;
    }
    let skip = t.skip(frame);
    if skip.is_none() && !feast {
        return None;
    }
    Some(detect_with_skip(frame, skip))
}

/// Input is tightly packed 1280×720 BGRA. No alpha, resizing, session state or input handling.
pub fn detect(frame: &[u8]) -> Signal {
    if frame.len() != FRAME {
        return Signal::Wait;
    }
    detect_with_skip(frame, templates().skip(frame))
}
fn detect_with_skip(frame: &[u8], skip: Option<Signal>) -> Signal {
    let t = templates();
    let [title, cancel, missing, explore, reward, proceed, start, hq] = &t.plain;
    let mut table = Vec::new();
    integral(frame, title.roi, &mut table);
    let heading = title.peak(frame, &table, QUALITY);
    integral(frame, cancel.roi, &mut table);
    let negative = cancel.peak(frame, &table, QUALITY);
    if heading.is_some() || negative.is_some() {
        // MaaPetit v0.2.6-beta.3 HQ_CONFIRM_BUTTON_DX in the normalized 1280x720 UI.
        // No fallback coordinates: require both modal anchors and visible button text.
        let (Some(a), Some(b)) = (heading, negative) else {
            return Signal::Quality;
        };
        let (tx, ty) = a.center();
        let (cx, cy) = b.center();
        if (tx - 640).abs() > 20
            || (ty - 149).abs() > 18
            || (cx - 531).abs() > 24
            || (cy - 588).abs() > 18
        {
            return Signal::Quality;
        }
        let x = cx + 224;
        let mut low = 0;
        let mut high = 0;
        for row in cy - 11..=cy + 11 {
            for col in x - 22..=x + 38 {
                let pos = row as usize * STRIDE + col as usize * 4;
                let brightness =
                    (frame[pos] as u16 + frame[pos + 1] as u16 * 2 + frame[pos + 2] as u16) / 4;
                if brightness < 125 {
                    low += 1
                } else if brightness > 165 {
                    high += 1
                }
            }
        }
        if low < 50 || high < 50 {
            return Signal::Quality;
        }
        // In the actual popup the right-hand button has a tick, followed by
        // four separated glyphs (开始烹饪). A single bright patch is insufficient.
        for (left, right) in [(-88, -64), (-24, -4), (-4, 16), (16, 36), (36, 56)] {
            let mut dark = 0;
            let mut light = 0;
            for row in cy - 10..=cy + 10 {
                for col in x + left..x + right {
                    let pos = row as usize * STRIDE + col as usize * 4;
                    let brightness =
                        (frame[pos] as u16 + frame[pos + 1] as u16 * 2 + frame[pos + 2] as u16) / 4;
                    if brightness < 125 {
                        dark += 1
                    } else if brightness > 165 {
                        light += 1
                    }
                }
            }
            if light < 35 || dark < 35 {
                return Signal::Quality;
            }
        }
        integral(frame, missing.roi, &mut table);
        if missing.peak(frame, &table, MATCH).is_some()
            || explore.peak(frame, &table, MATCH).is_some()
            || [start, hq].iter().any(|b| {
                b.peak(frame, &table, MATCH)
                    .is_some_and(|at| b.bright(frame, at))
            })
            || skip.is_some()
            || feast::visible(frame)
        {
            return Signal::Conflict;
        }
        integral(frame, reward.roi, &mut table);
        if reward.peak(frame, &table, MATCH).is_some() {
            return Signal::Conflict;
        }
        return Signal::Confirm(x, cy);
    }
    integral(frame, missing.roi, &mut table);
    if missing.peak(frame, &table, MATCH).is_some() || explore.peak(frame, &table, MATCH).is_some()
    {
        return Signal::Missing;
    }
    let mut result = Signal::Wait;
    for button in [start, hq] {
        if let Some(at) = button.peak(frame, &table, MATCH) {
            if button.bright(frame, at) {
                let (x, y) = at.center();
                result = Signal::Start(x, y);
                break;
            }
        }
    }
    if let Some(skip) = skip {
        if result != Signal::Wait {
            return Signal::Conflict;
        }
        result = skip;
    }
    if feast::visible(frame) {
        if result != Signal::Wait {
            return Signal::Conflict;
        }
        result = Signal::Feast;
    }
    if result.is_skip() {
        integral(frame, proceed.roi, &mut table);
        if proceed.peak(frame, &table, MATCH).is_some() {
            return Signal::Conflict;
        }
    }
    integral(frame, reward.roi, &mut table);
    if reward.peak(frame, &table, MATCH).is_some() {
        // A partial transition to rewards already invalidates a lingering start/skip.
        if result != Signal::Wait {
            return Signal::Conflict;
        }
        integral(frame, proceed.roi, &mut table);
        if let Some(at) = proceed.peak(frame, &table, MATCH) {
            let (x, y) = at.center();
            result = Signal::Reward(x, y);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{Signal::*, *};

    fn scene(keys: &[usize], background: u8) -> Vec<u8> {
        let t = templates();
        let mut frame = vec![background; FRAME];
        for &key in keys {
            if key == 8 {
                for s in &t.icons[0].samples {
                    let i = 39 * STRIDE + 1207 * 4 + s.offset;
                    frame[i..i + 3].copy_from_slice(&s.bgr);
                }
            } else {
                let a = &t.plain[key];
                let x = a.roi.x + (a.roi.w - a.w) / 2;
                let y = a.roi.y + (a.roi.h - a.h) / 2;
                for (j, p) in a.pixels.chunks_exact(3).enumerate() {
                    let i = (y + j / a.w) * STRIDE + (x + j % a.w) * 4;
                    frame[i..i + 3].copy_from_slice(p);
                }
            }
        }
        frame
    }
    // Synthetic shapes only. The same checkered strokes are rendered at two
    // sizes so no reference screenshot or dish-specific template is needed.
    fn showcase(keys: &[usize], matching: bool) -> Vec<u8> {
        let mut frame = scene(keys, 35);
        let mut paint = |x: usize, y: usize, w: usize, h: usize, bgr: [u8; 3]| {
            for row in y..y + h {
                for col in x..x + w {
                    let i = row * STRIDE + col * 4;
                    frame[i..i + 3].copy_from_slice(&bgr);
                }
            }
        };
        let white = [210, 245, 255];
        let yellow = [60, 195, 245];
        for (x, y, w, h) in [
            (48, 34, 15, 12),
            (58, 48, 8, 18),
            (274, 34, 12, 13),
            (267, 49, 7, 18),
            (239, 37, 4, 14),
            (239, 57, 4, 4),
            (43, 84, 345, 5),
        ] {
            paint(x, y, w, h, white);
        }
        for i in 0..3 {
            paint(93 + 29 * i, 37, 10, 22, white);
            paint(177 + 25 * i, 605, 9, 18, white);
        }
        for (x, y, w, h) in [(176, 35, 57, 27), (123, 603, 49, 23)] {
            for row in 0..8 {
                for col in 0..16 {
                    if (row + col) % 2 == 0 && (matching || y == 35)
                        || (!matching && y == 603 && row < 4)
                    {
                        paint(
                            x + col * w / 16,
                            y + row * h / 8,
                            (col + 1) * w / 16 - col * w / 16,
                            (row + 1) * h / 8 - row * h / 8,
                            white,
                        );
                    }
                }
            }
        }
        paint(44, 124, 173, 8, yellow);
        paint(50, 619, 50, 50, yellow);
        paint(590, 655, 16, 8, [50; 3]);
        frame
    }
    #[test]
    fn showcase_needs_matching_titles_clear_landing_and_no_other_controls() {
        assert_eq!(detect(&showcase(&[], true)), Feast);
        assert_eq!(detect(&showcase(&[], false)), Wait);
        for (x, y, w, h) in [
            (40, 26, 32, 44),
            (260, 26, 32, 44),
            (90, 35, 30, 27),
            (43, 80, 300, 25),
            (43, 120, 200, 32),
            (40, 609, 72, 70),
            (124, 602, 120, 25),
            (580, 650, 40, 20),
        ] {
            let mut frame = showcase(&[], true);
            for row in y..y + h {
                frame[row * STRIDE + x * 4..row * STRIDE + (x + w) * 4].fill(35);
            }
            assert_eq!(detect(&frame), Wait, "{x},{y}");
        }
        for (key, expected) in [
            (0, Quality),
            (1, Quality),
            (2, Missing),
            (3, Missing),
            (4, Conflict),
            (5, Wait), // Continue alone obscures the showcase landing.
            (6, Conflict),
            (7, Conflict),
            (8, Conflict),
        ] {
            assert_eq!(detect(&showcase(&[key], true)), expected, "{key}");
        }
    }
    #[test]
    fn confirm_requires_both_anchors_and_visible_label() {
        let mark = |frame: &mut [u8], x: usize| {
            for row in 582..592 {
                for col in x..x + 10 {
                    let i = row * STRIDE + col * 4;
                    frame[i..i + 3].fill(230);
                }
            }
        };
        let mut frame = scene(&[0, 1], 35);
        assert_eq!(detect(&frame), Quality);
        for x in [724, 744, 764, 784] {
            mark(&mut frame, x)
        }
        assert_eq!(detect(&frame), Quality);
        mark(&mut frame, 664);
        assert_eq!(detect(&frame), Confirm(744, 587));
        frame[100 * STRIDE..200 * STRIDE].fill(35);
        assert_eq!(detect(&frame), Quality);
        for extra in [2, 3, 6, 8] {
            let mut mixed = scene(&[0, 1, extra], 35);
            for x in [664, 724, 744, 764, 784] {
                mark(&mut mixed, x)
            }
            assert_eq!(detect(&mixed), Conflict);
        }
    }
    #[test]
    fn guards_take_priority_over_actions() {
        for (keys, expected) in [
            (&[0, 6, 8][..], Quality),
            (&[1], Quality),
            (&[1, 2], Quality),
            (&[2, 8], Missing),
            (&[3], Missing),
            (&[6, 8], Conflict),
            (&[4, 6], Conflict),
            (&[4, 8], Conflict),
            (&[4, 5, 6], Conflict),
            (&[4, 5, 8], Conflict),
        ] {
            assert_eq!(detect(&scene(keys, 35)), expected, "{keys:?}");
        }
    }
    #[test]
    fn start_and_reward() {
        assert_eq!(detect(&[]), Wait);
        for key in [6, 7] {
            let mut frame = scene(&[key], 35);
            assert_eq!(detect(&frame), Start(1145, 667));
            for v in &mut frame {
                *v /= 2;
            }
            assert_eq!(detect(&frame), Wait);
        }
        assert_eq!(detect(&scene(&[4], 35)), Wait);
        assert_eq!(detect(&scene(&[5], 35)), Wait);
        assert_eq!(detect(&scene(&[4, 5], 35)), Reward(640, 652));
    }
    #[test]
    fn standalone_skip_requires_a_real_target_and_all_conflict_regions() {
        use crate::realtime::scaler::{Area, Scaler};
        let mut sampled = vec![0; FRAME];
        let plan = Scaler::assists(1280, 720, false, false, true);
        for (keys, expected) in [
            (&[8][..], Some(Skip(1218, 49))),
            (&[8, 6], Some(Conflict)),
            (&[8, 0], Some(Quality)),
            (&[8, 2], Some(Missing)),
            (&[8, 4], Some(Conflict)),
            (&[8, 5], Some(Conflict)),
            (&[6], None),
            (&[4, 5], None),
            (&[], None),
        ] {
            plan.render(&scene(keys, 35), Area(0, 0, 1280, 720), &mut sampled);
            assert_eq!(skip_prompt(&sampled), expected, "{keys:?}");
        }
        plan.render(&showcase(&[], true), Area(0, 0, 1280, 720), &mut sampled);
        assert_eq!(skip_prompt(&sampled), Some(Feast));
        assert_eq!(skip_prompt(&[]), None);
        let disabled = Scaler::assists(1280, 720, false, false, false);
        assert_eq!(disabled.crop, Area(269, 78, 1280, 592));
    }
    #[test]
    fn masked_skip_and_pixel_guard() {
        for bg in [30, 100, 180] {
            let mut frame = scene(&[8], bg);
            for (i, a) in frame[3..].iter_mut().step_by(4).enumerate() {
                *a = i as u8;
            }
            assert_eq!(detect(&frame), Skip(1218, 49));
            assert_eq!(detect(&scene(&[], bg)), Wait);
            for p in frame.iter_mut() {
                *p /= 2;
            }
            assert_eq!(detect(&frame), Wait);
        }
    }
    #[test]
    fn half_pixel_refinement_only_at_original_peak() {
        let mut frame = scene(&[8], 120);
        for row in frame.chunks_exact_mut(STRIDE) {
            for i in (1201 * 4..STRIDE).rev() {
                row[i] = ((row[i] as u16 + row[i - 4] as u16 + 1) / 2) as u8;
            }
        }
        assert!(templates().icons[0].score(&frame, 39 * STRIDE + 1208 * 4) < MATCH);
        assert_eq!(detect(&frame), Skip(1219, 49));
        assert_eq!(skip_prompt(&frame), Some(Skip(1219, 49)));
    }
    #[test]
    #[ignore = "local BGRA stream only: pipe normalized frames, never store them"]
    fn replay_stdin() {
        use std::io::Read;
        let mut input = std::io::stdin().lock();
        let mut frame = vec![0; FRAME];
        while input.read_exact(&mut frame).is_ok() {
            let now = std::time::Instant::now();
            let signal = detect(&frame);
            println!("FRAME {signal:?} {:?}", now.elapsed());
        }
    }
}
