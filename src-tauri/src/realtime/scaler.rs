//! CPU-only comparison, from the repository root in an x64 MSVC shell:
//! rustc --edition 2021 --test -C opt-level=s src-tauri/src/realtime/scaler.rs -o "$env:TEMP/planet-scale.exe"
//! & "$env:TEMP/planet-scale.exe" --include-ignored --nocapture --test-threads=1
//! No game, capture device or saved images. Timing excludes source creation and screenshot I/O.
pub(crate) const W: usize = 1280;
pub(crate) const H: usize = 720;
#[cfg(test)]
#[path = "tests.rs"]
pub(crate) mod tests;

// Half-open coordinates. Always include every potentially conflicting mouse prompt,
// even when only one action is enabled. Keep these bounds in sync with experience/.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Area(pub usize, pub usize, pub usize, pub usize);
const FULL: Area = Area(0, 0, W, H);
const PINS: Area = Area(269, 78, 1009, 592);
const OBSTACLE: Area = Area(1147, 386, W, 522);
const FOOD: Area = Area(1004, 555, 1109, 614);
const FEED_ICONS: Area = Area(1126, 642, 1244, 688);
const DIALOGUE: Area = Area(560, 681, 721, H);

// Precompute exact 1-D box overlaps in full-client coordinates. Reducing both
// numerator and denominator by the same GCD preserves half-way rounding.
struct Axis {
    ranges: Vec<usize>,
    taps: Vec<(usize, u32)>,
    sum: u32,
}
impl Axis {
    fn new(size: usize, out: usize) -> Self {
        let (mut a, mut b) = (size, out);
        while b != 0 {
            (a, b) = (b, a % b)
        }
        let mut ranges = vec![0];
        let mut taps = Vec::with_capacity(size + out);
        for p in 0..out {
            let (lo, hi) = (p * size, (p + 1) * size);
            for i in lo / out..hi.div_ceil(out) {
                let overlap = hi.min((i + 1) * out) - lo.max(i * out);
                taps.push((i, (overlap / a) as u32));
            }
            ranges.push(taps.len());
        }
        Self {
            ranges,
            taps,
            sum: (size / a) as u32,
        }
    }
    fn at(&self, p: usize) -> &[(usize, u32)] {
        &self.taps[self.ranges[p]..self.ranges[p + 1]]
    }
}
pub(crate) struct Scaler {
    pub(crate) w: usize,
    pub(crate) h: usize,
    x: Axis,
    y: Axis,
    areas: Vec<Area>,
    workers: usize,
    pub(crate) crop: Area,
}
impl Scaler {
    pub(crate) fn new(w: usize, h: usize) -> Self {
        let mut plan = Self::plan(w, h, vec![FULL]);
        // Only expensive full-frame cooking paths benefit from parallel rows.
        if !matches!((w, h), (W, H) | (2560, 1440)) {
            plan.workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        }
        plan
    }
    #[cfg(test)]
    pub(crate) fn experience(w: usize, h: usize) -> Self {
        Self::assists(w, h, true, true, false)
    }
    pub(crate) fn assists(w: usize, h: usize, feed: bool, dialogue: bool, skip: bool) -> Self {
        let mut areas = vec![PINS, OBSTACLE];
        if feed {
            areas.push(FOOD);
            if !skip {
                areas.push(FEED_ICONS);
            }
        }
        if skip {
            // Existing PINS includes the reward/quality headings. Only scale
            // additional controls and conflict regions when skip is enabled.
            areas.extend([
                Area(1060, 4, W, 95),       // masked skip icon
                Area(44, 35, 247, 62),      // both showcase titles and punctuation
                Area(370, 530, 850, 645),   // quality dialog
                Area(495, 600, 785, 705),   // continue and showcase landing
                Area(1020, 620, 1270, 715), // start, missing, explore
            ]);
        }
        if dialogue || skip {
            areas.push(DIALOGUE);
        }
        Self::plan(w, h, areas)
    }
    pub(crate) fn gather(mut self, enabled: bool) -> Self {
        if !enabled {
            return self;
        }
        self.areas.extend([
            Area(920, 104, 1250, 552), // arrival banner and summary close button
            Area(214, 102, 402, 134),  // 好友互动总结 title
        ]);
        Self::plan(self.w, self.h, self.areas)
    }
    fn plan(w: usize, h: usize, areas: Vec<Area>) -> Self {
        let mut crop = Area(w, h, 0, 0);
        for &Area(l, t, r, b) in &areas {
            crop.0 = crop.0.min(l * w / W);
            crop.1 = crop.1.min(t * h / H);
            crop.2 = crop.2.max((r * w).div_ceil(W));
            crop.3 = crop.3.max((b * h).div_ceil(H));
        }
        Self {
            w,
            h,
            x: Axis::new(w, W),
            y: Axis::new(h, H),
            areas,
            workers: 1,
            crop,
        }
    }
    // Replay the original RGBA input API through the production BGRX scaler.
    #[cfg(test)]
    pub(crate) fn normalize(&self, src: &[u8]) -> Vec<u8> {
        assert_eq!(src.len(), self.w * self.h * 4);
        let mut raw = src.to_vec();
        for pixel in raw.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let mut out = vec![0; W * H * 4];
        self.render(&raw, Area(0, 0, self.w, self.h), &mut out);
        out
    }
    // Caller owns one initially zeroed buffer for this immutable plan. Every
    // visited pixel is overwritten every frame; no stale evidence outside it.
    pub(crate) fn render(&self, src: &[u8], rect: Area, target: &mut [u8]) {
        assert_eq!(src.len(), (rect.2 - rect.0) * (rect.3 - rect.1) * 4);
        if self.workers == 1 {
            self.stripe(src, rect, 0, target);
        } else {
            let rows = H.div_ceil(self.workers);
            let result = std::thread::scope(|scope| {
                let mut parts = target.chunks_mut(rows * W * 4);
                let first = parts.next().unwrap();
                for (i, part) in parts.enumerate() {
                    std::thread::Builder::new().spawn_scoped(scope, move || {
                        self.stripe(src, rect, (i + 1) * rows, part)
                    })?;
                }
                self.stripe(src, rect, 0, first);
                Ok::<_, std::io::Error>(())
            });
            if result.is_err() {
                self.stripe(src, rect, 0, target);
            }
        }
    }
    fn stripe(&self, src: &[u8], rect: Area, first: usize, target: &mut [u8]) {
        let Area(left, top, right, _) = rect;
        let stride = (right - left) * 4;
        let last = first + target.len() / (W * 4);
        for &Area(l, t, r, b) in &self.areas {
            for y in t.max(first)..b.min(last) {
                let base = (y - first) * W;
                let out = &mut target[(base + l) * 4..(base + r) * 4];
                let row = |x, y| &src[(y - top) * stride + (x - left) * 4..];
                match (self.w, self.h) {
                    (W, H) => {
                        out.copy_from_slice(&row(l, y)[..out.len()]);
                        for a in out.iter_mut().skip(3).step_by(4) {
                            *a = 255;
                        }
                    }
                    (2560, 1440) => half(row(2 * l, 2 * y), stride, out),
                    (1920, 1080) => thirds(row(3 * l / 2, 3 * y / 2), stride, l, y, out),
                    (3840, 2160) => triple(row(3 * l, 3 * y), stride, out),
                    _ => self.weighted(src, rect, l, y, out),
                }
            }
        }
    }
    fn weighted(&self, src: &[u8], rect: Area, l: usize, y: usize, out: &mut [u8]) {
        let area = u64::from(self.x.sum) * u64::from(self.y.sum);
        let ys = self.y.at(y);
        if area <= 1 << 24 && self.w <= 3 * W {
            // Include clients a pixel above 2x. Pre-sum vertically once and
            // reuse shared border samples without rounding the intermediate.
            let mut line = [[0u32; 3]; W * 3];
            let start = l * self.w / W;
            let end = ((l + out.len() / 4) * self.w).div_ceil(W);
            let line = &mut line[..end - start];
            for &(j, dy) in ys {
                let i = ((j - rect.1) * (rect.2 - rect.0) + start - rect.0) * 4;
                for (sum, p) in line.iter_mut().zip(src[i..].chunks_exact(4)) {
                    sum[0] += p[0] as u32 * dy;
                    sum[1] += p[1] as u32 * dy;
                    sum[2] += p[2] as u32 * dy;
                }
            }
            // sum <= 255.5 * area < 2^32. Rounding the reciprocal up
            // adds < 2^-24 <= 1/area to the quotient, preserving floor.
            let inv = (1u64 << 56).div_ceil(area);
            if self.w == 2 * W + 1 {
                // Pixel x spans columns 2x..=2x+2 with exact weights
                // W-x, W and x+1, including when the requested area is cropped.
                for (i, pixel) in out.chunks_exact_mut(4).enumerate() {
                    let x = (l + i) as u32;
                    let p = &line[2 * i..][..3];
                    for c in 0..3 {
                        let sum = (area / 2) as u32
                            + p[0][c] * (W as u32 - x)
                            + p[1][c] * W as u32
                            + p[2][c] * (x + 1);
                        pixel[c] = ((sum as u64 * inv) >> 56) as u8;
                    }
                }
                return;
            }
            for (x, pixel) in out.chunks_exact_mut(4).enumerate() {
                let mut sum = [(area / 2) as u32; 3];
                for &(i, dx) in self.x.at(l + x) {
                    let p = line[i - start];
                    sum[0] += p[0] * dx;
                    sum[1] += p[1] * dx;
                    sum[2] += p[2] * dx;
                }
                for c in 0..3 {
                    pixel[c] = ((sum[c] as u64 * inv) >> 56) as u8;
                }
            }
            return;
        }
        for (x, pixel) in out.chunks_exact_mut(4).enumerate() {
            let mut sum = [area / 2; 3];
            let xs = self.x.at(l + x);
            for &(j, dy) in ys {
                let start = (j - rect.1) * (rect.2 - rect.0);
                for &(i, dx) in xs {
                    let p = &src[(start + i - rect.0) * 4..][..3];
                    let weight = u64::from(dx * dy);
                    for c in 0..3 {
                        sum[c] += u64::from(p[c]) * weight;
                    }
                }
            }
            for c in 0..3 {
                pixel[c] = (sum[c] / area) as u8;
            }
        }
    }
}

