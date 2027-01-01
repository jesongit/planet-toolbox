//! Small, local operational log. Independent of the opt-in Debug sampler and its files.
use super::{storage::RuntimeLogs, *};
use std::{borrow::Cow, sync::atomic::AtomicU32};

const WINDOW: Duration = Duration::from_secs(30);

#[derive(Serialize)]
struct Row {
    unix_ms: u64,
    version: &'static str,
    run_id: u64,
    stage: &'static str,
    event: &'static str,
    reason: Cow<'static, str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    win32: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cause: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    consecutive: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    environment: Option<diagnosis::Environment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<Box<diagnosis::Report>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    access: Option<diagnosis::Access>,
    elapsed_ms: u64,
    count: u64,
}
impl Row {
    fn new(
        run_id: u64,
        stage: &'static str,
        event: &'static str,
        reason: impl Into<Cow<'static, str>>,
        elapsed_ms: u64,
    ) -> Self {
        Self {
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            version: env!("CARGO_PKG_VERSION"),
            run_id,
            stage,
            event,
            reason: reason.into(),
            win32: None,
            cause: None,
            consecutive: None,
            environment: None,
            report: None,
            call_us: None,
            access: None,
            elapsed_ms,
            count: 1,
        }
    }
}

enum Command {
    Record(Row),
    // Never serialized. Only the verified local image reaches the file-version reader.
    Image(u32, PathBuf),
    Flush(mpsc::Sender<()>),
    Stop,
}
pub(super) struct Log {
    send: mpsc::SyncSender<Command>,
    failed: Arc<AtomicBool>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    last_pid: AtomicU32,
    version: Arc<Mutex<(u32, Option<[u16; 4]>)>>,
}
impl Log {
    pub(super) fn start(root: Option<PathBuf>) -> Self {
        let (send, receive) = mpsc::sync_channel(128);
        let failed = Arc::new(AtomicBool::new(false));
        let error = failed.clone();
        let version = Arc::new(Mutex::new((0, None)));
        let observed = version.clone();
        let worker = root.and_then(|path| {
            thread::Builder::new()
                .name("runtime-log".into())
                .spawn(move || run(path, receive, &error, &observed))
                .ok()
        });
        if worker.is_none() {
            failed.store(true, Release);
        }
        Self {
            send,
            failed,
            worker: Mutex::new(worker),
            last_pid: AtomicU32::new(0),
            version,
        }
    }
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Acquire)
    }
    pub(super) fn observe_image(&self, pid: u32, path: &std::path::Path) {
        if pid == 0 || self.last_pid.swap(pid, Relaxed) == pid {
            return;
        }
        if self
            .send
            .try_send(Command::Image(pid, path.to_owned()))
            .is_err()
        {
            let _ = self.last_pid.compare_exchange(pid, 0, Relaxed, Relaxed);
        }
    }
    pub(super) fn version(&self) -> Option<[u16; 4]> {
        let (pid, version) = *self.version.lock().unwrap_or_else(|e| e.into_inner());
        version.filter(|_| self.last_pid.load(Relaxed) == pid)
    }
    pub(super) fn inspection(
        &self,
        id: u64,
        event: &'static str,
        reason: &'static str,
        elapsed: u64,
        report: Option<diagnosis::Report>,
    ) {
        let mut row = Row::new(id, "environment", event, reason, elapsed);
        row.report = report.map(Box::new);
        let _ = self.send.try_send(Command::Record(row));
    }
    pub(super) fn access_boundary(&self, id: u64, action: &str, elapsed: u64) {
        let reason = match action {
            "enhanced_master_off" | "enhanced_disabled" | "enhanced_master_pending" => {
                "access_reset"
            }
            _ => "access_recovered",
        };
        self.record(id, "environment", "complete", reason, elapsed);
    }
    #[cfg(any(local_module, test))]
    pub(super) fn snapshot_ok(&self, id: u64, elapsed: u64, access: diagnosis::Access) {
        let mut row = Row::new(id, "environment", "complete", "snapshot_ok", elapsed);
        row.access = Some(access);
        let _ = self.send.try_send(Command::Record(row));
    }
    pub(super) fn game_query_error(
        &self,
        query: GameQuery<'_>,
        step: &'static str,
        code: Option<u32>,
        elapsed: u64,
        failure: Option<diagnosis::Failure>,
        access: Option<diagnosis::Access>,
    ) {
        let mut row = Row::new(query.id, query.stage, "failed", step, elapsed);
        row.win32 = code;
        if let Some(failure) = failure {
            row.unix_ms = failure.unix_ms;
            row.cause = Some(failure.cause);
            row.consecutive = Some(failure.consecutive);
            row.call_us = failure.call_us;
            row.access = access;
        }
        let _ = self.send.try_send(Command::Record(row));
    }
    pub(super) fn record(
        &self,
        id: u64,
        stage: &'static str,
        event: &'static str,
        reason: &'static str,
        elapsed: u64,
    ) {
        let _ = self
            .send
            .try_send(Command::Record(Row::new(id, stage, event, reason, elapsed)));
    }
    // Called only after the journal allowlist. No names, payloads, progress or browsing history.
    pub(super) fn journal(
        &self,
        id: u64,
        stage: &'static str,
        event: &'static str,
        action: &str,
        elapsed: u64,
    ) {
        let keep = matches!(stage, "logs" | "environment")
            || event == "failed"
            || (event == "stop"
                && matches!(
                    stage,
                    "enhanced" | "account" | "qq" | "tracking_access" | "rollback"
                ))
            || matches!(
                action,
                "enhanced_master_pending"
                    | "enhanced_master_switch"
                    | "enhanced_disabled"
                    | "enhanced_ready"
                    | "enhanced_qq_verified"
                    | "enhanced_qq_offline"
                    | "enhanced_qq_unbound"
                    | "enhanced_read_start"
                    | "enhanced_read_manual"
                    | "enhanced_read_retry"
                    | "enhanced_identity_fallback"
                    | "enhanced_sync"
                    | "enhanced_saved"
                    | "enhanced_done"
                    | "account_loaded"
                    | "daily_failed"
                    | "reminder_failed"
                    | "schedule_failed"
                    | "journal_failed"
                    | "unreadable"
            );
        if keep {
            let _ = self.send.try_send(Command::Record(Row::new(
                id,
                stage,
                event,
                action.to_owned(),
                elapsed,
            )));
        }
    }
    // Only the directory command's blocking task and orderly shutdown wait for the writer.
    pub(super) fn flush(&self) {
        let (ack, done) = mpsc::channel();
        if self.send.try_send(Command::Flush(ack)).is_ok() {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
    }
    pub(super) fn stop(&self) {
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = self.send.send(Command::Stop);
            let _ = worker.join();
        }
    }
}

