//! 原始客户区像素。所有几何量相对于检测到的控件，裁剪和窗口偏移不影响落点。
use base64::{engine::general_purpose::STANDARD, Engine};
use std::sync::OnceLock;

struct Frame<'a> {
    pixels: &'a [u8],
    w: usize,
    h: usize,
}

#[derive(Clone, Copy)]
struct Anchor {
    x: f32,
    y: f32,
    scale: f32,
}

impl Anchor {
    fn at(self, dx: f32, dy: f32) -> (i32, i32) {
        (
            (self.x + dx * self.scale).round() as i32,
            (self.y + dy * self.scale).round() as i32,
        )
    }
}

impl Frame<'_> {
    fn green(&self, x: i32, y: i32) -> Option<u8> {
        if x as usize >= self.w || y as usize >= self.h {
            return None;
        }
        Some(self.pixels[(y as usize * self.w + x as usize) * 4 + 1])
    }

    fn sample(&self, a: Anchor, x: f32, y: f32) -> Option<u8> {
        let (x, y) = a.at(x, y);
        self.green(x, y)
    }

    // 每隔两像素取样，红蓝通道无序。只在候选连通域上做全分辨率笔画核对。
    fn candidates(
        &self,
        step: usize,
        mut check: impl FnMut(Anchor) -> Option<(i32, i32)>,
    ) -> Option<(i32, i32)> {
        // 仅主界面图标排除左上区域以外的同图案，实际位置和尺度仍由图形确定。
        let (w, h) = if step == 0 {
            (self.w / 3, self.h / 3)
        } else {
            (self.w, self.h)
        };
        let stride = w.div_ceil(2) + 2;
        let mut map = vec![false; stride * (h.div_ceil(2) + 2)];
        for (y, row) in self
            .pixels
            .chunks_exact(self.w * 4)
            .take(h)
            .step_by(2)
            .enumerate()
        {
            let start = (y + 1) * stride + 1;
            for (dst, p) in map[start..]
                .iter_mut()
                .zip(row[..w * 4].chunks_exact(4).step_by(2))
            {
                let (r, g, b) = (p[0], p[1], p[2]);
                *dst = if step == 0 {
                    (151..220).contains(&g) && r.max(b) > 228 && r.min(b) < 135
                } else {
                    (32..84).contains(&g) && r.max(b) < 108 && r.min(b) < 90
                };
            }
        }
        let mut hit = None;
        let mut stack = Vec::new();
        for i in stride..map.len() - stride {
            if !map[i] {
                continue;
            }
            map[i] = false;
            stack.push(i);
            let (mut l, mut r, mut t, mut b) = (i % stride, i % stride, i / stride, i / stride);
            let mut count = 0;
            while let Some(j) = stack.pop() {
                let (x, y) = (j % stride, j / stride);
                l = l.min(x);
                r = r.max(x);
                t = t.min(y);
                b = b.max(y);
                count += 1;
                for k in [j - 1, j + 1, j - stride, j + stride] {
                    if map[k] {
                        map[k] = false;
                        stack.push(k);
                    }
                }
            }
            if count < 50 {
                continue;
            }
            let width = (r - l + 1) * 2;
            let height = (b - t + 1) * 2;
            let (tw, th) = match step {
                0 => (73., 64.),
                1 => (340., 102.),
                2 | 3 => (138., 92.),
                _ => (422., 102.),
            };
            let scale = width as f32 / tw;
            if !(0.32..=3.2).contains(&scale)
                || (height as f32 / th / scale - 1.).abs() > 0.13
                || count * 10 < (width * height / 4) * 4
            {
                continue;
            }
            let a = Anchor {
                x: (l + r - 2) as f32,
                y: (t + b - 2) as f32,
                scale,
            };
            if let Some(point) = check(a) {
                if hit.is_some() {
                    return None;
                }
                hit = Some(point);
            }
        }
        hit
    }

    // 小屋、屋顶、深色边沿、球身与下部亮弧。忽略轮廓外的动态场景。
    fn home(&self, a: Anchor) -> Option<(i32, i32)> {
        let tests = [
            (-27, -32, 166),
            (-14, -26, 215),
            (-6, -23, 220),
            (-22, -15, 222),
            (-11, -15, 228),
            (16, -17, 203),
            (24, -15, 203),
            (-27, 5, 202),
            (-11, 7, 202),
            (10, -3, 202),
            (22, 0, 202),
            (-17, 23, 177),
            (0, 21, 177),
            (15, 25, 228),
            (0, 34, 230),
            (-10, 34, 230),
            (-39, 7, 96),
            (31, 7, 98),
            (0, 41, 99),
            (-21, -3, 99),
            (2, -15, 99),
        ];
        for dy in -2..=2 {
            for dx in -2..=2 {
                let mut errors = 0;
                for (x, y, g) in tests {
                    if self
                        .sample(a, (x + dx) as f32, (y + dy) as f32)?
                        .abs_diff(g)
                        > 32
                    {
                        errors += 1;
                    }
                    if errors > 2 {
                        break;
                    }
                }
                if errors <= 2 {
                    return Some(a.at(0., 0.));
                }
            }
        }
        None
    }

    // 星空码 / 前往拜访：只保存标签笔画掩码，不包含截图或用户内容。
    fn label(&self, a: Anchor, visit: bool) -> Option<(i32, i32)> {
        const STAR: [u64; 16] = [
            0,
            0xc01800000,
            0x1ffc3ffe7ffc,
            0x180c3ffe7dfc,
            0x1ffc30063198,
            0x1c0c367c3198,
            0x1ffc3e7e7d98,
            0x1dc0780efdfc,
            0x1ffe3ffcedfc,
            0x3ffe1ffc6c0c,
            0x3ffc01806ffc,
            0x1ffc01806dec,
            0x1c07ffe7c3c,
            0x3fff7ffe3c7c,
            0,
            0,
        ];
        const VISIT: [u64; 16] = [
            0,
            0,
            0x73c1c707ffc60c0,
            0x3fff38707ffc77fc,
            0x3ffe73fe18702ffc,
            0x1f862bfe3dfc0300,
            0x1fb61c707cf8e380,
            0x19b6387038f8e3f8,
            0x1fb67bfe19fc63f8,
            0x19b679fcfe706318,
            0x1fb618707ffc7f18,
            0x1986187033fc7e18,
            0x1b9e1bfe30607ef8,
            0x1b9e1bfe60600cf8,
            0x200000,
            0,
        ];
        let (mask, n, w, h) = if visit {
            (&VISIT, 64, 176., 48.)
        } else {
            (&STAR, 48, 130., 46.)
        };
        let (cx, cy) = a.at(34., 0.);
        let radius = (2. * a.scale).ceil() as i32;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let mut errors = 0;
                for (j, row) in mask.iter().enumerate() {
                    let y = cy + dy + (((j as f32 + 0.5) / 16. - 0.5) * h * a.scale).round() as i32;
                    for i in 0..n {
                        let x = cx
                            + dx
                            + (((i as f32 + 0.5) / n as f32 - 0.5) * w * a.scale).round() as i32;
                        let g = self.green(x, y)?;
                        if (g > 145) != ((row >> (n - i - 1)) & 1 == 1) {
                            errors += 1;
                        }
                    }
                    if errors > n * 3 {
                        break;
                    }
                }
                if errors <= n * 3 {
                    return Some((cx, cy));
                }
            }
        }
        None
    }

    fn paste(&self, a: Anchor) -> Option<()> {
        for (dx, dy, expected) in [
            (-46, 0, 48),
            (46, 0, 48),
            (-20, -19, 168),
            (-24, -7, 168),
            (7, 5, 250),
            (13, 18, 250),
            (10, -6, 250),
            (-23, 31, 48),
        ] {
            if self.sample(a, dx as f32, dy as f32)?.abs_diff(expected) > 28 {
                return None;
            }
        }
        Some(())
    }

    // 用输入条左缘校正粘贴图标测宽的误差，避免在约 710 个设计像素的距离上累积偏移。
    fn slots(&self, paste: Anchor, code: Option<&str>) -> Option<(i32, i32)> {
        self.paste(paste)?;
        let (start, y) = paste.at(-840., 0.);
        let end = paste.at(-1100., 0.).0.max(0);
        let edge = (end..start)
            .rev()
            .find(|&x| self.green(x, y).is_some_and(|g| g >= 229))?;
        let scale = (paste.x - edge as f32) / 965.;
        if (scale / paste.scale - 1.).abs() > 0.10 {
            return None;
        }
        let row = Anchor { scale, ..paste };
        for (i, x) in [-710., -637., -564., -491., -403., -330., -257., -184.]
            .into_iter()
            .enumerate()
        {
            let (cx, cy) = row.at(x, 0.);
            for dy in [-30., 30.] {
                if self.sample(row, x, dy)?.abs_diff(205) > 7
                    || self.sample(row, x, dy * 1.8)?.abs_diff(220) > 7
                {
                    return None;
                }
            }
            let mut l = i32::MAX;
            let mut r = i32::MIN;
            let mut t = i32::MAX;
            let mut b = i32::MIN;
            let radius = (26. * scale).round() as i32;
            for y in cy - radius..=cy + radius {
                for x in cx - radius..=cx + radius {
                    if self.green(x, y)? < 143 {
                        l = l.min(x);
                        r = r.max(x);
                        t = t.min(y);
                        b = b.max(y);
                    }
                }
            }
            if let Some(code) = code {
                if l > r || !self.verify(l, t, r - l + 1, b - t + 1, scale, code.as_bytes()[i])? {
                    return None;
                }
            } else if l <= r
                && !(i == 0 && (r - l + 1) as f32 <= 7. * scale && (b - t + 1) as f32 > 38. * scale)
            {
                return None;
            }
        }
        Some(row.at(-710., 0.))
    }

    fn verify(&self, l: i32, t: i32, w: i32, h: i32, s: f32, target: u8) -> Option<bool> {
        if !(28.0..=40.0).contains(&(h as f32 / s)) || w < 2 {
            return None;
        }
        let mut pixels = [0.; 252];
        for (i, p) in pixels.iter_mut().enumerate() {
            let x = l as f32 + ((i % 14) as f32 + 0.5) * w as f32 / 14. - 0.5;
            let y = t as f32 + ((i / 14) as f32 + 0.5) * h as f32 / 18. - 0.5;
            let read = |dx, dy| self.green(x as i32 + dx, y as i32 + dy).map(f32::from);
            let (u, v) = (x.fract(), y.fract());
            *p = 255.
                - ((1. - u) * read(0, 0)? + u * read(1, 0)?) * (1. - v)
                - ((1. - u) * read(0, 1)? + u * read(1, 1)?) * v;
        }
        normalize(&mut pixels)?;
        let (mut wanted, mut other) = (-2f32, -2f32);
        for g in glyphs() {
            let score = pixels.iter().zip(&g.mask).map(|(a, b)| a * b).sum::<f32>()
                - 0.18 * ((w as f32 / h as f32) / g.ratio).ln().abs();
            if g.ch == target {
                wanted = wanted.max(score);
            } else {
                other = other.max(score);
            }
        }
        Some(wanted > 0.69 && wanted - other > 0.035)
    }
}