// Three independent 16-bit lanes. At most 9*255+4 per lane; ignore DIB alpha.
#[inline(always)]
fn lanes(p: &[u8]) -> u64 {
    let v = u32::from_le_bytes(p[..4].try_into().unwrap()) as u64;
    (v & 255) | ((v & 0xff00) << 8) | ((v & 0xff0000) << 16)
}
#[inline(always)]
fn store<const N: u16>(pixel: &mut [u8], sum: u64) {
    let rounded = sum + (N / 2) as u64 * 0x0001_0001_0001;
    pixel.copy_from_slice(&[
        (rounded as u16 / N) as u8,
        ((rounded >> 16) as u16 / N) as u8,
        ((rounded >> 32) as u16 / N) as u8,
        0,
    ]);
}
fn half(src: &[u8], stride: usize, out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    let (src, out) = {
        use std::arch::x86_64::*;
        // SSE2 is baseline on x64. Each pair of adjacent BGRX pixels in a
        // 64-bit word is widened and added before the single final rounding.
        let bytes = out.len() / 16 * 16;
        let top = &src[..bytes * 2];
        let bottom = &src[stride..][..bytes * 2];
        for ((p, a), b) in out
            .chunks_exact_mut(16)
            .zip(top.chunks_exact(32))
            .zip(bottom.chunks_exact(32))
        {
            // SAFETY: the chunks contain exactly two unaligned 16-byte loads
            // per input row and one 16-byte store. The slices never alias.
            unsafe {
                let pairs = |s: &[u8]| {
                    let lo = _mm_loadu_si128(s.as_ptr().cast());
                    let hi = _mm_loadu_si128(s.as_ptr().add(16).cast());
                    let even = _mm_unpacklo_epi64(
                        _mm_shuffle_epi32::<0x88>(lo),
                        _mm_shuffle_epi32::<0x88>(hi),
                    );
                    let odd = _mm_unpacklo_epi64(
                        _mm_shuffle_epi32::<0xdd>(lo),
                        _mm_shuffle_epi32::<0xdd>(hi),
                    );
                    (even, odd)
                };
                let (a0, a1) = pairs(a);
                let (b0, b1) = pairs(b);
                let average = |lo| {
                    let widen = |v| {
                        if lo {
                            _mm_unpacklo_epi8(v, _mm_setzero_si128())
                        } else {
                            _mm_unpackhi_epi8(v, _mm_setzero_si128())
                        }
                    };
                    let sum = _mm_add_epi16(
                        _mm_add_epi16(widen(a0), widen(a1)),
                        _mm_add_epi16(widen(b0), widen(b1)),
                    );
                    _mm_srli_epi16::<2>(_mm_add_epi16(sum, _mm_set1_epi16(2)))
                };
                let packed = _mm_packus_epi16(average(true), average(false));
                _mm_storeu_si128(
                    p.as_mut_ptr().cast(),
                    _mm_and_si128(packed, _mm_set1_epi32(0x00ffffff)),
                );
            }
        }
        (&src[bytes * 2..], &mut out[bytes..])
    };
    for ((p, a), b) in out
        .chunks_exact_mut(4)
        .zip(src.chunks_exact(8))
        .zip(src[stride..].chunks_exact(8))
    {
        store::<4>(p, lanes(a) + lanes(&a[4..]) + lanes(b) + lanes(&b[4..]));
    }
}
fn triple(src: &[u8], stride: usize, out: &mut [u8]) {
    let three = |s: &[u8]| lanes(s) + lanes(&s[4..]) + lanes(&s[8..]);
    for (x, p) in out.chunks_exact_mut(4).enumerate() {
        let a = &src[x * 12..];
        store::<9>(p, three(a) + three(&a[stride..]) + three(&a[stride * 2..]));
    }
}
// A 3:2 box alternates [2,1] and [1,2] on each axis. Preserve absolute parity.
fn thirds(src: &[u8], stride: usize, left: usize, y: usize, out: &mut [u8]) {
    let (a, b) = if y % 2 == 0 {
        (src, &src[stride..])
    } else {
        (&src[stride..], src)
    };
    for (i, p) in out.chunks_exact_mut(4).enumerate() {
        let x = left + i;
        let offset = (x * 3 / 2 - left * 3 / 2) * 4;
        let j = offset + x % 2 * 4;
        let k = offset + (1 - x % 2) * 4;
        store::<9>(
            p,
            lanes(&a[j..]) * 4 + (lanes(&a[k..]) + lanes(&b[j..])) * 2 + lanes(&b[k..]),
        );
    }
}
