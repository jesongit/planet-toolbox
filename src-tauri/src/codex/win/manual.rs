//! Only the two short visibility changes belong to the window thread.
//! In particular, a blocked COM destructor must never be joined by the UI or Tokio.
use super::*;
use crate::timing::capture::MANUAL_TIMEOUT;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

type Target = (usize, u32);
static FOCUS: AtomicU64 = AtomicU64::new(0);
static LAST_WINDOW: AtomicUsize = AtomicUsize::new(0);
pub(crate) fn track_focus(hwnd: usize) {
    if LAST_WINDOW.swap(hwnd, Ordering::Relaxed) != hwnd {
        FOCUS.fetch_add(1, Ordering::Release);
    }
}
pub(crate) fn focus_generation() -> u64 {
    FOCUS.load(Ordering::Acquire)
}

#[derive(Clone, Copy)]
pub(crate) struct CaptureTrace {
    source: &'static str,
    run: u64,
    round: u32,
    start: Instant,
    focus: u64,
}
impl CaptureTrace {
    pub(crate) fn recording(run: u32, round: u32, start: Instant, focus: u64) -> Self {
        Self {
            source: "alt_w",
            run: run.into(),
            round,
            start,
            focus,
        }
    }
    pub(crate) fn new(source: &'static str, run: u64, round: u32) -> Self {
        Self {
            source,
            run,
            round,
            start: Instant::now(),
            focus: focus_generation(),
        }
    }
    pub(crate) fn action(source: &'static str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self::new(source, NEXT.fetch_add(1, Ordering::Relaxed), 1)
    }
    pub(crate) fn log(self, event: &'static str, reason: &'static str) {
        crate::diagnostics::capture_step(
            self.source,
            self.run,
            self.round,
            event,
            reason,
            self.start.elapsed(),
        );
    }
    pub(crate) fn valid(self, target: Target) -> bool {
        self.focus == focus_generation()
            && unsafe {
                let hwnd = GetForegroundWindow();
                let mut pid = 0;
                hwnd as usize == target.0
                    && GetWindowThreadProcessId(hwnd, &mut pid) != 0
                    && pid == target.1
            }
    }
}

#[derive(Debug)]
pub(crate) struct CaptureError {
    pub(crate) reason: &'static str,
    pub(crate) message: String,
}
impl CaptureError {
    fn new(reason: &'static str, message: &str) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }
    fn from_native(error: &'static str) -> Self {
        let reason = match error {
            FOREGROUND => "focus_lost",
            OBSCURED => "obscured",
            OFFSCREEN => "offscreen",
            MOVED => "moved",
            _ => "capture_failed",
        };
        // The obstruction snapshot is local to the calling thread.
        Self {
            reason,
            message: explain(error).into_owned(),
        }
    }
    fn timeout() -> Self {
        Self::new("capture_timeout", "截图超时，已放弃本次画面，请重试")
    }
    fn unavailable() -> Self {
        Self::new("worker_failed", "截图任务启动失败，请重试")
    }
}

type Frame = Result<Vec<u8>, CaptureError>;

// Both the waiter and native thread own the single slot. If the deadline wins,
// never start a replacement on top of an unresponsive driver call.
#[derive(Default)]
struct Gate {
    busy: AtomicBool,
    timed_out: AtomicBool,
}
struct Permit(Arc<Gate>);
impl Gate {
    fn take(self: &Arc<Self>) -> Result<Arc<Permit>, CaptureError> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(if self.timed_out.load(Ordering::Acquire) {
                CaptureError::new("worker_stalled", "截图服务仍未响应，请重启工具箱")
            } else {
                CaptureError::new("capture_busy", "正在截图，请稍后重试")
            });
        }
        Ok(Arc::new(Permit(self.clone())))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.timed_out.store(false, Ordering::Release);
        self.0.busy.store(false, Ordering::Release);
    }
}