fn normalize(values: &mut [f32; 252]) -> Option<()> {
    let mean = values.iter().sum::<f32>() / 252.;
    let norm = values
        .iter()
        .map(|v| (v - mean).powi(2))
        .sum::<f32>()
        .sqrt();
    if norm < 1. {
        return None;
    }
    for v in values {
        *v = (*v - mean) / norm;
    }
    Some(())
}

struct Glyph {
    ch: u8,
    ratio: f32,
    mask: [f32; 252],
}
fn glyphs() -> &'static [Glyph] {
    static DATA: OnceLock<Vec<Glyph>> = OnceLock::new();
    DATA.get_or_init(|| {
        #[derive(serde::Deserialize)]
        struct Atlas {
            star: Vec<(String, f32, String)>,
        }
        let Ok(atlas) =
            serde_json::from_str::<Atlas>(include_str!("../../../src/profile-glyphs.json"))
        else {
            return vec![];
        };
        atlas
            .star
            .into_iter()
            .filter_map(|(ch, ratio, data)| {
                let raw = STANDARD.decode(data).ok()?;
                if raw.len() != 126 {
                    return None;
                }
                let mut mask = std::array::from_fn(|i| {
                    ((raw[i / 2] >> if i % 2 == 0 { 4 } else { 0 }) & 15) as f32
                });
                normalize(&mut mask)?;
                Some(Glyph {
                    ch: *ch.as_bytes().first()?,
                    ratio,
                    mask,
                })
            })
            .collect()
    })
}