fn run(
    root: PathBuf,
    receive: mpsc::Receiver<Command>,
    failed: &AtomicBool,
    version: &Mutex<(u32, Option<[u16; 4]>)>,
) {
    let mut logs = None;
    let mut write = |row: &Row| {
        let result = (|| -> std::io::Result<()> {
            let mut line = serde_json::to_vec(row)?;
            line.push(b'\n');
            if logs.is_none() {
                logs = Some(RuntimeLogs::new(&root)?);
            }
            logs.as_mut().unwrap().write(&line)
        })();
        failed.store(result.is_err(), Release);
        if result.is_err() {
            logs = None;
        }
    };
    let started = Instant::now();
    let mut startup = Row::new(0, "app", "start", "startup", 0);
    let mut current = diagnosis::system();
    startup.environment = Some(current);
    write(&startup);
    let mut window = Instant::now();
    let mut pending = Vec::<Row>::new();
    loop {
        let message = receive.recv_timeout(WINDOW.saturating_sub(window.elapsed()));
        // Keep the first occurrence immediately. Each later summary counts only additional
        // occurrences, with the last timestamp and run ID. Never merge across recovery.
        let boundary = match &message {
            Ok(Command::Record(row)) => {
                row.event == "recovered"
                    || matches!(row.stage, "logs" | "environment")
                    || matches!(
                        row.reason.as_ref(),
                        "enhanced_master_pending"
                            | "enhanced_disabled"
                            | "enhanced_ready"
                            | "enhanced_sync"
                    )
            }
            _ => true,
        };
        if boundary || window.elapsed() >= WINDOW || pending.len() >= 128 {
            pending.sort_unstable_by_key(|row| row.unix_ms);
            for row in pending.drain(..).filter(|row| row.count > 0) {
                write(&row);
            }
            window = Instant::now();
        }
        match message {
            Ok(Command::Image(pid, path)) => {
                let before = Instant::now();
                let value = environment::file_version(&path);
                *version.lock().unwrap_or_else(|e| e.into_inner()) = (pid, value);
                current = current.with_game(value);
                let reason = if value.is_some() {
                    "game_version"
                } else {
                    "game_version_unknown"
                };
                let mut row = Row::new(
                    0,
                    "environment",
                    "complete",
                    reason,
                    before.elapsed().as_millis() as u64,
                );
                row.environment = Some(current);
                write(&row);
            }
            Ok(Command::Record(mut row)) => {
                if row.stage == "game_access" || row.reason == "snapshot_ok" {
                    row.environment = Some(current);
                }
                if boundary {
                    write(&row);
                } else if let Some(last) = pending.iter_mut().find(|r| {
                    r.stage == row.stage
                        && r.event == row.event
                        && r.reason == row.reason
                        && r.win32 == row.win32
                }) {
                    if row.consecutive == Some(1) {
                        if last.count > 0 {
                            write(last);
                        }
                        write(&row);
                        row.count = 0;
                    } else {
                        row.count += last.count;
                    }
                    *last = row;
                } else {
                    write(&row);
                    row.count = 0;
                    pending.push(row);
                }
            }
            Ok(Command::Flush(ack)) => {
                let _ = ack.send(());
            }
            Err(RecvTimeoutError::Timeout) => (),
            Err(RecvTimeoutError::Disconnected) | Ok(Command::Stop) => break,
        }
    }
    write(&Row::new(
        0,
        "app",
        "stop",
        "shutdown",
        started.elapsed().as_millis() as u64,
    ));
}
