//! Summarize observations from this run. A check never starts a game query.
use super::{environment, Metrics};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    io,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Mutex, OnceLock,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Environment {
    arch: &'static str,
    windows: Option<[u32; 3]>,
    elevated: Option<bool>,
    build: Option<&'static str>,
    game_version: Option<[u16; 4]>,
}

static BUILD: OnceLock<Option<String>> = OnceLock::new();
static SYSTEM: OnceLock<Environment> = OnceLock::new();

fn build_id() -> io::Result<String> {
    // The verified OS image path also works after moving/renaming a running EXE.
    let mut file = crate::update::running_image()?;
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest)?;
    Ok(format!("{:X}", digest.finalize())[..12].to_owned())
}

// Only run the initial disk/token checks on background threads.
pub(super) fn system() -> Environment {
    *SYSTEM.get_or_init(|| Environment {
        arch: std::env::consts::ARCH,
        windows: environment::windows_version(),
        elevated: environment::elevated(),
        build: BUILD.get_or_init(|| build_id().ok()).as_deref(),
        game_version: None,
    })
}

impl Environment {
    pub(super) fn with_game(mut self, version: Option<[u16; 4]>) -> Self {
        self.game_version = version;
        self
    }
}

pub(super) fn cached_environment(m: &Metrics) -> Option<Environment> {
    SYSTEM
        .get()
        .map(|env| env.with_game(m.runtime.get().and_then(|log| log.version())))
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Failure {
    step: &'static str,
    win32: Option<u32>,
    pub(super) cause: &'static str,
    pub(super) consecutive: u64,
    pub(super) unix_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) call_us: Option<u64>,
}

fn cause(step: &'static str, code: Option<u32>) -> &'static str {
    match (step, code) {
        (_, None) => step,
        (_, Some(5)) => "access_denied",
        (_, Some(6)) => "invalid_handle",
        (_, Some(87)) => "invalid_parameter",
        (_, Some(299)) => "partial_copy",
        ("process_snapshot" | "module_snapshot", Some(24)) => "snapshot_length",
        ("query_path", Some(122 | 206)) => "path_too_long",
        _ => "system_error",
    }
}

#[derive(Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    #[default]
    NoSample,
    Failed,
    Recovered,
    Disabled,
}

#[derive(Default)]
struct Latest {
    state: State,
    failure: Option<Failure>,
    last_attempt: u64,
    history: History,
}

// Only the numeric summary crosses the serialization boundary. A process ID is
// an in-memory hint, never the identity of a user or an assertion of restart.
#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Access {
    image_index: u64,
    read_this_run: bool,
    read_this_image: bool,
    snapshot_ok: Option<bool>,
    snapshot_us: Option<u64>,
    first_failure_ms: Option<u64>,
    since_seen_ms: Option<u64>,
    since_start_ms: Option<u64>,
}

#[derive(Default)]
struct History {
    pid: u32,
    first_seen: u64,
    created: Option<u64>,
    verified_id: u64,
    access: Access,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl History {
    fn select(&mut self, pid: u32, id: u64, seen: u64) {
        let image_index = self.access.image_index.saturating_add(1);
        let read_this_run = self.access.read_this_run;
        *self = Self {
            pid,
            first_seen: seen,
            verified_id: id,
            access: Access {
                image_index,
                read_this_run,
                ..Access::default()
            },
            ..Self::default()
        };
    }

    fn snapshot(&mut self, ok: bool, us: u64, at: u64) -> bool {
        let a = &mut self.access;
        let changed = a.snapshot_ok != Some(ok);
        a.snapshot_us = Some(us);
        a.snapshot_ok = Some(ok);
        if !ok && a.first_failure_ms.is_none() {
            a.first_failure_ms = Some(at);
            a.since_seen_ms = at.checked_sub(self.first_seen);
            a.since_start_ms = self.created.and_then(|t| at.checked_sub(t));
        }
        changed
    }
}

#[derive(Default)]
pub(super) struct Tracker {
    next: AtomicU64,
    latest: Mutex<Latest>,
}

impl Tracker {
    pub(super) fn next_attempt(&self) -> u64 {
        self.next.fetch_add(1, Relaxed) + 1
    }
    pub(super) fn verified(&self, id: u64, pid: u32) -> bool {
        let mut state = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        if pid == 0 || id < state.history.verified_id || id < state.last_attempt {
            return false;
        }
        if state.history.pid != pid {
            state.history.select(pid, id, now_ms());
            state.failure = None;
            state.state = State::NoSample;
        } else {
            state.history.verified_id = id;
        }
        true
    }

