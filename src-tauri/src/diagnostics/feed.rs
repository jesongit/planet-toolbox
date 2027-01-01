//! Record transitions, not game pixels. A completed key press is not a confirmed meal.
use super::{metrics, Metrics};
use serde::Serialize;
use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed},
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FeedFrame {
    pub stamina: &'static str,
    pub key_visible: bool,
    pub orange_bounds: [u16; 5],
    pub stroke_pixels: u16,
    pub running: bool,
    pub cup: bool,
    pub fork: bool,
    pub consuming: bool,
    pub empty: bool,
    pub allowed: bool,
}
#[derive(Serialize)]
pub(super) struct Event {
    run_id: u64,
    unix_ms: u128,
    elapsed_ms: u128,
    event: &'static str,
    reason: &'static str,
    frames: u32,
    presses: u32,
    #[serde(flatten)]
    frame: FeedFrame,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_candidate: Option<Candidate>,
}

#[derive(Clone, Copy, Serialize)]
struct Candidate {
    reason: &'static str,
    #[serde(flatten)]
    frame: FeedFrame,
}

#[derive(Default)]
pub(crate) struct FeedTrace(Option<Run>);
struct Run {
    id: u64,
    start: Instant,
    frame: FeedFrame,
    reason: &'static str,
    presses: u32,
    frames: u32,
    last_candidate: Option<Candidate>,
}
impl Run {
    fn emit(&self, m: &Metrics, event: &'static str, reason: &'static str) {
        m.recorder.step(super::Source::Feed, self.id, event, reason, self.start.elapsed().as_millis() as u64);
        let Ok(mut q) = m.feed_events.try_lock() else {
            return;
        };
        if !m.active.load(Acquire) {
            return;
        }
        let terminal = |kind| matches!(kind, "stop" | "complete");
        if q.len() >= 128 {
            if let Some(i) = q.iter().position(|e| !terminal(e.event)) {
                q.remove(i);
            } else if terminal(event) {
                q.remove(0);
            } else {
                return;
            }
        }
        q.push(Event {
            run_id: self.id,
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            elapsed_ms: self.start.elapsed().as_millis(),
            event,
            reason,
            frames: self.frames,
            presses: self.presses,
            frame: self.frame,
            last_candidate: (event == "stop").then_some(self.last_candidate).flatten(),
        });
    }
}

