//! 原始客户区像素。所有几何量相对于检测到的控件，裁剪和窗口偏移不影响落点。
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
        mut check: impl FnMut(Anchor, bool) -> Option<(i32, i32)>,
    ) -> Option<(i32, i32)> {
        // 仅主界面图标排除左上区域以外的同图案，实际位置和尺度仍由图形确定。
        let (w, h) = if step == 0 {
            (self.w / 3, self.h / 3)
        } else {
            (self.w, self.h)
        };
        let stride = w.div_ceil(2) + 2;
        let mut map = vec![0u8; stride * (h.div_ceil(2) + 2)];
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
                    // 联机时球身可能变绿。分色连通，避免把屋顶或背景并入球身。
                    let (hi, lo) = (r.max(b), r.min(b));
                    if (151..220).contains(&g) && hi > 228 && lo < 135 {
                        1
                    } else if (185..230).contains(&g)
                        && (163..215).contains(&hi)
                        && (8..38).contains(&g.saturating_sub(hi))
                        && lo < 135
                    {
                        2
                    } else {
                        0
                    }
                } else {
                    u8::from((32..84).contains(&g) && r.max(b) < 108 && r.min(b) < 90)
                };
            }
        }
        let mut hit = None;
        let mut stack = Vec::new();
        for i in stride..map.len() - stride {
            let color = map[i];
            if color == 0 {
                continue;
            }
            map[i] = 0;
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
                    if map[k] == color {
                        map[k] = 0;
                        stack.push(k);
                    }
                }
            }
            if count < 50 {
                continue;
            }
            let width = (r - l + 1) * 2;
            let height = (b - t + 1) * 2;
            // 访客面板的「始终关闭」气泡会和按钮连成一块。仅用下方
            // 102 像素高的按钮定位文字，另核对上方气泡两侧的收窄轮廓。
            let bubble = step == 1 && (height as f32 * 340. / width as f32 - 165.).abs() <= 10.;
            let (tw, th) = match step {
                0 => (73., 64.),
                1 if bubble => (340., 165.),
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
            let mut a = Anchor {
                x: (l + r - 2) as f32,
                y: (t + b - 2) as f32,
                scale,
            };
            if bubble {
                a.y = (b - 1) as f32 * 2. + 1. - 51. * scale;
                if ![-1., 1.].into_iter().all(|side| {
                    self.sample(a, side * 140., -80.).is_some_and(|g| g > 200)
                        && self
                            .sample(a, side * 90., -80.)
                            .is_some_and(|g| (32..84).contains(&g))
                        && self
                            .sample(a, side * 140., 0.)
                            .is_some_and(|g| (32..84).contains(&g))
                }) {
                    continue;
                }
            }
            if let Some(point) = check(a, color == 2) {
                if hit.is_some() {
                    return None;
                }
                hit = Some(point);
            }
        }
        hit
    }

    // 小屋、屋顶、深色边沿、球身与下部亮弧。忽略轮廓外的动态场景。
    fn home(&self, a: Anchor, green: bool) -> Option<(i32, i32)> {
        let plain = [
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
            (-39, 7, 96),
            (31, 7, 98),
            (-21, -3, 99),
            (2, -15, 99),
            (0, 21, 177),
            (15, 25, 228),
            (0, 34, 230),
            (-10, 34, 230),
            (0, 41, 99),
        ];
        // 人数标记挡住亮弧时，核对小人头部、肩膀和深色描边，避开可变数字。
        let badge = [
            (-27, -46, 169),
            (-18, -25, 225),
            (-28, -20, 224),
            (-14, -18, 230),
            (-7, -30, 230),
            (15, -15, 211),
            (23, -13, 211),
            (-26, 7, 210),
            (-11, 7, 210),
            (10, -3, 210),
            (22, 0, 210),
            (-17, 23, 189),
            (-39, 7, 110),
            (31, 7, 110),
            (-22, -5, 110),
            (-1, -16, 110),
            (8, 15, 110),
            (8, 22, 250),
            (8, 35, 250),
            (1, 38, 250),
            (15, 38, 250),
            (8, 45, 110),
            (-5, 38, 110),
            (21, 38, 110),
            (17, 23, 110),
            (-1, 23, 110),
        ];
        // 小窗口压缩后绿色边缘易丢失，按客户区比例复核完整人数图案。
        // 在原图像素上校正中心，避免半尺寸时偏移取整丢掉一列。
        let ui_scale = self.h as f32 / 1440.;
        let small_badge = green && ui_scale <= 0.6 && (73. * (a.scale - ui_scale)).abs() <= 6.;
        let matches = |at: Anchor, points: &[(i32, i32, u8)]| {
            points
                .iter()
                .filter(|&&(x, y, g)| {
                    self.sample(at, x as f32, y as f32)
                        .is_none_or(|v| v.abs_diff(g) > 32)
                })
                .take(3)
                .count()
                <= 2
        };
        for dy in -2..=2 {
            for dx in -2..=2 {
                let shifted = |scale, unit: f32| Anchor {
                    x: a.x + dx as f32 * unit,
                    y: a.y + dy as f32 * unit,
                    scale,
                };
                // 二像素采样和压缩会使小图标的测宽偏差一至两列。
                if (!green && matches(shifted(a.scale, a.scale), &plain))
                    || (small_badge && matches(shifted(ui_scale, 1.), &badge))
                    || [0., 2., -2., 4.].iter().any(|delta| {
                        let scale = a.scale + delta / 73.;
                        matches(shifted(scale, scale), &badge)
                    })
                {
                    return Some(a.at(0., 0.));
                }
            }
        }
        None
    }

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

    // 星空码 / 前往拜访：只保存标签笔画掩码，不包含截图或用户内容。
    fn label(&self, a: Anchor, visit: bool) -> Option<(i32, i32)> {
        let (mask, n, w, h) = if visit {
            (&Self::VISIT, 64, 176., 48.)
        } else {
            (&Self::STAR, 48, 130., 46.)
        };
        let (cx, cy) = a.at(34., 0.);
        let radius = (2. * a.scale).ceil() as i32;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let mut errors = 0;
                let mut ink = [0; 3];
                for (j, row) in mask.iter().enumerate() {
                    let y = cy + dy + (((j as f32 + 0.5) / 16. - 0.5) * h * a.scale).round() as i32;
                    for i in 0..n {
                        let x = cx
                            + dx
                            + (((i as f32 + 0.5) / n as f32 - 0.5) * w * a.scale).round() as i32;
                        let g = self.green(x, y)?;
                        if !visit && g > 145 {
                            ink[i / 16] += 1;
                        }
                        if (g > 145) != ((row >> (n - i - 1)) & 1 == 1) {
                            errors += 1;
                        }
                    }
                    if errors > n * 3 {
                        break;
                    }
                }
                // An empty or fully covered character cannot borrow the
                // remaining two characters' agreement with the template.
                if errors <= n * 3 && (visit || ink.into_iter().all(|v| (40..=200).contains(&v))) {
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
    fn empty_slots(&self, paste: Anchor) -> Option<(i32, i32)> {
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
            if l <= r
                && !(i == 0 && (r - l + 1) as f32 <= 7. * scale && (b - t + 1) as f32 > 38. * scale)
            {
                return None;
            }
        }
        Some(row.at(-710., 0.))
    }
}

