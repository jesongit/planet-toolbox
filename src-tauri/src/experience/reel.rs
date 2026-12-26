//! A new pair of channels per bite isolates late results from cancelled casts.
//! Only the input owner requests frames, with at most one request outstanding.
mod lines;
mod spool;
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
    Winding,
    Rod,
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
            Self::Winding => "winding",
            Self::Rod => "rod",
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
pub(super) enum Sample {
    Frame(Frame),
    Retry(&'static str),
}

pub(super) struct Reel {
    start: Instant,
    seq: u64,
    pub(super) latest: Instant,
    pub(super) changed: Instant,
    last_color: Option<Signal>,
    pub(super) signal: Signal,
    pub(super) waiting: bool,
}
impl Reel {
    pub(super) fn new(start: Instant) -> Self {
        Self {
            start,
            latest: start,
            changed: start,
            last_color: None,
            seq: 0,
            signal: Signal::Lift,
            waiting: false,
        }
    }
    // Keep the detector's raw signal for diagnostics. Only the current cast's
    // confirmed colors can supply a control decision for an unknown frame.
    pub(super) fn effective_signal(&self) -> Signal {
        if matches!(self.signal, Signal::Unknown | Signal::Winding) {
            self.last_color.unwrap_or(self.signal)
        } else {
            self.signal
        }
    }
    pub(super) fn expired(&self, now: Instant) -> Option<&'static str> {
        if now.duration_since(self.start) >= LIMIT {
            Some("timeout")
        } else if now.duration_since(self.latest) > MAX_GAP {
            Some("frame_timeout")
        } else {
            None
        }
    }
    pub(super) fn late(&self, now: Instant) -> bool {
        now.duration_since(self.latest) > STALE
    }
    pub(super) fn release_due(&self, now: Instant) -> bool {
        self.effective_signal() == Signal::Red && now >= self.changed + HOLD
    }
    pub(super) fn observe(&mut self, now: Instant, down: bool, frame: Frame) -> Action {
        use Signal::*;
        if let Some(reason) = self.expired(now) {
            return Action::End(reason);
        }
        if frame.seq != self.seq + 1 || frame.captured < self.latest || frame.captured > now {
            return Action::End("invalid_frame");
        }
        self.seq = frame.seq;
        if now.duration_since(frame.captured) > STALE {
            self.waiting = true;
            return match frame.signal {
                Dialogue | Blocked => Action::End(frame.signal.label()),
                _ => Action::Keep,
            };
        }
        let continuous = !self.waiting && !self.late(now);
        self.waiting = false;
        self.latest = frame.captured;
        let previous = std::mem::replace(&mut self.signal, frame.signal);
        if matches!(frame.signal, White | Yellow | Red) {
            self.last_color = Some(frame.signal);
        }
        match self.effective_signal() {
            Dialogue | Blocked => Action::End(frame.signal.label()),
            Rod | Idle | Caught if continuous && previous == frame.signal => {
                Action::End(frame.signal.label())
            }
            Rod | Idle | Caught | Lift => Action::Keep,
            White | Yellow | Red | Winding if !down && frame.captured >= self.changed + RELEASE => {
                Action::Down
            }
            // Before the first color, an unknown may release but cannot press.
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
    fn rod_and_absence_cannot_cross_confirm_during_a_red_release() {
        let mut reel = held();
        assert_eq!(step(&mut reel, 2030, Red), Up);
        reel.changed = reel.start + Duration::from_millis(2030);
        for (ms, signal, expected) in [(2070, Rod, Keep), (2110, Idle, Keep), (2150, Winding, Down)]
        {
            let captured = reel.start + Duration::from_millis(ms);
            let frame = Frame {
                seq: reel.seq + 1,
                captured,
                signal,
            };
            assert_eq!(reel.observe(captured, false, frame), expected);
        }
        assert_eq!(step(&mut reel, 2190, Rod), Keep);
        assert_eq!(step(&mut reel, 2230, Rod), End("rod"));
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
    fn sustained_unknown_inherits_color_without_delaying_red_or_safety_stops() {
        let mut reel = held();
        for ms in [2039, 2085, 2130, 2198] {
            assert_eq!(step(&mut reel, ms, Unknown), Keep);
        }
        assert_eq!(step(&mut reel, 2199, Unknown), Keep);
        assert_eq!(reel.signal, Unknown);
        assert_eq!(reel.effective_signal(), White);
        assert_eq!(step(&mut reel, 2240, Red), Up);
        assert_eq!(step(&mut reel, 2280, Unknown), Up);
        assert_eq!(reel.effective_signal(), Red);
        assert_eq!(step(&mut reel, 2320, Yellow), Keep);
        assert_eq!(step(&mut reel, 2360, Unknown), Keep);
        assert_eq!(reel.effective_signal(), Yellow);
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
        assert_eq!(step(&mut reel, 2220, Unknown), Keep);
        assert_eq!(step(&mut reel, 2581, Unknown), End("frame_timeout"));
    }

    #[test]
    fn opening_unknown_never_uses_the_previous_cast() {
        let mut first = held();
        assert_eq!(step(&mut first, 2039, Red), Up);
        let mut next = Reel::new(first.latest);
        assert_eq!(step(&mut next, 160, Unknown), Up);
        assert_eq!(next.effective_signal(), Unknown);
        let captured = next.latest + RELEASE;
        assert_eq!(
            next.observe(
                captured,
                false,
                Frame {
                    seq: 2,
                    captured,
                    signal: Unknown
                }
            ),
            Keep
        );
    }
}

pub(super) struct Camera {
    request: SyncSender<(Instant, bool)>,
    results: Receiver<Result<Sample, &'static str>>,
    pending: bool,
    next: Instant,
}
impl Camera {
    pub(super) fn start(
        game: &Game,
        start: Instant,
        run: crate::diagnostics::ReelRun<'static>,
    ) -> Result<Self, &'static str> {
        let (request, requests) = mpsc::sync_channel::<(Instant, bool)>(1);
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
                    let _ = results_tx.try_send(Err("capture_init"));
                    return;
                };
                let mut detector = Detector::default();
                let mut seq = 0;
                while let Ok((latest, waiting)) = requests.recv() {
                    let result = (|| {
                        if !bound.valid() {
                            return Err("window");
                        }
                        let Some(frame) = source.next().map_err(|_| "capture")? else {
                            return Ok(Sample::Retry("wgc_miss"));
                        };
                        if black_frame(frame.bgra) {
                            return Err("black");
                        }
                        let age = frame.captured.elapsed();
                        if age > STALE {
                            if let Some((read, scale)) = frame.reel_timing {
                                run.slow_frame(age, read, scale, Duration::ZERO);
                            }
                            return Ok(Sample::Retry("stale_frame"));
                        }
                        // Do not combine wheel absence evidence across a missed read.
                        if waiting || latest.elapsed() > STALE {
                            detector.absent_frames = 0;
                        }
                        let before = frame.reel_timing.map(|_| Instant::now());
                        let signal =
                            detector.detect(frame.bgra, frame.captured.duration_since(start));
                        if let (Some((read, scale)), Some(before)) = (frame.reel_timing, before) {
                            let detect = before.elapsed();
                            let age = frame.captured.elapsed();
                            if age >= STALE / 2 || read + scale + detect >= STALE / 2 {
                                run.slow_frame(age, read, scale, detect);
                            }
                        }
                        // Sequence only delivered observations. Misses carry no pixels.
                        seq += 1;
                        Ok(Sample::Frame(Frame {
                            seq,
                            captured: frame.captured,
                            signal,
                        }))
                    })();
                    let failed = result.is_err();
                    if results_tx.try_send(result).is_err() || failed {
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
    pub(super) fn poll(
        &mut self,
        now: Instant,
        reel: &Reel,
    ) -> Result<Option<Sample>, &'static str> {
        if !self.pending && now >= self.next {
            self.request
                .try_send((reel.latest, reel.waiting))
                .map_err(|_| "capture")?;
            self.pending = true;
            self.next = now + FRAME;
        }
        match self.results.try_recv() {
            Ok(result) => {
                self.pending = false;
                result.map(Some)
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
    spool_seen: bool,
    absent_frames: u8,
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
        // A nearby avatar can match the entire left-hand catch strip. A wheel
        // that briefly loses its outline must not end the cast either.
        let winding = spool::visible(image);
        self.spool_seen |= winding;
        if self.spool_seen {
            self.absent_frames = if !winding && hud && spool::absent(image) {
                self.absent_frames.saturating_add(1)
            } else {
                0
            };
            // Reel::observe requires a second consecutive end signal. This
            // gives a restored rod two frames and a missing wheel three.
            if !winding && elapsed >= IDLE {
                if spool::rod(image) {
                    return Signal::Rod;
                }
                if self.absent_frames >= 2 {
                    return Signal::Idle;
                }
            }
        } else if elapsed >= IDLE && idle(image) {
            return Signal::Idle;
        } else if elapsed >= LIFT && caught(image) && spool::rod(image) {
            // Short catches never switch away from the rod icon.
            return Signal::Caught;
        }
        if BACKGROUND.contains(&elapsed) {
            self.lines.background(image);
        }
        if elapsed < LIFT {
            Signal::Lift
        } else if winding && self.lines.long_shallow_red(image) {
            Signal::Red
        } else {
            match self.lines.color(image) {
                Signal::Unknown if self.spool_seen => Signal::Winding,
                signal => signal,
            }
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
