//! Read-only automatic codex import. Nothing here can arm Alt+W or send input.
use super::{win, Control, ACTIONS, BLOCKED, BUSY, CLOSED, COOKING, MAX_AGE, UNLOCK, WAIT};
use crate::diagnostics::{self as diag, Feature, Reason};
use std::{
    sync::{atomic::Ordering::SeqCst, Arc, Mutex, OnceLock},
    thread::{self, Thread},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::HiDpi::GetDpiForWindow,
};

use crate::timing::capture::{INTERVAL, SHARE_WAIT, TTL};
const STALE: &str = "图鉴解锁画面已失效";
const SMALL: &str = "请将游戏窗口放大到至少 800×450";

fn active(gate: u64) -> bool {
    gate & (UNLOCK | COOKING | BUSY | CLOSED | super::CONTINUOUS) == UNLOCK
}

// Map pixel edges, not centers. Keep bilinear neighbours even at fractional DPI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Crop {
    width: u32,
    height: u32,
    left: u32,
    top: u32,
    w: u32,
    h: u32,
}
impl Crop {
    fn new(width: u32, height: u32) -> Option<Self> {
        if width < 800 || height < 450 || u64::from(width) * u64::from(height) > 33_554_432 {
            return None;
        }
        let s = (width as f64 / 2560.).min(height as f64 / 1440.);
        let axis = |n: u32, a: f64, b: f64| {
            let lo = (n as f64 / 2. + a * s).floor() as u32;
            let hi = (n as f64 / 2. + b * s).ceil() as u32;
            (lo.saturating_sub(2), (hi + 2).min(n))
        };
        let (left, right) = axis(width, 1940. - 1280., 2560. - 1280.);
        let (top, bottom) = axis(height, 110. - 720., 1400. - 720.);
        Some(Self {
            width,
            height,
            left,
            top,
            w: right - left,
            h: bottom - top,
        })
    }
    fn screen(rect: RECT) -> Option<RECT> {
        let crop = Self::new(
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        )?;
        let left = rect.left + crop.left as i32;
        let top = rect.top + crop.top as i32;
        Some(RECT {
            left,
            top,
            right: left + crop.w as i32,
            bottom: top + crop.h as i32,
        })
    }
    // Both paths borrow a top-down BGRX DIB. Only a candidate needs owned pixels.
    fn packet(self, bgrx: &[u8], stride: usize) -> Option<Vec<u8>> {
        if !self.has_gold(bgrx, stride) {
            return None;
        }
        let row = self.w as usize * 4;
        let mut out = Vec::with_capacity(24 + row * self.h as usize);
        for n in [self.width, self.height, self.left, self.top, self.w, self.h] {
            out.extend_from_slice(&n.to_le_bytes())
        }
        for line in bgrx.chunks(stride).take(self.h as usize) {
            out.extend_from_slice(&line[..row]);
        }
        Some(out)
    }
    // capture.ts samples every other pixel from an arbitrary heading origin. A
    // passing 144x37 title must contribute >=130 gold pixels to one parity.
    // Test all four parities with a looser threshold; exact OCR remains in JS.
    fn has_gold(self, bgrx: &[u8], stride: usize) -> bool {
        let s = (self.width as f64 / 2560.).min(self.height as f64 / 1440.);
        let index = |p: usize, center: f64, n: u32, off: u32| {
            ((p as f64 + 0.5 - center) * s + n as f64 / 2.).floor() as usize - off as usize
        };
        let xs: [usize; 345] =
            std::array::from_fn(|i| index(i + 1970, 1280., self.width, self.left) * 4);
        for parity in 0..2 {
            let mut ring = [[0u16; 2]; 19];
            let mut sum = [0u16; 2];
            for (i, y) in (140 + parity..1240).step_by(2).enumerate() {
                let start = index(y, 720., self.height, self.top) * stride;
                let mut hits = [0u16; 2];
                for (x, offset) in xs.iter().enumerate() {
                    let p = start + offset;
                    if bgrx[p + 2].min(bgrx[p + 1]).saturating_sub(bgrx[p]) > 60 {
                        hits[x & 1] += 1
                    }
                }
                for j in 0..2 {
                    sum[j] = sum[j] - ring[i % 19][j] + hits[j];
                    if sum[j] >= 110 {
                        return true;
                    }
                }
                ring[i % 19] = hits;
            }
        }
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Target {
    hwnd: usize,
    pid: u32,
    dpi: u32,
    x: i32,
    y: i32,
    crop: Crop,
}
impl Target {
    fn bind() -> Result<Self, &'static str> {
        let (hwnd, pid) = unsafe { win::foreground_game() }.ok_or(WAIT)?;
        Self::check(hwnd, pid)
    }
    fn check(hwnd: HWND, pid: u32) -> Result<Self, &'static str> {
        let rect = unsafe { win::visible_unlock_client(hwnd, pid, Crop::screen) }?;
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi == 0 {
            return Err(BLOCKED);
        }
        let crop = Crop::new(
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        )
        .ok_or(SMALL)?;
        Ok(Self {
            hwnd: hwnd as usize,
            pid,
            dpi,
            x: rect.left,
            y: rect.top,
            crop,
        })
    }
    fn valid(self) -> bool {
        Self::check(self.hwnd as HWND, self.pid) == Ok(self)
    }
    fn rect(self) -> RECT {
        let left = self.x + self.crop.left as i32;
        let top = self.y + self.crop.top as i32;
        RECT {
            left,
            top,
            right: left + self.crop.w as i32,
            bottom: top + self.crop.h as i32,
        }
    }
    fn matches(self, game: &super::Game) -> bool {
        self.hwnd == game.hwnd as usize
            && self.pid == game.pid
            && self.dpi == game.dpi
            && self.x == game.rect.left
            && self.y == game.rect.top
            && self.x + self.crop.width as i32 == game.rect.right
            && self.y + self.crop.height as i32 == game.rect.bottom
    }
    fn sample(self, captured: Instant, rect: RECT, raw: &[u8]) -> Option<Sample> {
        let area = self.rect();
        if rect.left > area.left
            || rect.top > area.top
            || rect.right < area.right
            || rect.bottom < area.bottom
            || rect.left < self.x
            || rect.top < self.y
            || rect.right > self.x + self.crop.width as i32
            || rect.bottom > self.y + self.crop.height as i32
        {
            return None;
        }
        let stride = (rect.right - rect.left) as usize * 4;
        if raw.len() != stride * (rect.bottom - rect.top) as usize {
            return None;
        }
        let offset = (area.top - rect.top) as usize * stride + (area.left - rect.left) as usize * 4;
        let start = diag::is_enabled().then(Instant::now);
        let bytes = self.crop.packet(&raw[offset..], stride);
        Some(Sample {
            captured,
            bytes,
            processing: start.map(|t| t.elapsed()).unwrap_or_default(),
        })
    }
}

