//! One opt-in session. The local Debug writer and its preference are never touched.
use super::*;
use crate::timing::diagnostic_upload as pace;
mod report;
#[cfg(test)]
mod tests;
mod transport;
pub(super) use report::Source;
use report::{Capture, Event};

#[derive(Default)]
pub(super) struct Recorder {
    live: AtomicBool,
    dropped: AtomicBool,
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    id: u64,
    start: Option<Instant>,
    capture: Option<Capture>,
    sending: bool,
    receipt: Option<String>,
    message: &'static str,
    truncated: bool,
    retry: Option<(Instant, Vec<u8>)>,
    retries: usize,
    closed: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct View {
    id: u64,
    phase: &'static str,
    remaining: u64,
    can_finish: bool,
    message: &'static str,
    report_id: Option<String>,
    truncated: bool,
    retry_in: Option<u64>,
}
fn seconds(d: Duration) -> u64 {
    d.as_millis().div_ceil(1000) as u64
}
impl State {
    fn view(&self) -> View {
        let mut v = View {
            id: self.id,
            phase: "idle",
            remaining: 0,
            can_finish: false,
            message: self.message,
            report_id: self.receipt.clone(),
            truncated: self.truncated,
            retry_in: self
                .retry
                .as_ref()
                .map(|(t, _)| seconds(t.saturating_duration_since(Instant::now()))),
        };
        if let Some(c) = &self.capture {
            let elapsed = c.start.elapsed();
            v.phase = "recording";
            v.remaining = seconds(c.limit.saturating_sub(elapsed));
            v.can_finish = elapsed.as_secs() >= 60 && elapsed < c.limit;
        } else if self.sending {
            v.phase = "uploading";
        } else if self.receipt.is_some() {
            v.phase = "success";
        } else if !self.message.is_empty() {
            v.phase = "failed";
        }
        v
    }
    fn begin(&mut self, minutes: u8) -> Result<(), &'static str> {
        if self.closed || self.sending || self.capture.is_some() || self.retry.is_some() {
            return Err("已有诊断任务");
        }
        let c = Capture::new(minutes)?;
        *self = Self {
            id: self.id + 1,
            start: Some(c.start),
            capture: Some(c),
            ..Default::default()
        };
        Ok(())
    }
    fn finish(&mut self) -> Result<(Capture, Duration), &'static str> {
        let c = self.capture.as_ref().ok_or("当前没有录制")?;
        let elapsed = c.start.elapsed().min(c.limit);
        if elapsed.as_secs() < 60 {
            return Err("至少录制 1 分钟才可上传");
        }
        self.sending = true;
        Ok((self.capture.take().unwrap(), elapsed))
    }
    fn cancel(&mut self) -> Result<(), &'static str> {
        if self.view().remaining == 0 {
            return Err("录制已结束");
        }
        self.capture = None;
        Ok(())
    }
    fn retry(&mut self) -> Result<Vec<u8>, &'static str> {
        if !self
            .retry
            .as_ref()
            .is_some_and(|(at, _)| *at <= Instant::now())
        {
            return Err("暂时无法重试");
        }
        self.retries += 1;
        self.sending = true;
        self.message = "";
        Ok(self.retry.take().unwrap().1)
    }
    fn failed(&mut self, e: &transport::Failure, body: Vec<u8>) {
        self.sending = false;
        self.message = e.message;
        if let (Some(wait), Some(&base)) = (e.retry_after, pace::RETRY.get(self.retries)) {
            let jitter = Duration::from_millis(uuid::Uuid::new_v4().as_bytes()[0] as u64);
            if let Some(at) = Instant::now()
                .checked_add(Duration::from_secs(wait.max(base)))
                .and_then(|t| t.checked_add(jitter))
            {
                self.retry = Some((at, body));
            }
        }
    }
}
impl Recorder {
    pub(super) fn active(&self) -> bool {
        self.live.load(Acquire)
    }
    fn collect(&self, add: impl FnOnce(&mut Capture, Instant)) {
        if !self.active() {
            return;
        }
        let at = Instant::now();
        let Ok(mut s) = self.state.try_lock() else {
            self.dropped.store(true, Release);
            return;
        };
        if let Some(c) = &mut s.capture {
            if at >= c.start && at < c.start + c.limit {
                add(c, at);
            }
        }
    }
    pub(super) fn step(&self, src: Source, id: u64, event: &str, reason: &str, duration: u64) {
        self.collect(|c, at| {
            if let Some(e) = Event::new(src, id, event, reason, duration) {
                c.push(e, at)
            }
        });
    }
    pub(super) fn query(&self, id: u64, step: &str, code: Option<u32>, ms: Option<u64>) {
        self.collect(|c, at| c.push(Event::query(id, step, code, ms), at));
    }
    pub(super) fn resolution(&self, w: u32, h: u32) {
        self.collect(|c, _| c.resolution = Some((w, h)));
    }
    fn detach(&self, s: &mut State) -> Result<(Capture, Duration), &'static str> {
        let (mut c, elapsed) = s.finish()?;
        self.live.store(false, Release);
        c.truncated |= self.dropped.swap(false, Acquire);
        Ok((c, elapsed))
    }
    pub(super) fn shutdown(&self) {
        self.live.store(false, Release);
        let mut s = self.state.lock().unwrap();
        if s.capture.is_some() || s.sending {
            trace(&s, "stop", "shutdown");
        }
        *s = State {
            closed: true,
            ..Default::default()
        };
    }
}
fn trace(s: &State, event: &'static str, reason: &'static str) {
    let m = metrics();
    let elapsed = s.start.map_or(0, |at| at.elapsed().as_millis() as u64);
    if let Some(log) = m.runtime.get() {
        log.record(s.id, "diagnostic_upload", event, reason, elapsed);
    }
    if m.active.load(Acquire) {
        m.record_step(
            &m.journal_events,
            event,
            json!({
                "run_id":s.id,"stage":"diagnostic_upload","event":event,
                "reason":reason,"elapsed_ms":elapsed
            }),
        );
    }
}
fn notice(app: &AppHandle, message: String, progress: bool) {
    let _ = app.run_on_main_thread(move || {
        crate::codex::win::island::report_enhanced("diagnostics", &message, progress);
    });
}
fn monitor(app: AppHandle, id: u64) {
    tauri::async_runtime::spawn(async move {
        let r = &metrics().recorder;
        let mut sampler = Sampler::default();
        let mut warned = false;
        loop {
            let wait = {
                let mut s = r.state.lock().unwrap();
                if s.id != id {
                    return;
                }
                let Some(c) = &mut s.capture else {
                    return;
                };
                let now = Instant::now();
                let left = (c.start + c.limit).saturating_duration_since(now);
                if left.is_zero() {
                    if let Ok(data) = r.detach(&mut s) {
                        trace(&s, "applied", "duration_reached");
                        prepare(app, id, data);
                    }
                    return;
                }
                if !warned && left <= pace::WARN {
                    warned = true;
                    notice(
                        &app,
                        format!("诊断录制 · {} 秒后自动上传", seconds(left)),
                        true,
                    );
                }
                c.push(Event::performance(sampler.sample()), now);
                left.min(pace::SAMPLE)
            };
            tokio::time::sleep(wait).await;
        }
    });
}
fn prepare(app: AppHandle, id: u64, (c, elapsed): (Capture, Duration)) {
    notice(&app, "诊断录制结束 · 正在上传".into(), true);
    tauri::async_runtime::spawn(async move {
        let data = tauri::async_runtime::spawn_blocking(move || {
            c.freeze(
                elapsed,
                metrics().runtime.get().and_then(|log| log.version()),
            )
        })
        .await
        .ok()
        .flatten();
        let Some((body, truncated)) = data else {
            settle(&app, id, Vec::new(), Err(transport::Failure::local()));
            return;
        };
        {
            let mut s = metrics().recorder.state.lock().unwrap();
            if s.id != id || !s.sending {
                return;
            }
            s.truncated = truncated;
            trace(
                &s,
                "applied",
                if truncated {
                    "sending_truncated"
                } else {
                    "sending"
                },
            );
        }
        upload(app, id, body).await;
    });
}
async fn upload(app: AppHandle, id: u64, body: Vec<u8>) {
    let receipt = transport::send(&body).await;
    settle(&app, id, body, receipt);
}
fn settle(app: &AppHandle, id: u64, body: Vec<u8>, result: Result<String, transport::Failure>) {
    let mut s = metrics().recorder.state.lock().unwrap();
    if s.id != id || !s.sending {
        return;
    }
    let msg = match result {
        Ok(number) => {
            s.sending = false;
            trace(&s, "complete", "receipt_confirmed");
            let text = format!("诊断上传成功 · {number}");
            s.receipt = Some(number);
            text
        }
        Err(e) => {
            s.failed(&e, body);
            trace(&s, "failed", e.code);
            format!("诊断上传 · {}", s.message)
        }
    };
    notice(app, msg, false);
}
#[tauri::command]
pub(crate) fn diagnostics_recording(
    window: tauri::WebviewWindow,
    action: String,
    minutes: Option<u8>,
    id: Option<u64>,
) -> Result<View, &'static str> {
    if window.label() != "main" {
        return Err(MISSING);
    }
    let app = window.app_handle().clone();
    let r = &metrics().recorder;
    let mut s = r.state.lock().unwrap();
    if s.closed {
        return Err(MISSING);
    }
    if action == "status" {
        return Ok(s.view());
    }
    if id != Some(s.id) {
        return Err("录制状态已变化");
    }
    match action.as_str() {
        "start" => {
            let minutes = minutes.ok_or("请选择录制时长")?;
            s.begin(minutes)?;
            r.dropped.store(false, Release);
            r.live.store(true, Release);
            trace(&s, "start", "consented");
            notice(
                &app,
                format!("开始诊断录制 · {minutes} 分钟后自动上传"),
                true,
            );
            monitor(app, s.id);
        }
        "finish" => {
            let data = r.detach(&mut s)?;
            trace(&s, "applied", "ended_early");
            prepare(app, s.id, data);
        }
        "cancel" => {
            s.cancel()?;
            r.live.store(false, Release);
            trace(&s, "stop", "cancelled");
            notice(&app, "已取消录制，未上传".into(), false);
        }
        "retry" => {
            let body = s.retry()?;
            trace(&s, "applied", "manual_retry");
            notice(&app, "正在重新上传诊断报告".into(), true);
            tauri::async_runtime::spawn(upload(app, s.id, body));
        }
        "discard" if s.retry.is_some() => {
            s.retry = None;
            s.message = "";
            s.truncated = false;
            trace(&s, "stop", "discarded");
            notice(&app, "已清除本机待重试报告".into(), false);
        }
        _ => return Err("录制状态已变化"),
    }
    Ok(s.view())
}
