//! Mark calls on their own thread. The watchdog never takes a capture or UI lock.
use crate::{
    diagnostics,
    timing::capture::{MANUAL_TIMEOUT, STALL_POLL},
};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::Instant,
};
use tauri::AppHandle;
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
struct Phase {
    name: &'static str,
    since: Instant,
    reported: bool,
}
#[derive(Default)]
pub(super) struct Probe(Mutex<Option<Phase>>);
impl Probe {
    pub(super) fn current(&self) -> &'static str {
        self.0.lock().unwrap().map_or("worker_start", |p| p.name)
    }
    fn overdue(&self, now: Instant) -> Option<Phase> {
        let mut state = self.0.lock().unwrap();
        let p = state.as_mut()?;
        if p.reported || now.saturating_duration_since(p.since) < MANUAL_TIMEOUT {
            return None;
        }
        p.reported = true;
        Some(*p)
    }
}

struct Worker {
    probe: Arc<Probe>,
    source: &'static str,
    id: u64,
}
impl Worker {
    fn background() -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let source = match std::thread::current().name() {
            Some("experience") => "wgc_realtime",
            Some("auto-unlock") => "wgc_unlock",
            Some("cooking") => "wgc_cooking",
            Some("shop-buy") => "wgc_shop",
            _ => "capture_worker",
        };
        let worker = Arc::new(Self {
            probe: Arc::default(),
            source,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        });
        let mut workers = WORKERS.lock().unwrap();
        workers.retain(|w| w.strong_count() != 0);
        workers.push(Arc::downgrade(&worker));
        worker
    }
    fn log(&self, event: &'static str, p: Phase) {
        diagnostics::capture_step(self.source, self.id, 0, event, p.name, p.since.elapsed());
    }
}
static WORKERS: Mutex<Vec<Weak<Worker>>> = Mutex::new(Vec::new());
thread_local! {
    static WORKER: RefCell<Option<Arc<Worker>>> = const { RefCell::new(None) };
}

// A one-shot manual thread has its own deadline, so it is not polled a second time.
pub(super) fn attach_manual(probe: Arc<Probe>) {
    WORKER.with(|w| {
        w.replace(Some(Arc::new(Worker {
            probe,
            source: "manual",
            id: 0,
        })))
    });
}

pub(super) struct Guard {
    worker: Arc<Worker>,
    previous: Option<Phase>,
}
pub(super) fn stage(name: &'static str) -> Guard {
    let worker = WORKER.with(|w| {
        w.borrow_mut()
            .get_or_insert_with(Worker::background)
            .clone()
    });
    let previous = worker.probe.0.lock().unwrap().replace(Phase {
        name,
        since: Instant::now(),
        reported: false,
    });
    Guard { worker, previous }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let last = std::mem::replace(&mut *self.worker.probe.0.lock().unwrap(), self.previous);
        if let Some(p) = last.filter(|p| p.reported) {
            self.worker.log("recovered", p);
        }
    }
}

fn check_stalls() {
    let now = Instant::now();
    let workers: Vec<_> = WORKERS
        .lock()
        .unwrap()
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    for w in workers {
        if let Some(p) = w.probe.overdue(now) {
            w.log("stalled", p);
        }
    }
}

pub(crate) fn flush_compositor() -> bool {
    let _step = stage("dwm_flush");
    unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() >= 0 }
}

// Called only during process shutdown, after all tasks were interrupted.
// Allow pending input releases to finish, but do not join a stalled capture.
pub(crate) fn finish_worker<T>(
    worker: std::thread::JoinHandle<T>,
    source: &'static str,
) -> Option<std::thread::Result<T>> {
    let start = Instant::now();
    while !worker.is_finished() {
        if start.elapsed() >= crate::timing::capture::EXIT_GRACE {
            diagnostics::capture_step(source, 0, 0, "timeout", "shutdown_wait", start.elapsed());
            return None;
        }
        std::thread::sleep(crate::timing::capture::WGC_POLL);
    }
    Some(worker.join())
}

// Never queue a second ping while the UI owes us a reply.
pub(crate) fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut id = 0;
        loop {
            tokio::time::sleep(STALL_POLL).await;
            check_stalls();
            id += 1;
            let start = Instant::now();
            let (send, mut recv) = oneshot::channel();
            if app
                .run_on_main_thread(move || {
                    let _ = send.send(());
                })
                .is_err()
            {
                return;
            }
            let mut reported = false;
            loop {
                match tokio::time::timeout(STALL_POLL, &mut recv).await {
                    Ok(Ok(())) => break,
                    Ok(Err(_)) => return,
                    Err(_) => check_stalls(),
                }
                if !reported && start.elapsed() >= MANUAL_TIMEOUT {
                    reported = true;
                    diagnostics::capture_step(
                        "ui",
                        id,
                        0,
                        "stalled",
                        "message_loop",
                        start.elapsed(),
                    );
                }
            }
            if reported {
                diagnostics::capture_step(
                    "ui",
                    id,
                    0,
                    "recovered",
                    "message_loop",
                    start.elapsed(),
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shutdown_wait_is_bounded_when_worker_cannot_return() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || rx.recv_timeout(std::time::Duration::from_secs(5)));
        assert!(finish_worker(thread, "wgc_shop").is_none());
        let _ = tx.send(());
        let thread = std::thread::spawn(|| 42);
        assert_eq!(finish_worker(thread, "wgc_cooking").unwrap().unwrap(), 42);
    }
    #[test]
    fn worker_stall_reports_once_and_restores_outer_stage() {
        let _outer = stage("outer");
        let inner = stage("wgc_close_session");
        let probe = inner.worker.probe.clone();
        let now = Instant::now();
        assert!(probe.overdue(now).is_none());
        assert_eq!(
            probe.overdue(now + MANUAL_TIMEOUT).unwrap().name,
            "wgc_close_session"
        );
        assert!(probe.overdue(now + MANUAL_TIMEOUT * 2).is_none());
        drop(inner);
        assert_eq!(probe.current(), "outer");
    }
}