struct Sample {
    captured: Instant,
    bytes: Option<Vec<u8>>,
    processing: Duration,
}

impl Sample {
    // Keep the format conversion and IPC on the scanner, outside the slot lock.
    fn convert_to_rgba(&mut self) {
        if let Some(packet) = &mut self.bytes {
            for p in packet[24..].chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
        }
    }
}

// One request per scanner tick. A stalled or unavailable action loop cannot
// hold up the scanner indefinitely or satisfy a later tick with an old frame.
struct Demand {
    gate: u64,
    target: Target,
    started: Instant,
    claimed: bool,
    result: Option<Sample>,
}
pub(super) struct Request<'a> {
    scanner: &'a Scanner,
    serial: u32,
    started: Instant,
    target: Target,
}
impl Request<'_> {
    pub(super) fn rect(&self) -> RECT {
        self.target.rect()
    }
    // Run after the current action, before sleeping. Never wait on the scanner,
    // enumerate windows, emit IPC, or retain the source DIB on this thread.
    pub(super) fn finish(self, captured: Instant, rect: RECT, raw: &[u8]) {
        if captured < self.started
            || captured > Instant::now()
            || self.started.elapsed() >= SHARE_WAIT
        {
            return;
        }
        let Some(sample) = self.target.sample(captured, rect, raw) else {
            return;
        };
        let Ok(mut slot) = self.scanner.slot.try_lock() else {
            return;
        };
        if slot.serial != self.serial {
            return;
        }
        if let Some(d) = &mut slot.demand {
            if d.started == self.started {
                d.result = Some(sample);
                if let Some(t) = self.scanner.worker.get() {
                    t.unpark()
                }
            }
        }
    }
}

const EXPIRED: &str = "自动录入已超时\n画面已失效，请重新触发弹窗或按 Alt+W 录入";
const READ_FAILED: &str = "自动录入失败\n无法读取游戏画面，请重新触发弹窗或按 Alt+W 录入";

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    None,
    Cancel,
    Candidate,
    Consumed,
    Saved,
    Existing,
    Error,
    Expired,
}

// A coarse gold match is common outside the codex. Only the recognizer's
// strict heading match may start an attempt. This state never authorizes writes.
#[derive(Default)]
struct Feedback {
    identity: String,
    deferred: Option<String>,
    reported: bool,
    missed: bool,
}
impl Feedback {
    // Only feedback survives one dropped heading. The scanner invalidates the
    // token immediately, so two observations across the gap cannot commit.
    fn miss(&mut self) -> Option<String> {
        if self.missed {
            return self.end();
        }
        self.missed = true;
        None
    }
    fn end(&mut self) -> Option<String> {
        std::mem::take(self).deferred
    }
    // One slow observation does not settle a still-visible banner. Retain the
    // failure for departure, allowing a new, independent pair to supersede it.
    fn retry_expired(&mut self) {
        if self.deferred.is_some() {
            self.deferred = Some(EXPIRED.into());
        }
    }
    fn fail(&mut self, reason: &str) -> Option<String> {
        self.deferred.take()?;
        self.reported = true;
        Some(reason.into())
    }
    fn update(
        &mut self,
        outcome: Outcome,
        confirmed: bool,
        identity: String,
        message: String,
    ) -> Option<String> {
        if confirmed {
            self.missed = false;
        }
        match outcome {
            Outcome::Cancel => {
                self.end();
                return None;
            }
            Outcome::None => return self.miss(),
            Outcome::Consumed => {
                self.deferred = None;
                self.reported = true;
                return None;
            }
            Outcome::Expired if !confirmed => {
                self.retry_expired();
                return None;
            }
            Outcome::Error if !confirmed => return self.fail(&message),
            _ if !confirmed => return None,
            _ => {}
        }
        if message.trim().is_empty() {
            return None;
        }
        let prior =
            if !identity.is_empty() && !self.identity.is_empty() && self.identity != identity {
                self.end()
            } else {
                None
            };
        if !identity.is_empty() {
            self.identity = identity;
        }
        if self.reported && outcome != Outcome::Saved {
            return None;
        }
        if matches!(outcome, Outcome::Candidate | Outcome::Expired) {
            if self.deferred.as_deref() != Some(EXPIRED) {
                self.deferred = Some(message);
            }
            return prior;
        }
        self.deferred = None;
        self.reported = true;
        Some(match prior {
            Some(old) => format!("{old}\n{message}"),
            None => message,
        })
    }
}

