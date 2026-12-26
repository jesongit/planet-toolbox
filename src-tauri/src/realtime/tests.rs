use super::*;
use std::time::Instant;
// Frozen reference from the original cooking desktop loop, intentionally independent of Axis.
fn reference(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    if (w, h) == (W, H) {
        let mut output = src.to_vec();
        for p in output.chunks_exact_mut(4) {
            p.swap(0, 2)
        }
        return output;
    }
    let mut output = vec![0; W * H * 4];
    let area = (w * h) as u64;
    for y in 0..H {
        let (top, bottom) = (y * h, (y + 1) * h);
        for x in 0..W {
            let (left, right) = (x * w, (x + 1) * w);
            let mut total = [0u64; 3];
            for j in top / H..bottom.div_ceil(H) {
                let dy = bottom.min((j + 1) * H) - top.max(j * H);
                for i in left / W..right.div_ceil(W) {
                    let dx = right.min((i + 1) * W) - left.max(i * W);
                    let p = &src[(j * w + i) * 4..][..3];
                    for k in 0..3 {
                        total[k] += p[2 - k] as u64 * (dx * dy) as u64
                    }
                }
            }
            for k in 0..3 {
                output[(y * W + x) * 4 + k] = ((total[k] + area / 2) / area) as u8
            }
        }
    }
    output
}
pub(crate) fn pattern(w: usize, h: usize) -> Vec<u8> {
    let mut data = vec![0; w * h * 4];
    let mut seed = 12345u32;
    for p in data.chunks_exact_mut(4) {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        p.copy_from_slice(&(seed | 0xff000000).to_le_bytes())
    }
    data
}
#[test]
fn full_frame_parity() {
    for (w, h) in [
        (2561, 1439),
        (2559, 1441),
        (1280, 720),
        (1366, 768),
        (1920, 1080),
        (2244, 1264),
        (2560, 1440),
        (3840, 2160),
    ] {
        let src = pattern(w, h);
        let actual = Scaler::new(w, h).normalize(&src);
        let expected = reference(&src, w, h);
        assert!(
            actual == expected,
            "{w}x{h} mismatched byte {:?}",
            actual.iter().zip(expected.iter()).position(|(a, b)| a != b)
        );
    }
}
fn crop_bgrx(rgba: &[u8], w: usize, Area(l, t, r, b): Area) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((r - l) * (b - t) * 4);
    for row in rgba.chunks_exact(w * 4).skip(t).take(b - t) {
        bytes.extend_from_slice(&row[l * 4..r * 4]);
    }
    for p in bytes.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 37;
    }
    bytes
}

#[test]
fn cropped_and_expanded_frames_match_reference_and_clear_previous_evidence() {
    for (w, h) in [
        (2561, 1439),
        (1280, 720),
        (1366, 768),
        (1920, 1080),
        (2244, 1264),
        (2560, 1440),
        (3840, 2160),
        (3440, 1935),
    ] {
        let src = pattern(w, h);
        let mut expected = reference(&src, w, h);
        let scaler = Scaler::experience(w, h);
        for (i, p) in expected.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % W, i / W);
            if ![
                (269..1009, 78..592),
                (1147..1280, 386..522),
                (1004..1109, 555..614),
                (1126..1244, 642..688),
                (560..721, 681..720),
            ]
            .iter()
            .any(|(xs, ys)| xs.contains(&x) && ys.contains(&y))
            {
                p.fill(0);
            }
        }
        let mut target = vec![0; W * H * 4];
        let Area(l, _, r, b) = scaler.crop;
        let expanded = Area(l, h * 110 / 1440 - 2, r, b);
        for (rect, black) in [
            (scaler.crop, false),
            (expanded, true),
            (expanded, false),
            (scaler.crop, true),
        ] {
            let mut raw = crop_bgrx(&src, w, rect);
            if black {
                raw.fill(0);
            }
            scaler.render(&raw, rect, &mut target);
            if black {
                assert!(target.chunks_exact(4).all(|p| p[..3] == [0; 3]));
            } else {
                assert!(target == expected, "{w}x{h} {rect:?}");
            }
        }
    }
}

#[test]
#[ignore = "CPU comparison only; run an optimized test binary with --ignored --nocapture"]
fn benchmark_normalization() {
    use std::hint::black_box;
    for (w, h) in [
        (2561, 1439),
        (1280, 720),
        (1366, 768),
        (1920, 1080),
        (2244, 1264),
        (2560, 1440),
        (3840, 2160),
    ] {
        let src = pattern(w, h);
        let plans = [Scaler::new(w, h), Scaler::experience(w, h)];
        let raw = plans.each_ref().map(|plan| crop_bgrx(&src, w, plan.crop));
        let mut targets = [vec![0; W * H * 4], vec![0; W * H * 4]];
        let mut times = [vec![], vec![]];
        for i in 0..24 {
            for group in [i % 2, 1 - i % 2] {
                let plan = &plans[group];
                let start = Instant::now();
                plan.render(
                    black_box(&raw[group]),
                    plan.crop,
                    black_box(&mut targets[group]),
                );
                black_box(&targets[group]);
                if i >= 4 {
                    times[group].push(start.elapsed().as_micros())
                }
            }
        }
        for t in &mut times {
            t.sort_unstable()
        }
        println!(
            "{w}x{h} n=20 full median/p95 {} / {} us, assists {} / {} us",
            times[0][9], times[0][18], times[1][9], times[1][18]
        );
    }
}