async fn supervised(
    permit: &Arc<Permit>,
    trace: CaptureTrace,
    budget: Duration,
    run: impl FnOnce() -> Frame + Send + 'static,
) -> Frame {
    if trace.start.elapsed() >= budget {
        trace.log("timeout", "prepare_ui");
        return Err(CaptureError::timeout());
    }
    let probe = Arc::new(capture_watch::Probe::default());
    let worker_probe = probe.clone();
    let worker_permit = permit.clone();
    let (send, recv) = oneshot::channel();
    std::thread::Builder::new()
        .name("manual-capture".into())
        .spawn(move || {
            let _hold = worker_permit;
            capture_watch::attach_manual(worker_probe);
            if send.is_closed() || trace.start.elapsed() >= budget {
                return;
            }
            let frame = run();
            if send.send(frame).is_err() {
                trace.log("recovered", "late_frame_discarded");
            }
        })
        .map_err(|_| CaptureError::unavailable())?;
    let left = budget.saturating_sub(trace.start.elapsed());
    match tokio::time::timeout(left, recv).await {
        Ok(result) if trace.start.elapsed() < budget => {
            result.unwrap_or_else(|_| Err(CaptureError::unavailable()))
        }
        _ => {
            permit.0.timed_out.store(true, Ordering::Release);
            trace.log("timeout", probe.current());
            Err(CaptureError::timeout())
        }
    }
}

fn read(target: Target, trace: CaptureTrace) -> Frame {
    let (handle, pid) = target;
    let game = handle as HWND;
    let _capture = capture_watch::stage("manual_read");
    trace.log("progress", "worker_started");
    let result = (|| unsafe {
        if !trace.valid(target) {
            return Err(FOREGROUND);
        }
        if !capture_watch::flush_compositor() {
            return Err(FAILED);
        }
        let rect = {
            let _check = capture_watch::stage("check_client");
            visible_client(game, pid)?
        };
        if trace.start.elapsed() >= MANUAL_TIMEOUT || !trace.valid(target) {
            return Err(FOREGROUND);
        }
        trace.log("progress", "read_started");
        let data = read_screen(game, pid, rect, || {
            trace.valid(target) && trace.start.elapsed() < MANUAL_TIMEOUT
        })?;
        let _check = capture_watch::stage("recheck_client");
        if !trace.valid(target) {
            return Err(FOREGROUND);
        }
        if EqualRect(&rect, &visible_client(game, pid)?) == 0 {
            return Err(MOVED);
        }
        Ok(data)
    })();
    result.map_err(CaptureError::from_native)
}

struct HiddenPanel {
    _overlay: island::Hidden,
    panel: Option<usize>,
    revision: u64,
}
impl HiddenPanel {
    // Construct and release only in main-thread callbacks.
    unsafe fn hide(window: &WebviewWindow) -> Self {
        let overlay = island::hide_for_capture();
        let panel = window
            .hwnd()
            .ok()
            .filter(|w| {
                IsIconic(w.0) == 0 && IsWindowVisible(w.0) != 0 && ShowWindow(w.0, SW_HIDE) != 0
            })
            .map(|w| w.0 as usize);
        Self {
            _overlay: overlay,
            panel,
            revision: crate::PANEL_REVISION.load(Ordering::Relaxed),
        }
    }
    unsafe fn restore(self, window: &WebviewWindow) {
        // An intervening Alt+Q, close or tray action owns the new visibility.
        if self.panel.is_some() && self.revision == crate::PANEL_REVISION.load(Ordering::Relaxed) {
            if let Ok(w) = window.hwnd() {
                if Some(w.0 as usize) == self.panel
                    && IsIconic(w.0) == 0
                    && IsWindowVisible(w.0) == 0
                {
                    ShowWindow(w.0, SW_SHOWNA);
                }
            }
        }
    }
}