impl FeedTrace {
    pub(crate) fn active(&self) -> bool {
        self.0.is_some()
    }
    pub(crate) fn observe(&mut self, frame: FeedFrame, reason: &'static str) {
        self.record(metrics(), frame, reason);
    }
    fn record(&mut self, m: &Metrics, frame: FeedFrame, reason: &'static str) {
        if !m.active.load(Acquire) && !m.recorder.active() {
            self.0 = None;
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let run = self.0.get_or_insert_with(|| Run {
            id: NEXT.fetch_add(1, Relaxed),
            start: Instant::now(),
            frame,
            reason,
            presses: 0,
            frames: 0,
            last_candidate: None,
        });
        if !matches!(reason, "low_missing" | "low_gone") {
            run.last_candidate = Some(Candidate { reason, frame });
        }
        // Minor fluctuations in antialiasing must not create a new event.
        let previous = FeedFrame {
            orange_bounds: frame.orange_bounds,
            stroke_pixels: frame.stroke_pixels,
            ..run.frame
        };
        let changed = previous != frame || run.reason != reason;
        let was_consuming = run.frame.consuming;
        run.frame = frame;
        run.frames = run.frames.saturating_add(1);
        run.reason = reason;
        if matches!(reason, "cup_confirmed" | "fork_confirmed") {
            run.emit(m, "complete", reason);
            self.0 = None;
        } else if reason == "low_gone" {
            if was_consuming && run.presses == 0 {
                run.emit(m, "complete", "meal_cleared");
            } else {
                let cause = if run.presses > 0 {
                    "meal_unconfirmed"
                } else {
                    "candidate_lost"
                };
                run.emit(m, "stop", cause);
            }
            self.0 = None;
        } else if run.frames == 1 || changed {
            run.emit(m, if run.frames == 1 { "start" } else { "change" }, reason);
        }
    }
    pub(crate) fn accepted(&mut self) {
        if let Some(run) = &mut self.0 {
            run.presses = run.presses.saturating_add(1);
            if run.presses == 1 {
                run.emit(metrics(), "input", "accepted");
            }
        }
    }
    pub(crate) fn stop(&mut self, reason: &'static str) {
        if let Some(run) = self.0.take() {
            run.emit(metrics(), "stop", reason);
        }
    }
    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::{tests::read, Service};
    use std::sync::Arc;

    fn probe() -> FeedFrame {
        FeedFrame {
            stamina: "contrast_low",
            key_visible: true,
            orange_bounds: [1019, 561, 1041, 583, 420],
            stroke_pixels: 75,
            running: true,
            cup: false,
            fork: false,
            consuming: false,
            empty: false,
            allowed: true,
        }
    }

    #[test]
    fn feed_steps_survive_flush_and_only_failures_enter_the_incident_log() {
        let dir = tempfile::tempdir().unwrap();
        let mut service = Service::new(Some(dir.path().to_owned()), Arc::default());
        let mut trace = FeedTrace::default();
        trace.record(&service.metrics, probe(), "plan");
        assert!(!trace.active());
        assert_eq!(service.metrics.drain(), serde_json::json!({}));
        assert!(service.set(true).enabled);
        let m = &service.metrics;
        for i in 0..50 {
            let mut frame = probe();
            frame.orange_bounds[4] += i;
            frame.stroke_pixels += i % 4;
            trace.record(m, frame, "wait_runner");
        }
        trace.record(m, probe(), "plan");
        let mut missing = probe();
        missing.stamina = "no_ink";
        missing.orange_bounds = [0; 5];
        missing.stroke_pixels = 0;
        trace.0.as_mut().unwrap().presses = 1;
        trace.record(m, missing, "low_missing");
        trace.record(m, missing, "low_gone");
        service.stop();
        let logs = dir.path().join("logs");
        let incidents = read(&logs.join("incidents-0.jsonl"));
        assert_eq!(incidents.len(), 1);
        let events = incidents[0]["actions"]["feed"]["events"]
            .as_array()
            .unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[0]["reason"], "wait_runner");
        assert_eq!(events[1]["frames"], 51);
        assert_eq!(events[3]["run_id"], events[0]["run_id"]);
        assert_eq!(events[3]["reason"], "meal_unconfirmed");
        assert_eq!(events[3]["presses"], 1);
        assert_eq!(events[3]["stamina"], "no_ink");
        assert_eq!(events[3]["last_candidate"]["stamina"], "contrast_low");
        assert_eq!(events[3]["last_candidate"]["stroke_pixels"], 75);
        assert_eq!(events[3]["last_candidate"]["reason"], "plan");
        assert!(service.set(true).enabled);
        trace.record(&service.metrics, probe(), "plan");
        trace.record(
            &service.metrics,
            FeedFrame {
                cup: true,
                consuming: true,
                ..probe()
            },
            "cup_confirmed",
        );
        trace.record(&service.metrics, probe(), "plan");
        trace.record(
            &service.metrics,
            FeedFrame {
                fork: true,
                consuming: true,
                ..probe()
            },
            "fork_confirmed",
        );
        service.stop();
        let normal = read(&logs.join("toolbox-0.jsonl"));
        let last = &normal.last().unwrap()["actions"]["feed"]["events"][3];
        assert_eq!(last["event"], "complete");
        assert_eq!(last["reason"], "fork_confirmed");
        assert_eq!(last["fork"], true);
        assert_eq!(last["cup"], false);
        assert_eq!(
            normal.last().unwrap()["actions"]["feed"]["events"][1]["event"],
            "complete"
        );
        assert_eq!(read(&logs.join("incidents-0.jsonl")), incidents);
        trace.record(&service.metrics, probe(), "plan");
        trace.record(&service.metrics, missing, "low_gone");
        assert!(!trace.active());
        assert_eq!(service.metrics.drain(), serde_json::json!({}));
        assert_eq!(read(&logs.join("toolbox-0.jsonl")), normal);
        assert_eq!(read(&logs.join("incidents-0.jsonl")), incidents);
        assert_eq!(std::fs::read_dir(logs).unwrap().count(), 2);
    }

    #[test]
    fn stop_carries_candidate_across_drain_boundaries() {
        let m = Metrics::default();
        m.active.store(true, std::sync::atomic::Ordering::Release);
        let mut trace = FeedTrace::default();
        trace.record(
            &m,
            FeedFrame {
                running: false,
                ..probe()
            },
            "wait_runner",
        );
        let start = m.drain();
        trace.record(
            &m,
            FeedFrame {
                stamina: "no_ink",
                ..probe()
            },
            "low_gone",
        );
        let end = m.drain();
        let last = &end["feed"]["events"][0];
        assert_eq!(last["run_id"], start["feed"]["events"][0]["run_id"]);
        assert_eq!(last["last_candidate"]["running"], false);
        assert_eq!(last["last_candidate"]["reason"], "wait_runner");
    }

    #[test]
    fn terminal_events_displace_repeated_candidates_with_bounded_memory() {
        let m = Metrics::default();
        m.active.store(true, std::sync::atomic::Ordering::Release);
        let mut trace = FeedTrace::default();
        for _ in 0..200 {
            trace.record(&m, probe(), "plan");
            trace.record(&m, probe(), "low_gone");
        }
        let events = m.feed_events.lock().unwrap();
        assert_eq!(events.len(), 128);
        assert!(events.iter().all(|e| e.event == "stop"));
    }
}
