//! Compare only confirmed ingredient slots. Never learn a new recipe between rounds.
use crate::{diagnostics, timing::cook};
use std::time::Instant;

const X: usize = 1205;
fn pixel(frame: &[u8], x: usize, y: usize) -> &[u8] {
    let i = (y * 1280 + x) * 4;
    &frame[i..i + 3]
}
// Sample the cream rim and the outside edge. Flat light backgrounds must not
// be mistaken for slots. The swap button and count overlap the right arcs.
fn rim(frame: &[u8], y: usize) -> bool {
    let cream = |dx: isize, dy: isize| {
        let p = pixel(frame, X.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
        p[2] >= 228 && p[1] >= 222 && p[0] >= 178 && p[2].saturating_sub(p[0]) >= 12
    };
    let ring = [
        (-34, 0),
        (-33, 10),
        (-33, -10),
        (-26, -22),
        (-26, 22),
        (0, -34),
        (0, 34),
        (34, 0),
    ];
    ring.iter().filter(|&&(x, v)| cream(x, v)).count() >= 7
        && [(-42, 0), (0, -42), (0, 42), (42, 0)]
            .iter()
            .filter(|&&(x, v)| cream(x, v))
            .count()
            <= 1
}
fn centers(frame: &[u8]) -> Vec<usize> {
    // Standard menu stacks are centered vertically, with ~93 px between slots.
    // Snap the centers so a slightly softer rim cannot shift the sampled icon.
    let mut rows = Vec::new();
    for k in -4i32..=4 {
        let y = (369 + (k * 93).div_euclid(2)) as usize;
        if (y - 3..=y + 3).filter(|&v| rim(frame, v)).take(2).count() == 2 {
            rows.push(y);
        }
    }
    if rows
        .first()
        .zip(rows.last())
        .is_some_and(|(a, b)| (a + b).abs_diff(738) <= 1)
        && rows.windows(2).all(|p| p[1] - p[0] == 93)
    {
        rows
    } else {
        vec![]
    }
}
struct Snapshot {
    rows: Vec<usize>,
    channels: Vec<u8>,
}
impl Snapshot {
    fn read(frame: &[u8]) -> Self {
        let rows = centers(frame);
        let mut channels = Vec::new();
        if rows.is_empty() {
            // Unsupported layout: retain the original full-panel comparison.
            channels.reserve(110 * 425 * 3);
            for y in 155..580 {
                for x in 1150..1260 {
                    channels.extend_from_slice(pixel(frame, x, y));
                }
            }
        } else {
            for &cy in &rows {
                for y in cy - 22..=cy + 22 {
                    for x in X - 22..=X + 22 {
                        let dx = x.abs_diff(X);
                        let dy = y.abs_diff(cy);
                        if dx * dx + dy * dy <= 22 * 22 && !(x >= X + 5 && dy >= 14) {
                            channels.extend_from_slice(pixel(frame, x, y));
                        }
                    }
                }
            }
        }
        Self { rows, channels }
    }
    fn difference(&self, other: &Self) -> Option<(&'static str, usize, usize)> {
        if self.rows != other.rows {
            return Some(("layout", 0, 10000));
        }
        let length = self.channels.len() / self.rows.len().max(1);
        self.channels
            .chunks_exact(length)
            .zip(other.channels.chunks_exact(length))
            .enumerate()
            .filter_map(|(i, (a, b))| {
                let changed = a
                    .iter()
                    .zip(b)
                    .filter(|(x, y)| x.abs_diff(**y) > 28)
                    .count();
                if changed * 40 <= length {
                    return None;
                }
                let (mode, slot) = if self.rows.is_empty() {
                    ("panel", 0)
                } else {
                    ("icon", i + 1)
                };
                Some((mode, slot, changed * 10000 / length))
            })
            .max_by_key(|entry| entry.2)
    }
}
#[derive(Default)]
pub(super) struct Guard {
    baseline: Option<Snapshot>,
    candidate: Option<Snapshot>,
    mismatch: Option<(Instant, u32)>,
    good: u8,
}
impl Guard {
    pub(super) fn interrupt(&mut self) {
        self.candidate = None;
        self.mismatch = None;
        self.good = 0;
    }
    pub(super) fn check(&mut self, frame: &[u8], now: Instant) -> Result<bool, &'static str> {
        let sample = Snapshot::read(frame);
        let Some(reference) = self.baseline.as_ref().or(self.candidate.as_ref()) else {
            self.candidate = Some(sample);
            self.good = 1;
            return Ok(false);
        };
        if let Some((mode, slot, delta)) = reference.difference(&sample) {
            self.good = 0;
            let (since, count) = self.mismatch.get_or_insert((now, 0));
            *count += 1;
            let elapsed = now.saturating_duration_since(*since);
            let stop = *count >= 3 && elapsed >= cook::INGREDIENT_VERIFY;
            diagnostics::ingredient_event(
                mode,
                slot,
                delta,
                *count,
                elapsed,
                if stop { "stop" } else { "retry" },
            );
            if stop {
                return Err("食材区发生变化，请重新核对");
            }
            return Ok(false);
        }
        self.good = self.good.saturating_add(1);
        if let Some((since, count)) = self.mismatch.take() {
            diagnostics::ingredient_event(
                "match",
                0,
                0,
                count,
                now.saturating_duration_since(since),
                "matched",
            );
        }
        if self.good < 2 {
            return Ok(false);
        }
        if self.baseline.is_none() {
            self.baseline = self.candidate.take();
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cooking::{Action, Session, Signal, Stage};
    use std::time::Duration;
    fn menu() -> Vec<u8> {
        let mut f = vec![0; 1280 * 720 * 4];
        for cy in [322usize, 415] {
            for y in cy - 37..=cy + 37 {
                for x in X - 37..=X + 37 {
                    let radius = x.abs_diff(X).pow(2) + y.abs_diff(cy).pow(2);
                    let i = (y * 1280 + x) * 4;
                    if (32 * 32..=37 * 37).contains(&radius) {
                        f[i..i + 3].copy_from_slice(&[217, 250, 255]);
                    }
                    if radius < 18 * 18 {
                        f[i..i + 3].fill(if cy == 322 { 120 } else { 230 });
                    }
                }
            }
        }
        f
    }
    fn compare(frame: &[u8]) {
        let base = Snapshot::read(frame);
        assert_eq!(base.rows, [322, 415]);
        let mut next = frame.to_vec();
        for y in (165..240).chain(341..355).chain(434..448) {
            let start = if y < 240 { 1150 } else { 1218 };
            next[(y * 1280 + start) * 4..(y * 1280 + 1260) * 4].fill(0);
        }
        assert_eq!(base.difference(&Snapshot::read(&next)), None);
        for y in 397..433 {
            next.copy_within(
                ((y - 93) * 1280 + 1187) * 4..((y - 93) * 1280 + 1223) * 4,
                (y * 1280 + 1187) * 4,
            );
        }
        let (mode, slot, delta) = base.difference(&Snapshot::read(&next)).unwrap();
        assert_eq!((mode, slot), ("icon", 2));
        assert!(delta > 250);
        println!("second icon changed {delta} bp");
    }
    #[test]
    fn ignores_counts_and_background_but_detects_one_replaced_icon() {
        compare(&menu());
    }
    #[test]
    fn recovering_return_needs_two_matches_and_counts_once() {
        let frame = menu();
        let mut changed = frame.clone();
        for y in 315..329 {
            changed[(1280 * y + 1198) * 4..(1280 * y + 1212) * 4].fill(0);
        }
        let mut s = Session::new(3, false, false);
        let start = Signal::Start(1150, 660);
        let t = Instant::now();
        assert_eq!(s.step(&frame, start, t), Ok(Action::Wait));
        assert_eq!(
            s.step(&frame, start, t + Duration::from_millis(50)),
            Ok(Action::Click(1150, 660))
        );
        s.interrupt();
        s.stage = Stage::Return;
        let deadline = s.deadline;
        for (i, image) in [&frame, &changed, &changed, &frame, &changed, &frame]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                s.try_step(
                    image,
                    start,
                    t + Duration::from_millis(200 + i as u64 * 50),
                    |_, _| panic!()
                ),
                Ok(Action::Wait)
            );
            assert_eq!((s.done, s.stage, s.deadline), (0, Stage::Return, deadline));
        }
        s.interrupt();
        assert_eq!(
            s.step(&frame, start, t + Duration::from_millis(550)),
            Ok(Action::Wait)
        );
        assert_eq!(
            s.step(&frame, start, t + Duration::from_millis(600)),
            Ok(Action::Click(1150, 660))
        );
        assert_eq!(s.done, 1);
    }
    #[test]
    #[ignore = "local BGRA cooking-menu replay"]
    fn offline_menu_replay() {
        let dir = std::path::PathBuf::from(std::env::var_os("COOK_REPLAY_DIR").unwrap());
        for name in ["original", "1024", "1920", "2560", "3840", "jpeg"] {
            let f = std::fs::read(dir.join(name)).unwrap();
            println!("{name}: {:?}", super::super::vision::detect(&f));
            compare(&f);
        }
        let f = std::fs::read(dir.join("missing")).unwrap();
        assert_eq!(super::super::vision::detect(&f), Signal::Missing);
    }
}