struct Pending {
    gate: u64,
    target: Target,
    captured: Instant,
    bytes: Option<Vec<u8>>,
    // Validation is short-lived. A started storage operation may finish later.
    validated: bool,
    departed: bool,
}
impl Pending {
    fn validate(&mut self) -> bool {
        self.validated = self.bytes.is_none();
        self.validated
    }
    fn accepts_receipt(&self, now: Instant, outcome: Outcome, confirmed: bool) -> bool {
        self.validated
            && confirmed
            && now.saturating_duration_since(self.captured) < TTL
            && matches!(outcome, Outcome::Saved | Outcome::Existing | Outcome::Error)
    }
}
#[derive(Default)]
struct Mailbox {
    serial: u32,
    pending: Option<Pending>,
    demand: Option<Demand>,
    feedback: Feedback,
    // Only for a late strict-title result. No frame, take or valid capability.
    retired: Option<(u32, Target, Instant)>,
    interruption: u64,
}
impl Mailbox {
    fn advance(&mut self) {
        self.serial = self.serial.wrapping_add(1).max(1)
    }
    fn discard(&mut self) {
        self.interruption = self.interruption.wrapping_add(1);
        self.feedback = Feedback::default();
        self.retired = None;
        self.advance();
        self.pending = None;
        self.demand = None;
    }
    fn retire(&mut self) {
        if let Some(old) = self.pending.take() {
            self.retired = (old.bytes.is_none()
                && !self.feedback.reported
                && self.feedback.deferred.is_none())
            .then_some((self.serial, old.target, old.captured));
        }
        self.advance();
        self.demand = None;
    }
    fn expired(&self, now: Instant) -> bool {
        self.pending.as_ref().is_some_and(|p| {
            now.saturating_duration_since(p.captured)
                >= if p.bytes.is_some() || p.validated {
                    TTL
                } else {
                    MAX_AGE
                }
        })
    }
    // A banner may vanish during template recognition or a durable write.
    // Revoke all further reads/validations but let the in-flight reply settle.
    fn departed(&mut self, now: Instant) -> Option<String> {
        if !self.expired(now) {
            if let Some(p) = self.pending.as_mut().filter(|p| p.bytes.is_none()) {
                p.departed = true;
                return None;
            }
        }
        let timed_out = self.expired(now);
        self.retire();
        if timed_out {
            self.feedback.fail(EXPIRED)
        } else {
            self.feedback.miss()
        }
    }
    fn offer(
        &mut self,
        gate: u64,
        target: Target,
        captured: Instant,
        bytes: Vec<u8>,
    ) -> Option<u32> {
        if let Some(old) = &self.pending {
            if old.gate != gate || old.target != target {
                self.discard();
            } else if self.expired(captured) {
                self.retire();
            } else {
                return None;
            }
        }
        self.advance();
        self.pending = Some(Pending {
            gate,
            target,
            captured,
            bytes: Some(bytes),
            validated: false,
            departed: false,
        });
        Some(self.serial)
    }
    fn current(&mut self, token: u32, gate: u64, now: Instant) -> Option<&mut Pending> {
        if self.serial != token {
            return None;
        }
        let pending = self.pending.as_ref()?;
        // TTL bounds an unresponsive listener. A late JS callback may not
        // commit an old candidate even if the next banner also contains gold.
        if pending.gate != gate || !active(gate) {
            self.discard();
            return None;
        }
        if pending.departed || now.saturating_duration_since(pending.captured) >= MAX_AGE {
            // A late storage receipt never reopens validation or frame access.
            return None;
        }
        self.pending.as_mut()
    }
}
#[derive(Default)]
pub(super) struct Scanner {
    slot: Mutex<Mailbox>,
    worker: OnceLock<Thread>,
}
impl Scanner {
    pub(super) fn request(&self, gate: u64, game: &super::Game) -> Option<Request<'_>> {
        if gate & UNLOCK == 0 {
            return None;
        }
        let mut slot = self.slot.try_lock().ok()?;
        let serial = slot.serial;
        let demand = slot.demand.as_mut()?;
        if demand.claimed
            || demand.gate != gate
            || !demand.target.matches(game)
            || demand.started.elapsed() >= SHARE_WAIT
        {
            return None;
        }
        demand.claimed = true;
        Some(Request {
            scanner: self,
            serial,
            target: demand.target,
            started: demand.started,
        })
    }
    fn shared(
        &self,
        state: &Control,
        gate: u64,
        target: Target,
        serial: u32,
        started: Instant,
    ) -> Result<Option<Sample>, &'static str> {
        {
            let mut slot = self.slot.lock().unwrap();
            if slot.serial != serial || state.gate.load(SeqCst) != gate {
                return Ok(None);
            }
            slot.demand = Some(Demand {
                gate,
                target,
                started,
                claimed: false,
                result: None,
            });
        }
        loop {
            thread::park_timeout(
                SHARE_WAIT
                    .saturating_sub(started.elapsed())
                    .min(Duration::from_millis(50)),
            );
            if state.gate.load(SeqCst) != gate {
                return Ok(None);
            }
            {
                let mut slot = self.slot.lock().unwrap();
                if started.elapsed() >= SHARE_WAIT
                    || slot.demand.as_ref().is_none_or(|d| d.result.is_some())
                {
                    return Ok(slot.demand.take().and_then(|d| d.result));
                }
            }
            if !target.valid() {
                return Err(BLOCKED);
            }
        }
    }
    pub(super) fn available(&self) -> bool {
        self.worker.get().is_some()
    }
    pub(super) fn interrupt(&self) {
        self.slot.lock().unwrap().discard()
    }
    pub(super) fn reset(&self) {
        self.interrupt();
        if let Some(t) = self.worker.get() {
            t.unpark()
        }
    }
    fn access<T>(
        &self,
        state: &Control,
        token: u32,
        f: impl FnOnce(&mut Mailbox) -> Option<T>,
    ) -> Option<T> {
        // Window enumeration can send messages. Never hold the slot lock across it.
        let target = self
            .slot
            .lock()
            .unwrap()
            .current(token, state.gate.load(SeqCst), Instant::now())?
            .target;
        let valid = target.valid();
        let mut slot = self.slot.lock().unwrap();
        slot.current(token, state.gate.load(SeqCst), Instant::now())?;
        if !valid {
            slot.discard();
            return None;
        }
        f(&mut slot)
    }
}

