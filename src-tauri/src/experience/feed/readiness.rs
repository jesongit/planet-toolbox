use super::icons;
use crate::timing::assist::MAX_AGE;
use std::time::Instant;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Icons {
    pub running: bool,
    pub cup: bool,
}

pub(crate) fn read(frame: &[u8]) -> Icons {
    Icons {
        running: icons::running(frame),
        cup: icons::cup(frame),
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Availability {
    pub ready: bool,
    pub consuming: bool,
    pub confirmed: bool,
}

#[derive(Default)]
pub(crate) struct Readiness {
    last: Option<Instant>,
    pending: bool,
    missed_low: bool,
    consuming: bool,
}

impl Readiness {
    pub(crate) fn reset(&mut self) {
        // Do not re-arm a confirmed meal if the capture session restarts.
        self.pending = false;
        self.missed_low = false;
        self.last = None;
    }
    pub(crate) fn sent(&mut self) {
        self.pending = true;
        self.missed_low = false;
    }
    pub(crate) fn observe(&mut self, frame: &[u8], captured: Instant, low: bool) -> Availability {
        self.observe_sample(read(frame), captured, low)
    }
    pub(crate) fn observe_sample(
        &mut self,
        icons: Icons,
        captured: Instant,
        low: bool,
    ) -> Availability {
        if let Some(last) = self.last {
            if captured <= last {
                return Availability {
                    consuming: self.consuming,
                    ..Default::default()
                };
            }
            if captured.duration_since(last) > MAX_AGE {
                self.pending = false;
            }
        }
        self.last = Some(captured);
        // In-game the runner and low digit can both remain throughout a meal.
        // A manual meal also blocks Z, but never credits an automatic attempt.
        let confirmed = icons.cup && self.pending;
        self.consuming = icons.cup || (self.consuming && low);
        // A single lost digit stops presses immediately but can still be
        // followed by a cup confirming the most recent press.
        if self.consuming || self.missed_low {
            self.pending = false;
        }
        // The runner starts a burst. After the first accepted Z it can be
        // replaced by the rod before the cup appears, so don't gate retries
        // on it. A lost digit ends the burst even during confirmation grace.
        self.missed_low = !low;
        Availability {
            ready: low && (icons.running || self.pending) && !self.consuming,
            consuming: self.consuming,
            confirmed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn runner_allows_immediate_retries_until_one_cup_confirmation() {
        let mut state = Readiness::default();
        let start = Instant::now();
        let at = |n| start + Duration::from_millis(n);
        let runner = Icons {
            running: true,
            cup: false,
        };
        let both = Icons {
            cup: true,
            ..runner
        };
        assert!(!state.observe_sample(runner, at(0), false).ready);
        assert!(!state.observe_sample(Icons::default(), at(80), true).ready);
        assert!(state.observe_sample(runner, at(160), true).ready);
        state.sent();
        assert!(!state.observe_sample(runner, at(160), true).ready);
        assert!(state.observe_sample(runner, at(240), true).ready);
        assert_eq!(
            state.observe_sample(both, at(320), true),
            Availability {
                ready: false,
                consuming: true,
                confirmed: true
            }
        );
        assert!(!state.observe_sample(both, at(400), true).confirmed);
        state.reset();
        assert!(state.observe_sample(runner, at(480), true).consuming);
        assert!(!state.observe_sample(runner, at(560), false).consuming);
        assert!(state.observe_sample(runner, at(640), true).ready);
    }
    #[test]
    fn one_runner_starts_a_burst_until_cup_or_interruption() {
        let t = Instant::now();
        let at = |i: u64| t + Duration::from_millis(i * 60);
        let runner = Icons {
            running: true,
            cup: false,
        };
        let blank = Icons::default();
        let mut state = Readiness::default();
        assert!(state.observe_sample(runner, t, true).ready);
        assert!(!state.observe_sample(blank, at(1), true).ready);
        assert!(state.observe_sample(runner, at(2), true).ready);
        state.sent();
        for i in 3..170 {
            assert!(state.observe_sample(blank, at(i), true).ready);
            state.sent();
        }
        let done = state.observe_sample(Icons { cup: true, ..blank }, at(170), true);
        assert!(done.confirmed && !done.ready);
        assert!(!state.observe_sample(runner, at(171), true).ready);
        state.observe_sample(blank, at(172), false);
        assert!(!state.observe_sample(blank, at(173), true).ready);
        assert!(state.observe_sample(runner, at(174), true).ready);
        state.sent();
        state.reset();
        assert!(!state.observe_sample(blank, at(175), true).ready);
    }
    #[test]
    fn a_missing_digit_never_sends_but_allows_next_frame_confirmation() {
        for gaps in [1u32, 2] {
            let mut state = Readiness::default();
            let start = Instant::now();
            let runner = Icons {
                running: true,
                cup: false,
            };
            assert!(state.observe_sample(runner, start, true).ready);
            state.sent();
            let step = Duration::from_millis(80);
            for i in 1..=gaps {
                assert!(!state.observe_sample(runner, start + step * i, false).ready);
            }
            let cup = Icons {
                cup: true,
                ..runner
            };
            assert_eq!(
                state
                    .observe_sample(cup, start + step * (gaps + 1), false)
                    .confirmed,
                gaps == 1
            );
        }
    }
    #[test]
    fn manual_cup_or_discontinuous_capture_cannot_claim_success() {
        let now = Instant::now();
        let cup = Icons {
            running: false,
            cup: true,
        };
        for mode in 0..4 {
            let mut state = Readiness::default();
            state.observe_sample(
                Icons {
                    running: true,
                    cup: false,
                },
                now,
                true,
            );
            if mode != 0 {
                state.sent();
            }
            if mode == 1 {
                state.reset();
            }
            let observed = state.observe_sample(
                cup,
                now + if mode == 2 {
                    MAX_AGE * 2
                } else {
                    Duration::from_millis(80)
                },
                false,
            );
            assert!(observed.consuming && !observed.ready);
            assert_eq!(observed.confirmed, mode == 3);
        }
    }
}
