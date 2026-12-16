//! A new pair of channels per bite isolates late results from cancelled casts.
//! Only the input owner requests frames, with at most one request outstanding.
mod lines;
#[cfg(test)]
mod tests;
use super::{black_frame, dialogue, Game};
use crate::{realtime::Source, timing::assist::reel::*};
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signal {
    Lift,
    White,
    Yellow,
    Red,
    Unknown,
    Idle,
    Caught,
    Dialogue,
    Blocked,
}
impl Signal {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Lift => "lift",
            Self::White => "white",
            Self::Yellow => "yellow",
            Self::Red => "red",
            Self::Unknown => "unknown",
            Self::Idle => "idle",
            Self::Caught => "caught",
            Self::Dialogue => "dialogue",
            Self::Blocked => "blocked",
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Keep,
    Down,
    Up,
    End(&'static str),
}

pub(super) struct Frame {
    pub(super) seq: u64,
    pub(super) captured: Instant,
    pub(super) signal: Signal,
}

pub(super) struct Reel {
    start: Instant,
    seq: u64,
    pub(super) latest: Instant,
    pub(super) changed: Instant,
    hold_line_lost: Option<Instant>,
    pub(super) signal: Signal,
}
impl Reel {
    pub(super) fn new(start: Instant) -> Self {
        Self {
            start,
            latest: start,
            changed: start,
            hold_line_lost: None,
            seq: 0,
            signal: Signal::Lift,
        }
    }
    pub(super) fn expired(&self, now: Instant) -> Option<&'static str> {
        if now.duration_since(self.start) >= LIMIT {
            Some("timeout")
        } else if now.duration_since(self.latest) > STALE {
            Some("stale")
        } else {
            None
        }
    }
    pub(super) fn observe(&mut self, now: Instant, down: bool, frame: Frame) -> Action {
        use Signal::*;
        if let Some(reason) = self.expired(now) {
            return Action::End(reason);
        }
        if frame.seq != self.seq + 1 || frame.captured < self.latest || frame.captured > now {
            return Action::End("invalid_frame");
        }
        self.latest = frame.captured;
        self.seq = frame.seq;
        let previous = std::mem::replace(&mut self.signal, frame.signal);
        // A short white or yellow line can disappear near landing. Measure the gap from
        // the first missing frame, independently of how long the button was held.
        // One hold interval bounds the grace period even if visibility never returns.
        if !down || frame.signal != Unknown {
            self.hold_line_lost = None;
        } else if matches!(previous, White | Yellow) {
            self.hold_line_lost = Some(frame.captured);
        }
        match frame.signal {
            Dialogue | Blocked => Action::End(frame.signal.label()),
            Idle | Caught if !down || previous == frame.signal => Action::End(frame.signal.label()),
            Idle | Caught | Lift => Action::Keep,
            White | Yellow | Red if !down && frame.captured >= self.changed + RELEASE => {
                Action::Down
            }
            Unknown
                if self
                    .hold_line_lost
                    .is_some_and(|at| frame.captured < at + HOLD) =>
            {
                Action::Keep
            }
            // Unknown may release once for safety, but cannot initiate another press.
            Red | Unknown if down && now >= self.changed + HOLD => Action::Up,
            _ => Action::Keep,
        }
    }
}

#[cfg(test)]
mod landing_tests {
    use super::{Action::*, Signal::*, *};

    fn held() -> Reel {
        let mut reel = Reel::new(Instant::now());
        reel.latest = reel.start + Duration::from_millis(1990);
        assert_eq!(step(&mut reel, 1990, White), Keep);
        reel
    }

    fn step(reel: &mut Reel, ms: u64, signal: Signal) -> Action {
        let captured = reel.start + Duration::from_millis(ms);
        let frame = Frame {
            seq: reel.seq + 1,
            captured,
            signal,
        };
        reel.observe(captured, true, frame)
    }

    #[test]
    fn brief_white_gaps_do_not_release_a_long_hold() {
        let mut reel = held();
        for (ms, signal) in [
            (2039, Unknown),
            (2084, White),
            (2130, Unknown),
            (2223, White),
        ] {
            assert_eq!(step(&mut reel, ms, signal), Keep);
        }
        assert_eq!(step(&mut reel, 2270, Caught), Keep);
        assert_eq!(step(&mut reel, 2318, Caught), End("caught"));
    }

    #[test]
    fn sustained_loss_is_bounded_and_does_not_delay_red_or_safety_stops() {
        let mut reel = held();
        for ms in [2039, 2085, 2130, 2198] {
            assert_eq!(step(&mut reel, ms, Unknown), Keep);
        }
        assert_eq!(step(&mut reel, 2199, Unknown), Up);
        for (signal, expected) in [
            (Red, Up),
            (Blocked, End("blocked")),
            (Dialogue, End("dialogue")),
        ] {
            let mut reel = held();
            assert_eq!(step(&mut reel, 2039, Unknown), Keep);
            assert_eq!(step(&mut reel, 2085, signal), expected);
        }
        let mut reel = held();
        assert_eq!(step(&mut reel, 2039, Unknown), Keep);
        assert_eq!(step(&mut reel, 2220, Unknown), End("stale"));
    }
}

