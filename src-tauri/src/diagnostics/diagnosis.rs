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
    pub(super) fn changed_image(&self) {
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Latest::default();
    }
    pub(super) fn fail(&self, id: u64, step: &'static str, code: Option<u32>) -> Failure {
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
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        };
        *latest = Latest {
            state: State::Failed,
            failure: Some(failure),
            last_attempt: id,
        };
        failure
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
            self.fail(self.next.load(Relaxed), step, None);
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
        *latest = Latest {
            state,
            ..Latest::default()
        };
        was_failed
    }
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Report {
    #[serde(flatten)]
    environment: Environment,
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
