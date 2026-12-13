//! Shared timing for repeated actions. The caller must authorize every send
//! using a fresh frame. Missing a deadline never queues additional actions.
use std::time::{Duration, Instant};

pub(crate) const REPEAT_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(crate) struct Repeat {
    next: Option<Instant>,
}

impl Repeat {
    pub(crate) fn ready(&self, now: Instant) -> bool {
        self.next.is_none_or(|deadline| now >= deadline)
    }

    pub(crate) fn sent(&mut self, sent: Instant) {
        self.next = Some(sent + REPEAT_INTERVAL);
    }

    // Wake early to acquire the next image, then check ready() before input.
    pub(crate) fn wait(&self, now: Instant, cost: Duration) -> Duration {
        let remaining = self.next.unwrap_or(now).saturating_duration_since(now);
        remaining.saturating_sub(cost.min(REPEAT_INTERVAL / 2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_capture_cost_never_queues_or_anticipates_input() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = Repeat::default();
        assert!(clock.ready(start));
        clock.sent(start);
        assert_eq!(
            clock.wait(start, Duration::from_millis(12)),
            Duration::from_millis(38)
        );
        assert_eq!(
            clock.wait(start, Duration::from_millis(90)),
            Duration::from_millis(25)
        );
        assert!(!clock.ready(at(49)));
        assert!(clock.ready(at(50)));
        assert!(clock.ready(at(240)));
        clock.sent(at(240));
        assert!(!clock.ready(at(241)));
        assert!(clock.ready(at(290)));
    }
}