    #[cfg(any(local_module, test))]
    pub(super) fn created(&self, id: u64, pid: u32, created_ms: u64) {
        let mut state = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        let h = &mut state.history;
        if pid == 0 || h.pid != pid || id != h.verified_id || created_ms > now_ms() {
            return;
        }
        let replaced = h.created.is_some_and(|old| old != created_ms) || created_ms > h.first_seen;
        if replaced {
            let (ok, us) = (h.access.snapshot_ok, h.access.snapshot_us);
            h.select(pid, id, now_ms());
            h.access.snapshot_ok = ok;
            h.access.snapshot_us = us;
        }
        h.created = Some(created_ms);
        h.access.since_start_ms = h
            .access
            .first_failure_ms
            .and_then(|t| t.checked_sub(created_ms));
        if replaced {
            state.failure = None;
            state.state = State::NoSample;
        }
    }

    #[cfg(any(local_module, test))]
    pub(super) fn snapshot_ok(&self, id: u64, us: u64) -> Option<Access> {
        let mut state = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        let h = &mut state.history;
        if h.verified_id != id || !h.snapshot(true, us, now_ms()) {
            return None;
        }
        Some(h.access)
    }

    pub(super) fn fail(
        &self,
        id: u64,
        step: &'static str,
        code: Option<u32>,
        call_us: Option<u64>,
    ) -> (Failure, Option<Access>) {
        let mut latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        let consecutive = latest
            .failure
            .filter(|last| {
                last.step == step
                    && last.win32 == code
                    && id == latest.last_attempt.saturating_add(1)
            })
            .map_or(1, |last| last.consecutive.saturating_add(1));
        let failure = Failure {
            step,
            win32: code,
            cause: cause(step, code),
            consecutive,
            unix_ms: now_ms(),
            call_us,
        };
        if id < latest.history.verified_id || id < latest.last_attempt {
            return (failure, None);
        }
        let h = &mut latest.history;
        let access = if id == h.verified_id && h.pid != 0 {
            if let ("module_snapshot", Some(us)) = (step, call_us) {
                h.snapshot(false, us, failure.unix_ms);
            }
            Some(h.access)
        } else {
            None
        };
        latest.state = State::Failed;
        latest.failure = Some(failure);
        latest.last_attempt = id;
        (failure, access)
    }
    // Only actual successful reads can signal recovery. Opening settings or checking
    // bindings does not establish that the game could be read.
    pub(super) fn observe(&self, action: &str) -> bool {
        // Later, distinct outcomes must supersede a previous access denial. The UI's
        // generic enhanced_access event is already covered by the native failure.
        let other = match action {
            "enhanced_missing" => Some("game_missing"),
            "enhanced_multiple" => Some("multiple_games"),
            "enhanced_loading" => Some("game_loading"),
            "enhanced_layout" => Some("game_layout"),
            "enhanced_world" => Some("world_pending"),
            "enhanced_profile" => Some("player_pending"),
            "enhanced_incomplete" => Some("read_incomplete"),
            _ => None,
        };
        if let Some(step) = other {
            self.fail(self.next.load(Relaxed), step, None, None);
            return false;
        }
        let state = match action {
            "enhanced_master_pending" => State::NoSample,
            "enhanced_master_off" | "enhanced_disabled" => State::Disabled,
            "enhanced_ready"
            | "enhanced_watch_stable"
            | "enhanced_preview"
            | "enhanced_home"
            | "enhanced_visit"
            | "enhanced_done" => State::Recovered,
            _ => return false,
        };
        let mut latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        let was_failed = latest.state == State::Failed;
        latest.state = state;
        latest.failure = None;
        if state == State::Recovered {
            latest.history.access.read_this_run = true;
            if latest.history.pid != 0 {
                latest.history.access.read_this_image = true;
            }
        }
        was_failed
    }
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Report {
    #[serde(flatten)]
    environment: Environment,
    access: Access,
    state: State,
    failure: Option<Failure>,
}

pub(super) fn inspect(m: &Metrics) -> Report {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Relaxed);
    let start = Instant::now();
    let record = |event: &'static str, reason: &'static str, report: Option<Report>| {
        let elapsed = start.elapsed().as_millis() as u64;
        if let Some(log) = m.runtime.get() {
            log.inspection(id, event, reason, elapsed, report);
        }
        if m.active.load(super::Acquire) {
            m.record_step(
                &m.journal_events,
                event,
                json!({
                    "run_id": id, "stage": "environment", "event": event,
                    "reason": reason, "elapsed_ms": elapsed, "report": report
                }),
            );
        }
    };
    record("start", "environment_requested", None);
    if let Some(log) = m.runtime.get() {
        log.flush();
    }
    let environment = system().with_game(m.runtime.get().and_then(|log| log.version()));
    let report = {
        let latest = m.diagnosis.latest.lock().unwrap_or_else(|e| e.into_inner());
        Report {
            environment,
            access: latest.history.access,
            state: latest.state,
            failure: latest.failure,
        }
    };
    let partial = environment.windows.is_none()
        || environment.elevated.is_none()
        || environment.build.is_none();
    record(
        "complete",
        if partial {
            "environment_partial"
        } else {
            "environment_checked"
        },
        Some(report),
    );
    report
}
