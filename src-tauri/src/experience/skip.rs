//! Standalone skip uses native, conflict-checked signals only. While cooking,
//! the same switch is read by the cooking worker, never by two input owners.
use super::{input, ABSENCE};
use crate::cooking::vision::{self, Signal};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Button(i32, i32),
    Feast,
}
impl Target {
    pub(super) fn point(self) -> (i32, i32) {
        match self {
            Self::Button(x, y) => (x, y),
            Self::Feast => (vision::FEAST_X, vision::FEAST_Y),
        }
    }
    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Button(x, y), Self::Button(a, b)) => x.abs_diff(a) <= 2 && y.abs_diff(b) <= 2,
            (Self::Feast, Self::Feast) => true,
            _ => false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Prompt {
    #[default]
    Absent,
    Conflict,
    Visible(Target),
}
impl Prompt {
    pub(super) fn detect(frame: &[u8], other: bool) -> Self {
        match vision::skip_prompt(frame) {
            None => Self::Absent,
            Some(Signal::Skip(x, y)) if !other => Self::Visible(Target::Button(x, y)),
            Some(Signal::Feast) if !other => Self::Visible(Target::Feast),
            _ => Self::Conflict,
        }
    }
}
#[derive(Default)]
pub(super) struct Tracker {
    previous: Option<Target>,
    sent: Option<Target>,
    retry: Option<Instant>,
    absent: Option<Instant>,
}
impl Tracker {
    pub(super) fn interrupt(&mut self) {
        self.previous = None;
        self.retry = None;
        self.absent = None;
    }
    pub(super) fn confirming(&self) -> bool {
        self.previous.is_some() && self.sent != self.previous
    }
    pub(super) fn observe(&mut self, prompt: Prompt, now: Instant) -> Option<Target> {
        let target = match prompt {
            Prompt::Conflict => {
                self.interrupt();
                return None;
            }
            Prompt::Absent => {
                self.previous = None;
                if self.absent.is_some() {
                    self.retry = None;
                }
                if now.duration_since(*self.absent.get_or_insert(now)) >= ABSENCE {
                    self.sent = None;
                }
                return None;
            }
            Prompt::Visible(target) => target,
        };
        self.absent = None;
        if !self
            .previous
            .replace(target)
            .is_some_and(|prev| prev.same(target))
        {
            if self.sent.is_some_and(|sent| !sent.same(target)) {
                self.retry = None;
            }
            return None;
        }
        if let Some(anchor) = self.sent {
            if std::mem::discriminant(&anchor) == std::mem::discriminant(&target)
                && (!anchor.same(target) || self.retry.is_none_or(|at| now < at))
            {
                return None;
            }
        }
        Some(target)
    }
    pub(super) fn finish(&mut self, target: Target, result: Result<(), &str>, now: Instant) {
        if let Err(error) = result {
            self.interrupt();
            if error == input::FAILED {
                self.sent = Some(target);
            }
            return;
        }
        let repeated = self
            .sent
            .replace(target)
            .is_some_and(|old| old.same(target));
        self.retry = (!repeated).then_some(now + crate::timing::SKIP_RETRY);
    }
}

#[cfg(test)]
mod tests {
    use super::{Prompt::*, Target::*, *};
    #[test]
    fn two_frames_one_retry_and_no_rearm_until_absence() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for target in [Button(1218, 49), Feast] {
            let mut s = Tracker::default();
            let prompt = Visible(target);
            assert_eq!(s.observe(prompt, at(0)), None);
            assert_eq!(s.observe(Conflict, at(30)), None);
            assert_eq!(s.observe(prompt, at(80)), None);
            s.interrupt();
            assert_eq!(s.observe(prompt, at(160)), None);
            assert_eq!(s.observe(prompt, at(240)), Some(target));
            s.finish(target, Ok(()), at(250));
            assert_eq!(s.observe(prompt, at(849)), None);
            assert_eq!(s.observe(prompt, at(850)), Some(target));
            s.finish(target, Ok(()), at(860));
            assert_eq!(s.observe(prompt, at(1600)), None);
            s.interrupt();
            assert_eq!(s.observe(prompt, at(1680)), None);
            assert_eq!(s.observe(prompt, at(1760)), None);
            assert_eq!(s.observe(Absent, at(1840)), None);
            assert_eq!(s.observe(Absent, at(2000)), None);
            assert_eq!(s.observe(prompt, at(2080)), None);
            assert_eq!(s.observe(prompt, at(2160)), Some(target));
        }
    }
    #[test]
    fn a_single_miss_needs_two_fresh_frames_and_preserves_one_retry() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for target in [Button(1218, 49), Feast] {
            let mut s = Tracker::default();
            let prompt = Visible(target);
            assert_eq!(s.observe(prompt, at(0)), None);
            assert_eq!(s.observe(prompt, at(32)), Some(target));
            s.finish(target, Ok(()), at(40));
            assert_eq!(s.observe(Absent, at(600)), None);
            assert_eq!(s.observe(prompt, at(680)), None);
            assert_eq!(s.observe(prompt, at(712)), Some(target));
            s.finish(target, Ok(()), at(720));
            for t in 10..60 {
                assert_eq!(s.observe(prompt, at(t * 80)), None);
            }
        }
    }
    #[test]
    fn changing_pages_rechecks_target_and_input_failure_disarms() {
        let mut s = Tracker::default();
        let now = Instant::now();
        let b = Button(1218, 49);
        assert_eq!(s.observe(Visible(b), now), None);
        assert_eq!(s.observe(Visible(b), now), Some(b));
        s.finish(b, Ok(()), now);
        for target in [Button(1221, 49), Button(1221, 49), Feast] {
            assert_eq!(s.observe(Visible(target), now), None);
        }
        assert_eq!(s.observe(Visible(Feast), now), Some(Feast));
        s.finish(Feast, Err(input::FAILED), now);
        for _ in 0..3 {
            assert_eq!(s.observe(Visible(Feast), now), None);
        }
    }
}