pub(crate) async fn capture_frame(
    window: &WebviewWindow,
    target: Target,
    trace: CaptureTrace,
) -> Frame {
    static GATE: std::sync::OnceLock<Arc<Gate>> = std::sync::OnceLock::new();
    let slot = GATE
        .get_or_init(Default::default)
        .take()
        .inspect_err(|e| trace.log("rejected", e.reason))?;
    let (send, recv) = oneshot::channel();
    let ui = window.clone();
    window
        .run_on_main_thread(move || {
            if send.is_closed() || !trace.valid(target) {
                let _ = send.send(Err(CaptureError::from_native(FOREGROUND)));
                return;
            }
            let hidden = unsafe { HiddenPanel::hide(&ui) };
            trace.log("progress", "prepared");
            tauri::async_runtime::spawn(async move {
                let result =
                    supervised(&slot, trace, MANUAL_TIMEOUT, move || read(target, trace)).await;
                let main = ui.clone();
                let _ = ui.run_on_main_thread(move || {
                    unsafe { hidden.restore(&main) };
                    let result = result.and_then(|bytes| {
                        if trace.start.elapsed() >= MANUAL_TIMEOUT {
                            trace.log("timeout", "restore_ui");
                            Err(CaptureError::timeout())
                        } else if !trace.valid(target) {
                            Err(CaptureError::from_native(FOREGROUND))
                        } else {
                            Ok(bytes)
                        }
                    });
                    drop(slot);
                    let _ = send.send(result);
                });
            });
        })
        .map_err(|_| {
            trace.log("failed", "prepare_dispatch_failed");
            CaptureError::unavailable()
        })?;
    let result = recv
        .await
        .unwrap_or_else(|_| Err(CaptureError::unavailable()));
    match &result {
        Ok(_) => trace.log("progress", "frame_ready"),
        Err(e) if e.reason == "focus_lost" => trace.log("cancelled", e.reason),
        Err(e) if e.reason != "capture_timeout" => trace.log("failed", e.reason),
        _ => {}
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn blocked_read_leaves_message_pump_free_rejects_reentry_and_discards_late_bytes() {
        // Run the actual supervisor on a single-thread executor, alongside an
        // isolated Win32 queue. No real window, global shortcut or game input.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            const PING: u32 = WM_APP + 310;
            let mut message = MSG::default();
            let owner = unsafe {
                PeekMessageW(&mut message, null_mut(), PING, PING, PM_NOREMOVE);
                windows_sys::Win32::System::Threading::GetCurrentThreadId()
            };
            let gate = Arc::new(Gate::default());
            let worker = gate.clone();
            let (release, stuck) = mpsc::channel();
            let task = tokio::spawn(async move {
                let permit = worker.take().unwrap();
                let trace = CaptureTrace::new("alt_w", 1, 1);
                supervised(&permit, trace, Duration::from_millis(300), move || {
                    let _step = capture_watch::stage("wgc_close_session");
                    assert_ne!(unsafe { PostThreadMessageW(owner, PING, 1, 0) }, 0);
                    stuck.recv_timeout(Duration::from_secs(4)).unwrap();
                    Ok(vec![1, 2, 3])
                })
                .await
            });
            // Simulate a panel/notification action arriving with capture in flight.
            let deadline = Instant::now() + Duration::from_secs(2);
            while unsafe { PeekMessageW(&mut message, null_mut(), PING, PING, PM_REMOVE) } == 0 {
                assert!(Instant::now() < deadline);
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            assert_eq!(message.wParam, 1);
            assert!(!task.is_finished());
            assert_eq!(gate.take().err().unwrap().reason, "capture_busy");
            let result = task.await.unwrap();
            assert_eq!(result.unwrap_err().reason, "capture_timeout");
            for _ in 0..30 {
                assert_eq!(gate.take().err().unwrap().reason, "worker_stalled");
            }
            release.send(()).unwrap();
            let permit = loop {
                if let Ok(v) = gate.take() {
                    break v;
                }
                assert!(Instant::now() < deadline);
                tokio::time::sleep(Duration::from_millis(2)).await;
            };
            let trace = CaptureTrace::new("alt_s", 2, 1);
            let fresh = supervised(&permit, trace, MANUAL_TIMEOUT, || Ok(vec![9]))
                .await
                .unwrap();
            assert_eq!(fresh, [9]);
        });
    }

    #[test]
    fn expired_capture_never_starts_or_returns_pixels() {
        let gate = Arc::new(Gate::default());
        let permit = gate.take().unwrap();
        let mut trace = CaptureTrace::new("alt_s", 3, 1);
        trace.start -= MANUAL_TIMEOUT;
        let result =
            tauri::async_runtime::block_on(supervised(&permit, trace, MANUAL_TIMEOUT, || {
                panic!("expired request must not read the desktop")
            }));
        assert_eq!(result.unwrap_err().reason, "capture_timeout");
    }
}
