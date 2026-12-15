//! Buttonless cooking showcases. Match the complete fixed title and check the landing.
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
// Each glyph is an 8 × 8 grid of pooled stroke brightness (units of ten).
// From lossless captures normalized by the same Scaler used at runtime.
pub(super) type Title = [&'static [u8; 64]; 5];
pub(super) const PERFECT: Title = [
    b"0002100025566661241111410344442012222221235454310161422115202441", // 完
    b"0030030014655651023443200114311024455441233554410026610024411441", // 美
    b"0120110004413420254453512304203125544241241413412414004014431450", // 的
    b"0002200034444432032112300122221014445650002341000312303023232131", // 烹
    b"0200000006325661345216003441161104036663040006000451060003114442", // 饪
];
pub(super) const MIRACLE: Title = [
    b"0002200025565551023543201652245123333351033330400422404001222440", // 奇
    b"0100210014145542021244203423345104423432041325211512120022444442", // 迹
    b"0120110004413420254453512304203125544141242413412414004014431450", // 的
    b"0000302004556562052242300514362024345542143334600413404024444342", // 盛
    b"0002100035444451142223400421133003342320344534410262250014443440", // 宴
];

fn matches_title(frame: &[u8], left: usize, bang: usize, title: &Title) -> bool {
    let white = |x, y, w, h| pixels(frame, x, y, w, h).filter(ivory).count();
    if white(bang, 37, 11, 24) < 35 || white(bang, 51, 11, 5) > 16 {
        return false;
    }
    title.iter().enumerate().all(|(i, reference)| {
        let x = left + 29 * i;
        if !(120..=480).contains(&white(x, 35, 29, 27)) {
            return false;
        }
        let observed = std::array::from_fn(|j| {
            let (col, row) = (j % 8, j / 8);
            let (l, t) = (col * 29 / 8, row * 27 / 8);
            let (w, h) = ((col + 1) * 29 / 8 - l, (row + 1) * 27 / 8 - t);
            let sum: usize = pixels(frame, x + l, 35 + t, w, h)
                .map(|p| p[1].saturating_sub(172).min(60) as usize)
                .sum();
            sum as f64 / (w * h) as f64
        });
        agrees(&reference.map(|v| (v - b'0') as f64 * 10.), &observed)
    })
}
fn agrees(a: &[f64; 64], b: &[f64; 64]) -> bool {
    let mean = |v: &[f64; 64]| v.iter().sum::<f64>() / v.len() as f64;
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
    if !matches_title(frame, 44, 191, &PERFECT) && !matches_title(frame, 90, 236, &MIRACLE) {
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
    (3..=65).contains(&(hi - lo))
}