pub(super) struct Camera {
    request: SyncSender<()>,
    results: Receiver<Frame>,
    pending: bool,
    next: Instant,
}
impl Camera {
    pub(super) fn start(game: &Game, start: Instant) -> Result<Self, &'static str> {
        let (request, requests) = mpsc::sync_channel(1);
        let (results_tx, results) = mpsc::sync_channel(1);
        let (window, rect, pid, dpi) = (game.hwnd as usize, game.rect, game.pid, game.dpi);
        thread::Builder::new()
            .name("reel-vision".into())
            .spawn(move || {
                let bound = Game {
                    hwnd: window as _,
                    rect,
                    pid,
                    dpi,
                    protected: None,
                };
                if !bound.valid() {
                    return;
                }
                let Ok(mut source) = Source::reel(bound.hwnd, rect) else {
                    return;
                };
                let mut detector = Detector::default();
                while requests.recv().is_ok() && bound.valid() {
                    let Ok(Some(frame)) = source.next() else {
                        break;
                    };
                    if frame.captured.elapsed() > STALE || black_frame(frame.bgra) {
                        break;
                    }
                    let signal = detector.detect(frame.bgra, frame.captured.duration_since(start));
                    if results_tx
                        .try_send(Frame {
                            seq: frame.seq,
                            captured: frame.captured,
                            signal,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|_| "无法启动收杆画面识别")?;
        Ok(Self {
            request,
            results,
            pending: false,
            next: start,
        })
    }
    pub(super) fn poll(&mut self, now: Instant) -> Result<Option<Frame>, &'static str> {
        if !self.pending && now >= self.next {
            self.request.try_send(()).map_err(|_| "capture")?;
            self.pending = true;
            self.next = now + FRAME;
        }
        match self.results.try_recv() {
            Ok(frame) => {
                self.pending = false;
                Ok(Some(frame))
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("capture"),
        }
    }
}

#[derive(Default)]
struct Detector {
    lines: lines::Detector,
    hud_seen: bool,
}
impl Detector {
    fn detect(&mut self, image: &[u8], elapsed: Duration) -> Signal {
        if dialogue::detect(image).is_some() {
            return Signal::Dialogue;
        }
        // Modal overlays hide/dim the shortcut legends. Only rely on this cue
        // after observing the unobstructed HUD during this same lift.
        let hud = bright(image, 20..59, 6..25) > 28 || bright(image, 134..181, 681..697) > 40;
        if self.hud_seen && !hud || panel(image) {
            return Signal::Blocked;
        }
        self.hud_seen |= hud;
        if elapsed >= IDLE && idle(image) {
            return Signal::Idle;
        }
        if elapsed >= LIFT && caught(image) {
            return Signal::Caught;
        }
        if BACKGROUND.contains(&elapsed) {
            self.lines.background(image);
        }
        if elapsed < LIFT {
            Signal::Lift
        } else {
            self.lines.color(image)
        }
    }
}

fn bright(image: &[u8], x: std::ops::Range<usize>, y: std::ops::Range<usize>) -> usize {
    y.map(|row| {
        image[(row * 1280 + x.start) * 4..(row * 1280 + x.end) * 4]
            .chunks_exact(4)
            .filter(|p| p[0] >= 145 && p[1] >= 185 && p[2] >= 185)
            .count()
    })
    .sum()
}
fn panel(image: &[u8]) -> bool {
    // A wide light dialog with a darkened scene on both sides.
    [300, 365, 430].into_iter().all(|y| {
        bright(image, 455..825, y..y + 2) > 500
            && bright(image, 220..350, y..y + 2) < 15
            && bright(image, 930..1060, y..y + 2) < 15
    })
}
fn idle(image: &[u8]) -> bool {
    // Light circular tool slot above the dark Tab badge, plus the second action.
    bright(image, 1184..1253, 541..596) > 1750
        && bright(image, 1198..1238, 598..614) > 42
        && bright(image, 1205..1240, 648..688) > 130
        && bright(image, 1130..1178, 648..694) > 100
}
fn caught(image: &[u8]) -> bool {
    // The catch notification slides in from the left. Look for bright name
    // strokes confined to the center of a translucent dark strip.
    let text = bright(image, 5..171, 404..422);
    if text < 85 || bright(image, 5..171, 390..403) + bright(image, 5..171, 423..436) > text {
        return false;
    }
    let green = |x, y| image[(y * 1280usize + x) * 4 + 1] as i32;
    (5..120)
        .filter(|&x| green(x, 384) + green(x, 442) > green(x, 398) + green(x, 428) + 26)
        .count()
        >= 40
}