#[tauri::command]
pub fn auto_unlock_take(
    window: WebviewWindow,
    state: State<'_, Arc<Control>>,
    token: u32,
) -> Result<tauri::ipc::Response, &'static str> {
    if window.label() != "main" {
        return Err(STALE);
    }
    state
        .scanner
        .access(&state, token, |q| q.pending.as_mut()?.bytes.take())
        .map(tauri::ipc::Response::new)
        .ok_or(STALE)
}
#[tauri::command]
pub fn auto_unlock_valid(
    window: WebviewWindow,
    state: State<'_, Arc<Control>>,
    token: u32,
) -> bool {
    window.label() == "main"
        && state
            .scanner
            .access(&state, token, |q| Some(q.pending.as_mut()?.validate()))
            .unwrap_or(false)
}
#[tauri::command]
pub fn auto_unlock_finish(
    window: WebviewWindow,
    state: State<'_, Arc<Control>>,
    token: u32,
    message: String,
    outcome: Outcome,
    identity: String,
    confirmed: bool,
) -> bool {
    let gate = state.gate.load(SeqCst);
    if window.label() != "main" || !active(gate) {
        return false;
    }
    let target = {
        let q = state.scanner.slot.lock().unwrap();
        if let Some(p) = q
            .pending
            .as_ref()
            .filter(|p| q.serial == token && p.gate == gate)
        {
            p.target
        } else if let Some((_, target, _)) = q
            .retired
            .filter(|(id, _, at)| *id == token && at.elapsed() < TTL)
        {
            target
        } else {
            return false;
        }
    };
    // Recheck ownership after window enumeration, without holding the slot lock.
    let visible = target.valid();
    let mut q = state.scanner.slot.lock().unwrap();
    if state.gate.load(SeqCst) != gate {
        return false;
    }
    if q.serial != token {
        if visible
            && confirmed
            && !matches!(outcome, Outcome::Cancel | Outcome::None | Outcome::Consumed)
            && q.retired
                .is_some_and(|(id, _, at)| id == token && at.elapsed() < TTL)
        {
            q.retired = None;
            if q.pending.is_some() {
                q.feedback
                    .update(Outcome::Expired, true, identity, EXPIRED.into());
            } else {
                drop(q);
                report(window.app_handle(), EXPIRED);
            }
        }
        return false;
    }
    if !visible {
        q.discard();
        return false;
    }
    let Some(pending) = q.pending.take() else {
        return false;
    };
    q.retired = None;
    let taken = pending.bytes.is_none();
    let now = Instant::now();
    let fresh = now.saturating_duration_since(pending.captured) < MAX_AGE;
    let receipt = pending.accepts_receipt(now, outcome, confirmed);
    let trace = match outcome {
        Outcome::Candidate if confirmed && identity.is_empty() => Some("unlock_unresolved"),
        Outcome::Candidate if confirmed => Some("unlock_wait_pair"),
        Outcome::Saved if receipt => Some("unlock_saved"),
        Outcome::Existing if receipt => Some("unlock_existing"),
        Outcome::Error => Some("unlock_failed"),
        Outcome::Expired => Some("unlock_expired"),
        _ => None,
    };
    let notice = if outcome == Outcome::Cancel {
        q.feedback.end();
        None
    } else if !fresh && !receipt {
        q.advance();
        q.feedback.update(
            Outcome::Expired,
            taken && confirmed,
            identity,
            EXPIRED.into(),
        )
    } else if !taken || (outcome == Outcome::Saved && !receipt) {
        q.feedback.fail(READ_FAILED)
    } else {
        q.feedback.update(outcome, confirmed, identity, message)
    };
    if pending.departed {
        // Break the sequence even when a new banner appears before the next poll.
        q.advance();
        q.feedback.missed = true;
    }
    drop(q);
    if let Some(reason) = trace {
        diag::journal_event(token as u64, reason, now.saturating_duration_since(pending.captured).as_millis() as u64, None);
    }
    if let Some(text) = notice {
        if receipt && outcome == Outcome::Saved {
            diag::sent(Feature::Unlock);
            super::Assist::Unlock.report("已保存记录");
        }
        report(window.app_handle(), &text);
    }
    fresh && taken && !pending.departed
}

fn report(app: &AppHandle, text: &str) {
    if win::unlock_notice(text) {
        let _ = app.emit_to("main", "auto-unlock-result", text);
    }
}

fn notify(app: &AppHandle, gate: u64, target: Target, interruption: u64, message: String) {
    let ui = app.clone();
    let _ = app.run_on_main_thread(move || {
        let state = ui.state::<Arc<Control>>();
        if state.gate.load(SeqCst) == gate
            && target.valid()
            && state.scanner.slot.lock().unwrap().interruption == interruption
        {
            report(&ui, &message);
        }
    });
}

