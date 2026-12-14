//! The miracle showcase has no ordinary skip or reward button. Compare the
//! two renderings of 盛宴 within this frame, independent of the dish and scene.
use super::STRIDE;

fn pixels(frame: &[u8], x: usize, y: usize, w: usize, h: usize) -> impl Iterator<Item = &[u8]> {
    (y..y + h).flat_map(move |row| {
        let i = row * STRIDE + x * 4;
        frame[i..i + w * 4].chunks_exact(4)
    })
}
fn ivory(p: &&[u8]) -> bool {
    let [b, g, r] = [p[0], p[1], p[2]];
    r > 220 && g > 215 && b > 170 && (9..=74).contains(&r.saturating_sub(b))
}
fn gold(p: &&[u8]) -> bool {
    let [b, g, r] = [p[0], p[1], p[2]];
    r > 212 && g > 158 && r.saturating_sub(b) > 78 && g.saturating_sub(b) > 36
}
// Pool each pair of characters on the same grid, clipping the background
// below the text and its shadow. Preserve the spacing between strokes.
fn text(frame: &[u8], x: usize, y: usize, w: usize, h: usize) -> [f64; 128] {
    std::array::from_fn(|i| {
        let (col, row) = (i % 16, i / 16);
        let (l, t) = (col * w / 16, row * h / 8);
        let (bw, bh) = ((col + 1) * w / 16 - l, (row + 1) * h / 8 - t);
        let sum: usize = pixels(frame, x + l, y + t, bw, bh)
            .map(|p| p[1].saturating_sub(172).min(60) as usize)
            .sum();
        sum as f64 / (bw * bh) as f64
    })
}
fn agrees(a: &[f64; 128], b: &[f64; 128]) -> bool {
    let mean = |v: &[f64; 128]| v.iter().sum::<f64>() / v.len() as f64;
    let (ma, mb) = (mean(a), mean(b));
    let (mut aa, mut ab, mut bb) = (0., 0., 0.);
    for (x, y) in a.iter().zip(b) {
        let (u, v) = (x - ma, y - mb);
        aa += u * u;
        ab += u * v;
        bb += v * v;
    }
    aa > 0. && bb > 0. && ab >= super::MATCH * (aa * bb).sqrt()
}
pub(super) fn visible(frame: &[u8]) -> bool {
    // Slanted fork and knife flanking the five-character heading, then !.
    let white = |x, y, w, h| pixels(frame, x, y, w, h).filter(ivory).count();
    if !(180..=420).contains(&white(42, 28, 32, 44))
        || !(190..=430).contains(&white(260, 28, 32, 44))
        || white(47, 33, 17, 14) < 55
        || white(58, 54, 11, 14) < 38
        || white(274, 34, 13, 14) < 65
        || white(266, 53, 12, 15) < 38
        || white(236, 37, 11, 24) < 35
        || white(236, 51, 11, 5) > 16
    {
        return false;
    }
    // Title, success caption, golden dish name, level badge and profession.
    if !(0..5).all(|i| {
        (120..=480).contains(&white(90 + 29 * i, 35, 28, 27))
            && (75..=350).contains(&white(124 + 25 * i, 602, 25, 25))
    }) || !(0..3).all(|i| (200..=1100).contains(&white(43 + 116 * i, 80, 116, 25)))
        || !(0..3).all(|i| {
            (170..=750).contains(&pixels(frame, 43 + 58 * i, 120, 58, 32).filter(gold).count())
        })
        || !(1500..=3500).contains(&pixels(frame, 40, 609, 72, 70).filter(gold).count())
    {
        return false;
    }
    // Reject solid overlays or high-contrast controls at the dismissal point.
    let landing = pixels(
        frame,
        super::FEAST_X as usize - 16,
        super::FEAST_Y as usize - 8,
        32,
        16,
    );
    let (lo, hi) = landing.fold((255, 0), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])));
    if !(3..=65).contains(&(hi - lo)) {
        return false;
    }
    let heading = text(frame, 176, 35, 57, 27);
    (601..=605).any(|y| (121..=125).any(|x| agrees(&heading, &text(frame, x, y, 49, 23))))
}