pub(super) fn locate(
    frame: &[u8],
    w: usize,
    h: usize,
    step: usize,
    code: &str,
) -> Option<(i32, i32)> {
    if w < 16
        || h < 16
        || w > i32::MAX as usize
        || h > i32::MAX as usize
        || w.checked_mul(h)?.checked_mul(4)? != frame.len()
        || step > 4
    {
        return None;
    }
    let f = Frame {
        pixels: frame,
        w,
        h,
    };
    if step == 4
        && (code.len() != 8
            || !code
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
    {
        return None;
    }
    f.candidates(step, |a| match step {
        0 => f.home(a),
        1 => f.label(a, false),
        2 => f.slots(a, None),
        3 => {
            f.slots(a, None)?;
            Some(a.at(0., 0.))
        }
        _ => {
            let point = f.label(a, true)?;
            let (x, y) = a.at(440., -296.);
            f.slots(
                Anchor {
                    x: x as f32,
                    y: y as f32,
                    scale: a.scale,
                },
                Some(code),
            )?;
            Some(point)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_requires_empty_row_and_unambiguous_icon() {
        // 几何绘制一行空槽和重叠纸张，模拟无光标帧。
        let (w, h) = (1120, 180);
        let mut pixels = vec![235; w * h * 4];
        let mut rect = |x: usize, y: usize, width: usize, height: usize, g: u8| {
            for j in y..y + height {
                pixels[(j * w + x) * 4..(j * w + x + width) * 4].fill(g);
            }
        };
        rect(35, 26, 1040, 128, 220);
        for x in [290, 363, 436, 509, 597, 670, 743, 816] {
            rect(x - 34, 48, 68, 84, 205);
        }
        rect(931, 44, 138, 92, 46);
        rect(970, 60, 43, 50, 168);
        rect(986, 74, 44, 48, 250);
        assert_eq!(locate(&pixels, w, h, 2, ""), Some((289, 89)));
        assert_eq!(locate(&pixels, w, h, 3, ""), Some((1000, 89)));
        pixels[(90 * w + 363) * 4 + 1] = 66;
        assert_eq!(locate(&pixels, w, h, 3, ""), None);
        assert_eq!(locate(&pixels[4..], w, h, 2, ""), None);
    }

    #[test]
    fn letter_must_match_and_beat_competing_glyphs() {
        // 单个合成字母，不保存任何实际星空码。
        let g = glyphs().iter().find(|g| g.ch == b'N').unwrap();
        let mut pixels = vec![205; 32 * 40 * 4];
        for (i, v) in g.mask.iter().enumerate() {
            for dy in 0..2 {
                for dx in 0..2 {
                    let index = (2 + i / 14 * 2 + dy) * 32 + 2 + i % 14 * 2 + dx;
                    pixels[index * 4 + 1] = (145. - v * 800.).clamp(65., 205.) as u8;
                }
            }
        }
        let frame = Frame {
            pixels: &pixels,
            w: 32,
            h: 40,
        };
        assert_eq!(frame.verify(2, 2, 28, 36, 1., b'N'), Some(true));
        assert_eq!(frame.verify(2, 2, 28, 36, 1., b'M'), Some(false));
        assert_eq!(frame.verify(2, 2, 28, 12, 1., b'N'), None);
    }
}