pub(crate) fn manual_request(app: &AppHandle) {
    if let Some(state) = app.try_state::<Arc<Control>>() {
        state.scanner.interrupt()
    }
}

pub(super) fn register(app: &AppHandle, state: &Arc<Control>) {
    let app = app.clone();
    let worker = state.clone();
    if let Ok(handle) = thread::Builder::new()
        .name("auto-unlock".into())
        .spawn(move || run(&app, &worker))
    {
        let _ = state.scanner.worker.set(handle.thread().clone());
    }
}
fn run(app: &AppHandle, state: &Control) {
    let scanner = &state.scanner;
    loop {
        let gate = state.gate.load(SeqCst);
        if gate & CLOSED != 0 {
            return;
        }
        if !active(gate) {
            if gate & BUSY != 0 {
                thread::park_timeout(INTERVAL);
            } else {
                thread::park()
            }
            continue;
        }
        let result = monitor(app, state, gate);
        scanner.interrupt();
        if state.gate.load(SeqCst) == gate {
            if gate & ACTIONS == 0 {
                state.report(gate, result.err().unwrap_or(""))
            }
            thread::park_timeout(INTERVAL);
        }
    }
}
fn monitor(app: &AppHandle, state: &Control, gate: u64) -> Result<(), &'static str> {
    let game = Target::bind()?;
    let scanner = &state.scanner;
    if gate & ACTIONS == 0 {
        state.report(gate, "")
    }
    let mut reader = win::WindowReader::default();
    let mut last_shared = false;
    while state.gate.load(SeqCst) == gate {
        let serial = scanner.slot.lock().unwrap().serial;
        if !game.valid() {
            return Err(BLOCKED);
        }
        if state.gate.load(SeqCst) != gate {
            return Ok(());
        }
        let tick = Instant::now();
        let shared = if gate & ACTIONS != 0 {
            scanner.shared(state, gate, game, serial, tick)?
        } else {
            None
        };
        let feature = if shared.is_some() {
            Feature::UnlockShared
        } else if gate & ACTIONS != 0 {
            Feature::UnlockFallback
        } else {
            Feature::Unlock
        };
        let mut sample = if let Some(sample) = shared {
            // Avoid re-opening D3D on alternating shared/independent frames.
            // Two shared samples in a row retire the idle fallback capture.
            if last_shared {
                reader = win::WindowReader::default();
            }
            last_shared = true;
            sample
        } else {
            last_shared = false;
            // A timed-out request has been retired before starting another read.
            if gate & ACTIONS != 0 && !game.valid() {
                return Err(BLOCKED);
            }
            if state.gate.load(SeqCst) != gate || scanner.slot.lock().unwrap().serial != serial {
                return Ok(());
            }
            let rect = game.rect();
            let client = RECT {
                left: game.x,
                top: game.y,
                right: game.x + game.crop.width as i32,
                bottom: game.y + game.crop.height as i32,
            };
            let (raw, now) = match unsafe {
                reader.capture(
                    game.hwnd as HWND,
                    client,
                    rect,
                    win::CaptureUse::Unlock,
                    || {
                        if Target::check(game.hwnd as HWND, game.pid)? != game {
                            Err(win::MOVED)
                        } else {
                            Ok(())
                        }
                    },
                )
            } {
                Ok(raw) => raw,
                Err(error) => {
                    diag::blocked(Feature::Unlock, Reason::Failed);
                    let mut slot = scanner.slot.lock().unwrap();
                    if slot.serial != serial || state.gate.load(SeqCst) != gate {
                        return Ok(());
                    }
                    slot.retire();
                    let failure = slot.feedback.fail(READ_FAILED);
                    let interruption = slot.interruption;
                    drop(slot);
                    if let Some(text) = failure {
                        notify(app, gate, game, interruption, text);
                    }
                    return Err(error);
                }
            };
            if gate & ACTIONS == 0 {
                state.report(gate, "");
            }
            game.sample(now, rect, raw).ok_or(BLOCKED)?
        };
        let validation = diag::is_enabled().then(Instant::now);
        if !game.valid() {
            return Err(BLOCKED);
        }
        sample.convert_to_rgba();
        if let Some(start) = validation {
            let cost = if feature == Feature::UnlockShared {
                sample.processing + start.elapsed()
            } else {
                sample.captured.elapsed()
            };
            diag::timing(feature, cost);
            diag::resolution(game.crop.width, game.crop.height);
        }
        let (token, notice, interruption) = {
            let mut slot = scanner.slot.lock().unwrap();
            if state.gate.load(SeqCst) != gate {
                return Ok(());
            }
            let (token, notice) = if slot.serial != serial {
                (None, None)
            } else if sample.captured.elapsed() >= MAX_AGE {
                slot.retire();
                (None, slot.feedback.fail(EXPIRED))
            } else if let Some(bytes) = sample.bytes {
                let timeout = if slot.expired(sample.captured) {
                    if slot
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.validated || p.bytes.is_some())
                    {
                        slot.feedback.fail(EXPIRED)
                    } else {
                        slot.feedback.retry_expired();
                        None
                    }
                } else {
                    None
                };
                (slot.offer(gate, game, sample.captured, bytes), timeout)
            } else {
                (None, slot.departed(Instant::now()))
            };
            (token, notice, slot.interruption)
        };
        if let Some(text) = notice {
            notify(app, gate, game, interruption, text);
        }
        if let Some(id) = token {
            diag::hit(Feature::Unlock);
            if app.emit_to("main", "auto-unlock", id).is_err() {
                diag::blocked(Feature::Unlock, Reason::Failed);
                scanner.interrupt()
            }
        }
        while state.gate.load(SeqCst) == gate && tick.elapsed() < INTERVAL {
            thread::park_timeout(
                INTERVAL
                    .saturating_sub(tick.elapsed())
                    .min(Duration::from_millis(50)),
            );
            if tick.elapsed() < INTERVAL && !game.valid() {
                return Err(BLOCKED);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target() -> Target {
        Target {
            hwnd: 1,
            pid: 42,
            dpi: 96,
            x: -2560,
            y: 0,
            crop: Crop::new(2560, 1440).unwrap(),
        }
    }

    #[test]
    fn unlock_only_never_requests_full_frame_or_input() {
        let s = Control::default();
        assert!(!s.status().unlock);
        s.update(|_| UNLOCK);
        let gate = s.gate.load(SeqCst);
        assert!(s.status().unlock && active(gate));
        assert_eq!(gate & ACTIONS, 0);
        assert!(s.reserve(gate).is_none());
        assert!(s.pause());
        assert!(!active(s.gate.load(SeqCst)));
        assert!(!active(gate | BUSY));
        assert!(!active(gate | CLOSED));
    }
    #[test]
    fn crop_includes_interpolation_edges_and_only_right_strip() {
        for (w, h) in [
            (800, 450),
            (1280, 720),
            (2554, 1486),
            (2560, 1440),
            (3440, 1440),
            (3840, 2160),
        ] {
            let c = Crop::new(w, h).unwrap();
            assert!(c.w < w / 3 && c.left > w / 2 && c.w + c.left <= w && c.top + c.h <= h);
            let scale = (w as f64 / 2560.).min(h as f64 / 1440.);
            for (x, y) in [(1940., 110.), (2559., 1399.)] {
                let sx = ((x + 0.5 - 1280.) * scale + w as f64 / 2. - 0.5).floor() as u32;
                let sy = ((y + 0.5 - 720.) * scale + h as f64 / 2. - 0.5).floor() as u32;
                assert!(sx >= c.left && (sx + 1).min(w - 1) < c.left + c.w);
                assert!(sy >= c.top && sy + 1 < c.top + c.h);
            }
            let rect = Crop::screen(RECT {
                left: -(w as i32),
                right: 0,
                top: -50,
                bottom: h as i32 - 50,
            })
            .unwrap();
            assert_eq!(rect.left, c.left as i32 - w as i32);
            assert_eq!(rect.top, c.top as i32 - 50);
        }
        assert!(Crop::new(799, 450).is_none());
    }
    #[test]
    fn packet_keeps_original_rgba_without_second_header() {
        let t = target();
        let now = Instant::now();
        let c = t.crop;
        let mut raw = vec![0; (c.w * c.h * 4) as usize];
        assert!(t.sample(now, t.rect(), &raw).unwrap().bytes.is_none());
        // A minimum-count heading at the bottom, with odd x and y parity.
        for i in 0..130 {
            let x = 2171 + 2 * (i % 65);
            let y = 1237 + 2 * (i / 65);
            let k = (4 * ((y - c.top) * c.w + x - c.left)) as usize;
            raw[k..k + 4].copy_from_slice(&[134, 200, 220, 0]);
        }
        let mut sample = t.sample(now, t.rect(), &raw).unwrap();
        sample.convert_to_rgba();
        let packet = sample.bytes.unwrap();
        let fields: Vec<_> = packet[..24]
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(fields, [2560, 1440, 1938, 108, 622, 1294]);
        assert!(t.sample(now, t.rect(), &raw[1..]).is_none());
        for p in raw.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        assert_eq!(&packet[24..], &raw);
    }
    #[test]
    fn strided_shared_packet_matches_legacy_rgba_at_every_pixel() {
        for (w, h) in [
            (800, 450),
            (1280, 720),
            (2554, 1486),
            (3440, 1440),
            (3840, 2160),
        ] {
            let c = Crop::new(w, h).unwrap();
            let t = Target {
                crop: c,
                x: -(w as i32),
                y: -51,
                ..target()
            };
            let mut rect = t.rect();
            rect.left -= 41;
            rect.top -= 9;
            rect.right = t.x + w as i32;
            let stride = (rect.right - rect.left) as usize * 4;
            let mut raw = vec![0; stride * (rect.bottom - rect.top) as usize];
            for (i, p) in raw.chunks_exact_mut(4).enumerate() {
                p.copy_from_slice(&[
                    (i % 61) as u8,
                    (130 + i % 100) as u8,
                    (165 + i % 90) as u8,
                    i as u8,
                ]);
            }
            let now = Instant::now();
            let mut sample = t.sample(now, rect, &raw).unwrap();
            sample.convert_to_rgba();
            let packet = sample.bytes.unwrap();
            let mut legacy = Vec::new();
            for n in [w, h, c.left, c.top, c.w, c.h] {
                legacy.extend_from_slice(&n.to_le_bytes())
            }
            for line in raw.chunks_exact(stride).skip(9) {
                legacy.extend_from_slice(&line[41 * 4..(41 + c.w as usize) * 4]);
            }
            for p in legacy[24..].chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            assert!(packet == legacy);
            rect.left = t.rect().left + 1;
            assert!(t.sample(now, rect, &raw).is_none());
        }
    }
    #[test]
    fn one_request_per_tick_rejects_mismatch_timeout_and_manual_interruption() {
        let s = Scanner::default();
        let gate = UNLOCK | super::super::FEEDING;
        let t = Target {
            crop: Crop::new(800, 450).unwrap(),
            ..target()
        };
        let mut game = super::super::Game {
            hwnd: t.hwnd as HWND,
            pid: t.pid,
            dpi: t.dpi,
            rect: RECT {
                left: t.x,
                top: t.y,
                right: t.x + 800,
                bottom: t.y + 450,
            },
            protected: None,
        };
        let raw = vec![0; (t.crop.w * t.crop.h * 4) as usize];
        let post = |started| {
            s.slot.lock().unwrap().demand = Some(Demand {
                gate,
                target: t,
                started,
                claimed: false,
                result: None,
            })
        };
        assert!(s.request(gate, &game).is_none());
        post(Instant::now() - SHARE_WAIT);
        assert!(s.request(gate, &game).is_none());
        post(Instant::now());
        game.dpi += 1;
        assert!(s.request(gate, &game).is_none());
        game.dpi -= 1;
        assert!(s.request(gate + super::super::EPOCH, &game).is_none());
        assert!(s.request(gate | super::super::SHELL, &game).is_none());
        let req = s.request(gate, &game).unwrap();
        assert!(s.request(gate, &game).is_none());
        s.interrupt();
        post(Instant::now());
        req.finish(Instant::now(), t.rect(), &raw);
        assert!(s
            .slot
            .lock()
            .unwrap()
            .demand
            .as_ref()
            .unwrap()
            .result
            .is_none());
        let req = s.request(gate, &game).unwrap();
        req.finish(Instant::now(), t.rect(), &raw);
        let result = s
            .slot
            .lock()
            .unwrap()
            .demand
            .take()
            .unwrap()
            .result
            .unwrap();
        assert!(result.bytes.is_none());
    }
    #[test]
    fn feedback_requires_a_heading_and_settles_only_once_on_departure() {
        use Outcome::*;
        let mut f = Feedback::default();
        for _ in 0..10 {
            assert!(f
                .update(Error, false, String::new(), "识别失败".into())
                .is_none());
            assert!(f.miss().is_none());
        }
        assert!(f
            .update(Candidate, true, String::new(), "无法确认".into())
            .is_none());
        assert!(f.miss().is_none());
        assert_eq!(
            f.update(Outcome::None, false, String::new(), String::new())
                .as_deref(),
            Some("无法确认")
        );
        assert!(f.miss().is_none());
        f.update(Candidate, true, "A".into(), "单帧 A".into());
        assert_eq!(
            f.update(Candidate, true, "B".into(), "单帧 B".into())
                .as_deref(),
            Some("单帧 A")
        );
        assert_eq!(f.fail(READ_FAILED).as_deref(), Some(READ_FAILED));
        assert!(f.fail(EXPIRED).is_none());
        assert!(f.end().is_none());
    }

    #[test]
    fn one_missed_heading_does_not_repeat_a_result_or_reuse_an_observation() {
        for saved in [true, false] {
            let mut q = Mailbox::default();
            let now = Instant::now();
            let first = q.offer(UNLOCK, target(), now, vec![]).unwrap();
            q.pending.take();
            q.feedback
                .update(Outcome::Candidate, true, "A".into(), "单帧".into());
            if saved {
                assert!(q
                    .feedback
                    .update(Outcome::Saved, true, "A".into(), "成功".into())
                    .is_some());
            }
            q.retire();
            assert!(q.feedback.miss().is_none());
            let next = q.offer(UNLOCK, target(), now + INTERVAL, vec![]).unwrap();
            assert!(next > first + 1);
            assert!(q
                .feedback
                .update(Outcome::Candidate, true, "A".into(), "单帧".into())
                .is_none());
            let result = q.feedback.update(
                if saved {
                    Outcome::Existing
                } else {
                    Outcome::Saved
                },
                true,
                "A".into(),
                "结果".into(),
            );
            assert_eq!(result.is_some(), !saved);
            assert!(q.feedback.end().is_none());
        }
    }

    #[test]
    fn interruption_and_late_frames_have_no_write_or_notice_authority() {
        let mut q = Mailbox::default();
        let now = Instant::now();
        let token = q.offer(UNLOCK, target(), now, vec![1]).unwrap();
        q.current(token, UNLOCK, now).unwrap().bytes.take();
        assert!(q.current(token, UNLOCK, now + MAX_AGE).is_none());
        q.retire();
        assert!(q.retired.is_some());
        assert!(q.current(token, UNLOCK, now).is_none());
        q.feedback
            .update(Outcome::Candidate, true, "A".into(), "单帧".into());
        q.discard();
        assert!(q.retired.is_none());
        assert!(q.feedback.end().is_none());
        q.feedback
            .update(Outcome::Candidate, true, "A".into(), "单帧".into());
        assert!(q
            .feedback
            .update(Outcome::Cancel, false, String::new(), String::new())
            .is_none());
        assert!(q.feedback.end().is_none());
    }

    #[test]
    fn one_slot_take_once_and_expiration_skip_stale_sequence() {
        let t = target();
        let now = Instant::now();
        let mut q = Mailbox::default();
        let first = q.offer(UNLOCK, t, now, vec![5]).unwrap();
        assert!(q.offer(UNLOCK, t, now + INTERVAL, vec![6]).is_none());
        assert_eq!(
            q.current(first, UNLOCK, now).unwrap().bytes.take(),
            Some(vec![5])
        );
        assert_eq!(q.current(first, UNLOCK, now).unwrap().bytes.take(), None);
        assert!(q.current(first, UNLOCK, now + MAX_AGE).is_none());
        let next = q.offer(UNLOCK, t, now + MAX_AGE, vec![7]).unwrap();
        assert!(next > first + 1);
        assert!(q.current(first, UNLOCK, now + MAX_AGE).is_none());
        assert!(q.current(next, UNLOCK, now + MAX_AGE).is_some());
        let after = q.offer(UNLOCK, t, now + MAX_AGE + TTL, vec![8]).unwrap();
        assert!(after > next + 1);
        q.pending.take();
        assert_eq!(
            q.offer(UNLOCK, t, now + MAX_AGE + TTL + INTERVAL, vec![9]),
            Some(after + 1)
        );
    }
    #[test]
    fn a_slow_candidate_allows_a_fresh_pair_before_final_feedback() {
        for recovered in [true, false] {
            let mut f = Feedback::default();
            assert!(f
                .update(Outcome::Expired, true, "A".into(), EXPIRED.into())
                .is_none());
            assert!(f
                .update(Outcome::Candidate, true, "A".into(), "单帧".into())
                .is_none());
            if recovered {
                assert_eq!(
                    f.update(Outcome::Existing, true, "A".into(), "已有记录".into())
                        .as_deref(),
                    Some("已有记录")
                );
            }
            assert!(f.miss().is_none());
            assert_eq!(f.miss().as_deref(), (!recovered).then_some(EXPIRED));
            assert!(f.end().is_none());
        }
    }
    #[test]
    fn storage_receipt_outlives_write_permission_but_never_renews_it() {
        let now = Instant::now();
        let mut q = Mailbox::default();
        let id = q.offer(UNLOCK, target(), now, vec![1]).unwrap();
        let frame = q.current(id, UNLOCK, now).unwrap();
        assert!(!frame.validate());
        frame.bytes.take();
        assert!(!frame.accepts_receipt(now, Outcome::Saved, true));
        assert!(frame.validate());
        assert!(q.current(id, UNLOCK, now + MAX_AGE).is_none());
        assert!(q.offer(UNLOCK, target(), now + MAX_AGE, vec![2]).is_none());
        let frame = q.pending.as_ref().unwrap();
        for outcome in [Outcome::Existing, Outcome::Saved, Outcome::Error] {
            assert!(frame.accepts_receipt(now + MAX_AGE, outcome, true));
            assert!(!frame.accepts_receipt(now + MAX_AGE, outcome, false));
            assert!(!frame.accepts_receipt(now + TTL, outcome, true));
        }
        assert!(!frame.accepts_receipt(now + MAX_AGE, Outcome::Candidate, true));
        assert!(q.expired(now + TTL));
        q.discard();
        assert!(q.pending.is_none());
    }
    #[test]
    fn banner_leaving_during_save_revokes_access_without_spurious_timeout() {
        for (outcome, message) in [(Outcome::Saved, "已录入"), (Outcome::Error, "手账保存失败")]
        {
            let now = Instant::now();
            let mut q = Mailbox::default();
            q.feedback
                .update(Outcome::Candidate, true, "A".into(), "单帧".into());
            let id = q.offer(UNLOCK, target(), now, vec![1]).unwrap();
            let frame = q.current(id, UNLOCK, now).unwrap();
            frame.bytes.take();
            assert!(frame.validate());
            assert!(q.departed(now + INTERVAL).is_none());
            assert!(q.current(id, UNLOCK, now + INTERVAL).is_none());
            assert!(q
                .pending
                .as_ref()
                .unwrap()
                .accepts_receipt(now + MAX_AGE, outcome, true));
            assert_eq!(
                q.feedback
                    .update(outcome, true, "A".into(), message.into())
                    .as_deref(),
                Some(message)
            );
            assert!(q.feedback.end().is_none());
        }
    }
    #[test]
    fn a_missing_storage_reply_still_reports_a_real_timeout() {
        let now = Instant::now();
        let mut q = Mailbox::default();
        q.feedback
            .update(Outcome::Candidate, true, "A".into(), "单帧".into());
        let id = q.offer(UNLOCK, target(), now, vec![1]).unwrap();
        let frame = q.current(id, UNLOCK, now).unwrap();
        frame.bytes.take();
        assert!(frame.validate());
        assert_eq!(q.departed(now + TTL).as_deref(), Some(EXPIRED));
        assert!(q.departed(now + TTL).is_none());
        assert!(q.pending.is_none());
    }
    #[test]
    fn continuous_capture_discards_queued_unlock_and_resumes_with_fresh_frames() {
        let s = Control::default();
        s.update(|_| UNLOCK);
        let now = Instant::now();
        let gate = s.gate.load(SeqCst);
        let id = s
            .scanner
            .slot
            .lock()
            .unwrap()
            .offer(gate, target(), now, vec![1])
            .unwrap();
        assert!(s.begin_capture());
        assert!(!active(s.gate.load(SeqCst)));
        s.end_capture();
        let fresh = s.gate.load(SeqCst);
        assert_ne!(gate, fresh);
        assert!(active(fresh));
        assert!(s
            .scanner
            .slot
            .lock()
            .unwrap()
            .current(id, fresh, now)
            .is_none());
    }
    #[test]
    fn pause_and_resume_cannot_revive_a_queued_crop() {
        let s = Control::default();
        s.update(|_| UNLOCK);
        let now = Instant::now();
        let gate = s.gate.load(SeqCst);
        let id = s
            .scanner
            .slot
            .lock()
            .unwrap()
            .offer(gate, target(), now, vec![1])
            .unwrap();
        assert!(s.pause());
        s.update(|v| v & !COOKING);
        let mut slot = s.scanner.slot.lock().unwrap();
        assert!(slot.pending.is_none());
        assert!(slot.current(id, s.gate.load(SeqCst), now).is_none());
    }
}