pub(super) fn locate(frame: &[u8], w: usize, h: usize, step: usize) -> Option<(i32, i32)> {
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
    f.candidates(step, |a, green| match step {
        0 => f.home(a, green),
        1 => f.label(a, false),
        2 => f.empty_slots(a),
        3 => {
            f.empty_slots(a)?;
            Some(a.at(0., 0.))
        }
        // 粘贴后的新画面只定位可用的「前往拜访」，不读取输入内容。
        _ => f.label(a, true),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_with_party_count_requires_a_unique_icon_and_person_outline() {
        let (w, h) = (900, 480);
        let mut pixels = vec![0; w * h * 4];
        // 合成球身、屋顶和人数小人，数字区可变。
        let draw = |pixels: &mut [u8], cx: usize, body: [u8; 4]| {
            let mut rect = |x: usize, y: usize, width, height, color: [u8; 4]| {
                for j in y..y + height {
                    for i in x..x + width {
                        let k = (j * w + cx + i - 50) * 4;
                        pixels[k..k + 4].copy_from_slice(&color);
                    }
                }
            };
            rect(7, 20, 78, 76, [110; 4]);
            rect(14, 28, 74, 64, body);
            rect(78, 61, 6, 11, [110; 4]);
            rect(20, 10, 8, 10, [169; 4]);
            rect(19, 26, 28, 20, [225; 4]);
            rect(25, 52, 7, 7, [110; 4]);
            rect(47, 40, 6, 8, [110; 4]);
            rect(42, 72, 33, 36, [110; 4]);
            rect(53, 78, 11, 11, [250; 4]);
            rect(48, 92, 21, 10, [250; 4]);
        };
        draw(&mut pixels, 90, [198, 218, 107, 255]);
        assert_eq!(locate(&pixels, w, h, 0), Some((90, 59)));
        draw(&mut pixels, 220, [79, 202, 250, 255]);
        assert_eq!(locate(&pixels, w, h, 0), None);
        for row in pixels.chunks_exact_mut(w * 4).skip(72).take(36) {
            row[80 * 4..115 * 4].fill(0);
        }
        assert_eq!(locate(&pixels, w, h, 0), Some((220, 59)));
    }

    #[test]
    fn star_label_requires_a_unique_button_with_or_without_a_joined_hint() {
        let (w, h) = (840, 240);
        let mut pixels = vec![230; w * h * 4];
        let draw = |pixels: &mut [u8], left: usize, bubble: bool, text: bool| {
            let mut fill = |x: usize, y: usize, width: usize, height: usize, g| {
                for j in y..y + height {
                    let start = (j * w + left + x) * 4;
                    pixels[start..start + width * 4].fill(g);
                }
            };
            fill(0, 90, 340, 102, 48);
            if bubble {
                fill(60, 26, 220, 70, 73);
            }
            if text {
                for (j, row) in Frame::STAR.iter().enumerate() {
                    for i in 0..48 {
                        if row & (1 << (47 - i)) != 0 {
                            fill(139 + i * 130 / 48, 118 + j * 46 / 16, 3, 3, 250);
                        }
                    }
                }
            }
        };
        let find = |p: &[u8]| locate(p, w, h, 1);
        draw(&mut pixels, 20, true, false);
        assert_eq!(find(&pixels), None);
        draw(&mut pixels, 20, true, true);
        assert_eq!(find(&pixels), Some((223, 140)));
        assert_eq!(locate(&pixels, w, h, 0), None);
        for i in 0..3 {
            let mut covered = pixels.clone();
            for y in 115..166 {
                let x = 159 + i * 43;
                covered[(y * w + x) * 4..(y * w + x + 44) * 4].fill(48);
            }
            assert_eq!(find(&covered), None);
        }
        draw(&mut pixels, 440, false, true);
        assert_eq!(find(&pixels), None);
        // A full-width dark overlay lacks the inset sides of the hint.
        for y in 26..90 {
            pixels[(y * w + 20) * 4..(y * w + 360) * 4].fill(73);
        }
        assert_eq!(find(&pixels), Some((643, 140)));
    }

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
        assert_eq!(locate(&pixels, w, h, 2), Some((289, 89)));
        assert_eq!(locate(&pixels, w, h, 3), Some((1000, 89)));
        pixels[(90 * w + 363) * 4 + 1] = 66;
        assert_eq!(locate(&pixels, w, h, 3), None);
        assert_eq!(locate(&pixels[4..], w, h, 2), None);
    }

    #[test]
    fn visit_after_paste_only_needs_one_enabled_button() {
        let (w, h) = (960, 190);
        let mut pixels = vec![234; w * h * 4];
        let draw = |pixels: &mut [u8], left: usize, bg: u8, ink: u8| {
            for y in 40..142 {
                pixels[(y * w + left) * 4..(y * w + left + 422) * 4].fill(bg);
            }
            for (j, row) in Frame::VISIT.iter().enumerate() {
                for i in 0..64 {
                    if row & (1 << (63 - i)) != 0 {
                        for y in 67 + j * 3..70 + j * 3 {
                            let start = (y * w + left + 157 + i * 176 / 64) * 4;
                            pixels[start..start + 12].fill(ink);
                        }
                    }
                }
            }
        };
        // 灰色禁用态、文字被覆盖、同时出现两个按钮均不点击。
        draw(&mut pixels, 20, 121, 200);
        assert_eq!(locate(&pixels, w, h, 4), None);
        draw(&mut pixels, 20, 46, 46);
        assert_eq!(locate(&pixels, w, h, 4), None);
        draw(&mut pixels, 20, 46, 250);
        assert_eq!(locate(&pixels, w, h, 4), Some((264, 90)));
        assert_eq!(locate(&pixels, w, h, 3), None);
        draw(&mut pixels, 510, 46, 250);
        assert_eq!(locate(&pixels, w, h, 4), None);
    }
}
