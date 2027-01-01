//! The island and important prompts share a UI thread, timer and game monitor.
use super::*;
use crate::codex::Recorded;
use crate::{diagnostics::Feature, timing::island as pace};
use std::sync::Arc;
use std::{
    cell::RefCell,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Instant,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
mod important;
mod paint;
mod status;
pub(crate) use status::{Assist, Task};

// Low bit denotes WGC. Per-consumer samples prevent an unrelated background
// scan from overwriting the source of a screenshot or active task.
static READS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
fn ticks() -> u64 {
    unsafe { GetTickCount64() }
}
pub(super) fn sample(source: Feature, wgc: bool) {
    let index = match source {
        Feature::WgcManual => 0,
        Feature::WgcCooking => 1,
        Feature::WgcShop => 2,
        Feature::WgcReel => 3,
        Feature::WgcUnlock => 4,
        _ => 5,
    };
    READS[index].store((ticks() << 1) | u64::from(wgc), Relaxed);
}
// A named operation owns the engine label. Don't borrow another task's
// last sample, including a recent manual screenshot. Auto-unlock may borrow
// a shared realtime frame or read its own region.
fn activity(now: u64, reads: [u64; 6], source: Option<usize>) -> &'static str {
    let fresh = |i: usize| {
        let value = reads[i];
        if now.saturating_sub(value >> 1) <= if i == 0 { 6000 } else { 2200 } {
            value
        } else {
            0
        }
    };
    let engine = |v: u64| match v {
        0 => "待机",
        _ if v & 1 == 1 => "WGC",
        _ => "GDI",
    };
    if let Some(i) = source {
        return engine(if i == 4 {
            fresh(4).max(fresh(5))
        } else {
            fresh(i)
        });
    }
    let background = [fresh(4), fresh(5)];
    if background.iter().all(|v| *v != 0) && (background[0] ^ background[1]) & 1 == 1 {
        return "混合";
    }
    engine((0..6).map(fresh).max().unwrap_or_default())
}
#[derive(Clone, Copy)]
pub(crate) enum Notice {
    General,
    Enhanced,
    Sync,
    Inventory,
    Fruit,
    Needs,
    Help,
    Qq,
    Tracking,
    Panel,
    Market,
    Visit,
    Gather,
    Cooking,
    Shop,
    Screenshot,
    Recognition,
    Continuous,
    Unlock,
    Food,
}
impl Notice {
    fn title(self) -> &'static str {
        match self {
            Self::General => "星笺",
            Self::Enhanced => "增强辅助",
            Self::Sync => "数据同步",
            Self::Inventory => "查看背包",
            Self::Fruit => "培育",
            Self::Needs => "图鉴登记",
            Self::Help => "图鉴帮助",
            Self::Qq => "QQ 群",
            Self::Tracking => "生物追踪",
            Self::Panel => "插件窗口",
            Self::Market => "行情上传",
            Self::Visit => "星空码拜访",
            Self::Gather => "自动同意采集",
            Self::Cooking => "烹饪",
            Self::Shop => "购买",
            Self::Screenshot => "游戏截图",
            Self::Recognition => "手动识别",
            Self::Continuous => "持续录入",
            Self::Unlock => "自动录入",
            Self::Food => "体力补给",
        }
    }
    fn enhanced_priority(self) -> usize {
        match self {
            Self::Sync | Self::Inventory | Self::Fruit | Self::Needs => 0,
            Self::Market => 2,
            _ => 1,
        }
    }
    pub(crate) fn notify(self, text: &str, ms: u32) {
        self.show(notice_anchor(), text, ms);
    }
    fn panel(self, body: &str) -> status::Status {
        let (summary, detail) = body.trim().split_once('\n').unwrap_or((body.trim(), ""));
        let source = match self {
            Self::General | Self::Enhanced | Self::Sync | Self::Inventory | Self::Fruit | Self::Needs | Self::Help
            | Self::Qq | Self::Tracking | Self::Panel | Self::Market => None,
            Self::Recognition | Self::Continuous | Self::Screenshot => Some(0),
            Self::Cooking => Some(1),
            Self::Shop => Some(2),
            Self::Unlock => Some(4),
            Self::Food | Self::Visit | Self::Gather => Some(5),
        };
        status::Status {
            name: self.title(),
            summary: summary.trim().into(),
            detail: detail.trim().into(),
            source,
        }
    }
    pub(crate) fn show(self, anchor: NoticeAnchor, text: &str, ms: u32) -> bool {
        show(self, anchor, text, ms, None)
    }
}
#[derive(Clone)]
struct Message {
    kind: Notice,
    body: String,
    until: Instant,
    anchor: NoticeAnchor,
    token: Option<u32>,
}
#[derive(Clone, PartialEq, Debug, serde::Deserialize)]
pub(crate) struct Creature {
    name: String,
    stars: u8,
}
#[derive(Clone, Default, PartialEq)]
struct Roster {
    total: usize,
    // Some(empty) shows the empty state. None leaves the island collapsed.
    rows: Option<Vec<Creature>>,
    history: Option<Arc<[Recorded]>>,
    page: usize,
}
const PER_PAGE: usize = 6;
fn game_day(now: u64) -> u64 {
    now.saturating_add(2 * 3600_000) / 86_400_000
}
impl Roster {
    fn new(entries: &[Creature], hover: Option<u64>) -> Self {
        let total = entries.len();
        let pages = total.div_ceil(PER_PAGE).max(1);
        let page = (hover.unwrap_or(0) / pace::PAGE_MS % pages as u64) as usize;
        let first = page * PER_PAGE;
        let rows = hover.map(|_| entries[first..(first + PER_PAGE).min(total)].to_vec());
        Self {
            total,
            rows,
            page,
            history: None,
        }
    }
    fn list_len(&self) -> usize {
        self.history
            .as_ref()
            .map_or(self.total, |entries| entries.len())
    }
    fn expanded(&self) -> bool {
        self.rows.is_some() || self.history.is_some()
    }
    fn recorded(&self) -> Option<&[Recorded]> {
        let history = self.history.as_ref()?;
        let first = self.page * PER_PAGE;
        Some(&history[first..(first + PER_PAGE).min(history.len())])
    }
}
#[derive(Default, Clone)]
struct State {
    continuous: bool,
    history: Arc<[Recorded]>,
    day: u64,
    entries: std::rc::Rc<[Creature]>,
    enabled: bool,
    dark: bool,
    deadline: Option<u64>,
    last_due: Option<u64>,
    message: Option<Message>,
    // Current targets share the island but never the expiring task/receipt slots.
    tracking: std::rc::Rc<str>,
    // Background reports must never replace an in-flight capture token or task.
    enhanced: Option<Message>,
    // Keep only the latest progress or receipt at each priority.
    pending_enhanced: [Option<(Message, bool)>; 3],
}
#[derive(PartialEq, Clone)]
struct View {
    roster: Roster,
    clock: String,
    fertilizer: String,
    engine: &'static str,
    tracking: std::rc::Rc<str>,
    panel: status::Status,
    face: usize,
    dark: bool,
    dpi: i32,
    work: [i32; 4],
}
#[derive(Clone, Copy, PartialEq, Debug)]
struct Frame {
    width: i32,
    height: i32,
    open: f32,
}
impl Frame {
    fn new(size: (i32, i32), expanded: bool) -> Self {
        Self {
            width: size.0,
            height: size.1,
            open: if expanded { 1. } else { 0. },
        }
    }
    fn opacity(self) -> f32 {
        ease((self.open - 0.42) / 0.58)
    }
    fn round(self, dpi: i32) -> i32 {
        ((30. - 6. * self.open) * dpi as f32 / 96.).round() as i32
    }
}
fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
struct Motion {
    start: Instant,
    from: Frame,
    to: Frame,
    current: Frame,
    // Retain the old body while it fades.
    body: status::Status,
    roster: Roster,
    layout_width: i32,
}
impl Motion {
    fn at(&self, now: Instant) -> Frame {
        let ms = if self.to.open < self.from.open {
            pace::CLOSE_MS
        } else {
            pace::OPEN_MS
        };
        let t = now.saturating_duration_since(self.start).as_secs_f32() * 1000. / ms as f32;
        if t >= 1. {
            return self.to;
        }
        let mix = |a: i32, b: i32, f: f32| a + ((b - a) as f32 * f).round() as i32;
        let closing = self.to.open < self.from.open;
        let x = if closing {
            ease((t - 0.12) / 0.88)
        } else {
            ease(t / 0.88)
        };
        let y = if closing {
            ease(t / 0.94)
        } else {
            ease((t - 0.06) / 0.94)
        };
        Frame {
            width: mix(self.from.width, self.to.width, x),
            height: mix(self.from.height, self.to.height, y),
            open: self.from.open + (self.to.open - self.from.open) * ease(t),
        }
    }
}
const MOTION_TIMER: usize = 2;
thread_local! {
 static HOVER:Cell<Option<(u64,u64)>>=const{Cell::new(None)};
 static MOTION:RefCell<Option<Motion>>=const{RefCell::new(None)};
 static STATE:RefCell<State>=RefCell::default();
 static VIEW:RefCell<Option<View>>=const{RefCell::new(None)};
 static WINDOW:Cell<HWND>=const{Cell::new(null_mut())};
 static DUE:OnceCell<Box<dyn Fn(u64)>>=const{OnceCell::new()};
 static CONFIRM:OnceCell<Box<dyn Fn(u64)->bool>>=const{OnceCell::new()};
 static HIDDEN:Cell<bool>=const{Cell::new(false)};
 static EXCLUDED:Cell<bool>=const{Cell::new(false)};
}
pub(crate) fn on_due(handler: impl Fn(u64) + 'static) {
    DUE.with(|slot| {
        slot.get_or_init(|| Box::new(handler));
    });
}
pub fn on_confirm(handler: impl Fn(u64) -> bool + 'static) {
    CONFIRM.with(|slot| {
        slot.get_or_init(|| Box::new(handler));
    });
}
// Only the expanded message controls the portrait. The clock, countdown,
// renderer, theme and monitor can all change without changing the speaker.
fn next_face(previous: Option<&View>, panel: &status::Status) -> usize {
    use std::hash::{BuildHasher, RandomState};
    if panel.name.is_empty() {
        return 0;
    }
    let last = previous.map_or(0, |v| v.face);
    if last != 0 && previous.is_some_and(|v| v.panel == *panel) {
        return last;
    }
    let choices = paint::PORTRAITS - 1 - usize::from(last != 0);
    let pick = 1 + RandomState::new().hash_one(last) as usize % choices;
    if last != 0 && pick >= last {
        pick + 1
    } else {
        pick
    }
}

#[test]
fn neighbors_change_only_with_visible_content() {
    let mut v = State::default().view(0, 0, [0; 6], status::Status::default(), 96, [0; 4]);
    assert_eq!(next_face(None, &v.panel), 0);
    v.panel.name = "烹饪";
    for i in 0..100 {
        let mut msg = v.panel.clone();
        msg.summary = i.to_string();
        let face = next_face(Some(&v), &msg);
        assert_ne!(face, v.face);
        assert!((1..paint::PORTRAITS).contains(&face));
        v.face = face;
        v.panel = msg;
        v.dark = !v.dark;
        assert_eq!(next_face(Some(&v), &v.panel), face);
    }
    assert_eq!(next_face(Some(&v), &status::Status::default()), 0);
}
fn beijing_time(now: u64) -> String {
    let minute = (now / 60_000 + 8 * 60) % (24 * 60);
    format!("{:02}:{:02}", minute / 60, minute % 60)
}
fn fertilizer(deadline: Option<u64>, now: u64) -> String {
    let Some(end) = deadline else {
        return "--:--".into();
    };
    if end <= now {
        return "已好".into();
    }
    let sec = (end - now).div_ceil(1000);
    if sec >= 3600 {
        format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
    } else {
        format!("{:02}:{:02}", sec / 60, sec % 60)
    }
}
impl State {
    fn for_display(&mut self, now: Instant, task_active: bool) -> Self {
        for slot in [&mut self.message, &mut self.enhanced] {
            if slot.as_ref().is_some_and(|m| now >= m.until) {
                *slot = None;
            }
        }
        let free = !self.continuous && !task_active && self.message.is_none();
        for (priority, slot) in self.pending_enhanced.iter_mut().enumerate() {
            if slot.as_ref().is_some_and(|(m, _)| now >= m.until) {
                *slot = None;
            }
            if !free || self.enhanced.as_ref().is_some_and(|m| m.kind.enhanced_priority() < priority) {
                continue;
            }
            if let Some((mut result, progress)) = slot.take() {
                if !progress {
                    result.until = now + std::time::Duration::from_millis(pace::ENHANCED_RESULT_MS);
                }
                self.enhanced = Some(result);
            }
        }
        // Only the copy sent to the renderer gets the fallback. Capture cancellation
        // and continuous recording still own the original message slot exclusively.
        let mut view = self.clone();
        if free {
            view.message = view.enhanced.take();
        }
        view
    }

    fn has_enhanced(&self) -> bool {
        !self.tracking.is_empty()
            || self.enhanced.is_some()
            || self.pending_enhanced.iter().any(Option::is_some)
    }

    fn today(&self, now: u64) -> &[Creature] {
        if self.day == game_day(now) {
            &self.entries
        } else {
            &[]
        }
    }
    fn view(
        &self,
        now: u64,
        tick: u64,
        reads: [u64; 6],
        status: status::Status,
        dpi: i32,
        work: [i32; 4],
    ) -> View {
        let panel = if self.continuous {
            let mut panel = Notice::Continuous.panel(&format!(
                "本轮 {} 项 · 悬停查看 · Alt+W 退出",
                self.history.len()
            ));
            if let Some(msg) = &self.message {
                panel.detail = msg.body.clone();
            } else if !self.history.is_empty() {
                let recent = self
                    .history
                    .iter()
                    .take(3)
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>();
                panel.detail = format!("最近　{}", recent.join("、"));
            }
            panel
        } else if let Some(msg) = &self.message {
            msg.kind.panel(&msg.body)
        } else {
            status
        };
        View {
            roster: Roster::new(self.today(now), None),
            engine: activity(tick, reads, panel.source),
            clock: beijing_time(now),
            fertilizer: fertilizer(self.deadline, now),
            tracking: self.tracking.clone(),
            panel,
            face: 0,
            dark: self.dark,
            dpi,
            work,
        }
    }
}
fn change(update: impl FnOnce(&mut State)) -> Result<(), String> {
    let mut next = STATE.with_borrow(Clone::clone);
    update(&mut next);
    if next.continuous || next.enabled || next.deadline.is_some() || next.message.is_some()
        || next.has_enhanced() {
        unsafe {
            ensure()?;
        }
    }
    STATE.set(next);
    unsafe { refresh() };
    Ok(())
}
#[tauri::command]
pub(crate) fn tracking_banner(
    window: WebviewWindow,
    session: u32,
    message: String,
) -> &'static str {
    if window.label() != "main" {
        return "failed";
    }
    #[cfg(local_module)]
    let allowed = message.is_empty() || crate::enhanced::panel_allowed(session);
    #[cfg(not(local_module))]
    let allowed = {
        let _ = session;
        false
    };
    set_tracking(&message, allowed)
}

fn set_tracking(message: &str, allowed: bool) -> &'static str {
    // A revoked session must still be able to remove its last visible targets.
    let text = message.trim();
    if !message.is_empty()
        && (!allowed
            || text.is_empty()
            || text.chars().count() > 240
            || text.lines().count() > 8
            || text.chars().any(|c| c.is_control() && c != '\n'))
    {
        return "failed";
    }
    if STATE.with_borrow(|s| s.tracking.as_ref() == text)
        || change(|s| s.tracking = text.into()).is_ok()
    {
        "accepted"
    } else {
        "failed"
    }
}

#[tauri::command]
pub(crate) fn enhanced_notice(
    window: WebviewWindow, feature: String, message: String, progress: bool,
) -> &'static str {
    if window.label() != "main" {
        "failed"
    } else {
        report_enhanced(&feature, &message, progress)
    }
}

pub(crate) fn report_enhanced(feature: &str, message: &str, progress: bool) -> &'static str {
    let kind = match feature {
        "diagnostics" => Notice::General,
        "enhanced" => Notice::Enhanced,
        "sync" => Notice::Sync,
        "inventory" => Notice::Inventory,
        "fruit" => Notice::Fruit,
        "needs" => Notice::Needs,
        "help" => Notice::Help,
        "qq" => Notice::Qq,
        "tracking" => Notice::Tracking,
        "panel" => Notice::Panel,
        "market" => Notice::Market,
        _ => return "failed",
    };
    let body = message.trim().replace(['\0', '\r'], "");
    if body.is_empty() || body.chars().count() > 512 {
        return "failed";
    }
    let priority = kind.enhanced_priority();
    if change(|s| {
        let lifetime = if progress { pace::ENHANCED_PROGRESS_MS } else { pace::ENHANCED_WAIT_MS };
        let report = Message {
            kind,
            body,
            until: Instant::now() + std::time::Duration::from_millis(lifetime),
            anchor: notice_anchor(),
            token: None,
        };
        s.pending_enhanced[priority] = Some((report, progress));
    }).is_err() {
        "failed"
    } else if STATE.with_borrow(|s| s.pending_enhanced[priority].is_some()) {
        "deferred"
    } else {
        "accepted"
    }
}

#[tauri::command]
pub(crate) fn island_set(window: WebviewWindow, enabled: bool, dark: bool) -> Result<(), String> {
    if window.label() != "main" {
        return Err("仅主窗口可设置顶部悬浮窗".into());
    }
    change(|s| {
        s.enabled = enabled;
        s.dark = dark
    })
}
#[tauri::command]
pub(crate) fn island_creatures(
    window: WebviewWindow,
    day: u64,
    entries: Vec<Creature>,
) -> Result<(), String> {
    let mut names = std::collections::HashSet::new();
    if window.label() != "main"
        || entries.len() > 999
        || entries.iter().any(|e| {
            !(1..=4).contains(&e.stars)
                || e.name.trim().is_empty()
                || e.name.chars().count() > 32
                || e.name.chars().any(char::is_control)
                || !names.insert(&e.name)
        })
    {
        return Err("今日生物记录无效".into());
    }
    HOVER.set(None);
    change(|s| {
        s.day = day;
        s.entries = entries.into();
    })
}
pub fn fertilizer_set(deadline: Option<u64>) -> Result<(), String> {
    let previous = STATE.with_borrow(|s| s.deadline);
    if previous != deadline {
        important::schedule(previous, deadline);
    }
    change(|s| s.deadline = deadline).inspect_err(|_| important::stop("timer_failed"))
}
pub(crate) fn capture_history(entries: Arc<[Recorded]>) {
    HOVER.set(None);
    let _ = change(|s| {
        if s.continuous {
            s.history = entries;
        }
    });
}
pub(crate) fn continuous(active: bool) -> bool {
    HOVER.set(None);
    change(|s| {
        s.continuous = active;
        s.history = Arc::default();
        if !active
            || !matches!(
                s.message.as_ref().map(|m| m.kind),
                Some(Notice::Recognition)
            )
        {
            s.message = None;
        }
    })
    .is_ok()
}
pub(super) fn show(
    kind: Notice,
    anchor: NoticeAnchor,
    message: &str,
    duration: u32,
    token: Option<u32>,
) -> bool {
    let body = message.replace(['\0', '\r'], "");
    if body.trim().is_empty() {
        return false;
    }
    change(|s| {
        if s.continuous && !matches!(kind, Notice::Recognition | Notice::Continuous) {
            return;
        }
        s.message = Some(Message {
            kind,
            body,
            until: Instant::now() + std::time::Duration::from_millis(duration.into()),
            anchor,
            token,
        })
    })
    .is_ok()
}
fn token() -> Option<u32> {
    STATE.with_borrow(|s| s.message.as_ref().and_then(|m| m.token))
}
pub(super) fn recognizing() -> bool {
    token().is_some()
}
pub(super) fn dismiss_capture(id: u32) {
    if token() == Some(id) {
        dismiss()
    }
}
pub(super) fn dismiss() {
    let _ = change(|s| s.message = None);
}
pub(super) struct Hidden(std::thread::ThreadId);
pub(super) unsafe fn hide_for_capture() -> Hidden {
    HIDDEN.set(true);
    important::hide();
    let hwnd = WINDOW.get();
    if !hwnd.is_null() && !(EXCLUDED.get() && STATE.with_borrow(|s| s.continuous)) {
        ShowWindow(hwnd, SW_HIDE);
    }
    Hidden(std::thread::current().id())
}
impl Drop for Hidden {
    fn drop(&mut self) {
        // A UI dispatch can fail during shutdown. Never initialize overlay TLS
        // or touch windows on the executor that drops the rejected callback.
        if self.0 != std::thread::current().id() {
            return;
        }
        HIDDEN.set(false);
        unsafe { refresh() }
    }
}
pub(crate) fn shutdown() {
    important::stop("shutdown");
    STATE.set(State::default());
    unsafe { close() }
}
unsafe fn close() {
    important::close();
    let hwnd = WINDOW.replace(null_mut());
    MOTION.set(None);
    VIEW.set(None);
    if !hwnd.is_null() {
        KillTimer(hwnd, 1);
        KillTimer(hwnd, MOTION_TIMER);
        DestroyWindow(hwnd);
    }
}
unsafe fn ensure() -> Result<(), String> {
    if !WINDOW.get().is_null() {
        return Ok(());
    }
    let hwnd = create_overlay(w!("PlanetToolboxIsland"), Some(proc), WS_EX_TRANSPARENT)?;
    if SetTimer(hwnd, 1, pace::REFRESH_MS, None) == 0 {
        DestroyWindow(hwnd);
        return Err("无法启动顶部悬浮窗".into());
    }
    EXCLUDED.set(exclude(hwnd));
    WINDOW.set(hwnd);
    Ok(())
}
unsafe fn exclude(hwnd: HWND) -> bool {
    supports_exclusion() && SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
}
unsafe fn create_overlay(name: *const u16, procedure: WNDPROC, style: u32) -> Result<HWND, String> {
    let class = WNDCLASSW {
        lpszClassName: name,
        hInstance: GetModuleHandleW(null()),
        lpfnWndProc: procedure,
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err("无法注册顶部悬浮窗".into());
    }
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | style,
        class.lpszClassName,
        w!("星笺"),
        WS_POPUP,
        0,
        0,
        1,
        1,
        null_mut(),
        null_mut(),
        class.hInstance,
        null(),
    );
    if hwnd.is_null() {
        return Err("无法创建顶部悬浮窗".into());
    }
    if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
        DestroyWindow(hwnd);
        return Err("无法设置悬浮窗".into());
    }
    Ok(hwnd)
}
thread_local! {
    static GAME:Cell<HWND>=const{Cell::new(null_mut())};
    static NEXT_SEARCH:Cell<u64>=const{Cell::new(0)};
    #[cfg(test)] static TEST_SCREEN:Cell<Option<HMONITOR>>=const{Cell::new(None)};
}
// MonitorFromWindow chooses the display containing the largest window area.
// Never use DEFAULTTOPRIMARY or a stale monitor from an asynchronous receipt.
pub(crate) unsafe fn game_screen(hwnd: HWND) -> Option<HMONITOR> {
    if hwnd.is_null()
        || IsWindowVisible(hwnd) == 0
        || IsIconic(hwnd) != 0
        || !GetWindow(hwnd, GW_OWNER).is_null()
        || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
    {
        return None;
    }
    let mut pid = 0;
    if GetWindowThreadProcessId(hwnd, &mut pid) == 0
        || process_info(pid, game_name) != Some(true)
        || cloaked(hwnd)
    {
        return None;
    }
    let mut rect = RECT::default();
    if GetClientRect(hwnd, &mut rect) == 0 || rect.right <= 0 || rect.bottom <= 0 {
        return None;
    }
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
    (!monitor.is_null()).then_some(monitor)
}
unsafe extern "system" fn find_game(hwnd: HWND, data: LPARAM) -> i32 {
    if game_screen(hwnd).is_some() {
        *(data as *mut HWND) = hwnd;
        return 0;
    }
    1
}
fn choose_screen<T: Copy>(
    windows: [HWND; 3],
    mut lookup: impl FnMut(HWND) -> Option<T>,
) -> Option<(HWND, T)> {
    for (i, w) in windows.iter().copied().enumerate() {
        if !w.is_null() && !windows[..i].contains(&w) {
            if let Some(screen) = lookup(w) {
                return Some((w, screen));
            }
        }
    }
    None
}
unsafe fn target_monitor(message: Option<&Message>) -> Option<HMONITOR> {
    #[cfg(test)]
    if let Some(screen) = TEST_SCREEN.get() {
        return (!screen.is_null()).then_some(screen);
    }
    let hint = message.map_or(null_mut(), |m| m.anchor.0 as HWND);
    if let Some((game, m)) = choose_screen([GetForegroundWindow(), GAME.get(), hint], |w| {
        game_screen(w)
    }) {
        GAME.set(game);
        return Some(m);
    }
    GAME.set(null_mut());
    let now = ticks();
    if now < NEXT_SEARCH.get() {
        return None;
    }
    NEXT_SEARCH.set(now + 1500);
    let mut found: HWND = null_mut();
    EnumWindows(Some(find_game), (&mut found as *mut HWND) as LPARAM);
    let monitor = game_screen(found)?;
    GAME.set(found);
    Some(monitor)
}
unsafe fn hide_unbound(hwnd: HWND) {
    HOVER.set(None);
    KillTimer(hwnd, MOTION_TIMER);
    MOTION.set(None);
    VIEW.set(None);
    if IsWindowVisible(hwnd) != 0 {
        ShowWindow(hwnd, SW_HIDE);
    }
}
// Window geometry and header use the same integer midpoint, even on odd-width monitors.
unsafe fn animate(hwnd: HWND, finish: bool) {
    if HIDDEN.get() {
        return;
    }
    let Some((work, dpi)) = VIEW.with_borrow(|v| v.as_ref().map(|v| (v.work, v.dpi))) else {
        return;
    };
    let Some((f, done)) = MOTION.with_borrow_mut(|slot| {
        let m = slot.as_mut()?;
        m.current = if finish { m.to } else { m.at(Instant::now()) };
        Some((m.current, m.current == m.to))
    }) else {
        return;
    };
    if done {
        KillTimer(hwnd, MOTION_TIMER);
    }
    let [left, top, right, bottom] = work;
    let h = f.height.min((bottom - top - 8 * dpi / 96).max(1));
    let round = f.round(dpi);
    let region = CreateRoundRectRgn(0, 0, f.width + 1, h + 1, round, round);
    if SetWindowRgn(hwnd, region, 0) == 0 {
        DeleteObject(region);
    }
    if SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        left + (right - left) / 2 - f.width / 2,
        top + 7 * dpi / 96,
        f.width,
        h,
        SWP_NOACTIVATE | SWP_NOCOPYBITS,
    ) == 0
    {
        hide_unbound(hwnd);
        return;
    }
    InvalidateRect(hwnd, null(), 0);
    UpdateWindow(hwnd);
}
unsafe fn transition(hwnd: HWND, view: &View, size: (i32, i32), reset: bool) {
    let now = Instant::now();
    let expanded =
        !view.tracking.is_empty() || !view.panel.name.is_empty() || view.roster.expanded();
    let target = Frame::new(size, expanded);
    let base = Frame::new(paint::compact(view.dpi, size.0), false);
    let active = MOTION.with_borrow_mut(|slot| {
        if reset {
            *slot = None;
        }
        if let Some(old) = slot.as_mut() {
            if old.to == target {
                if expanded {
                    old.body = view.panel.clone();
                    old.roster = view.roster.clone();
                    old.layout_width = size.0;
                }
                return old.current != target;
            }
        }
        let from = slot.as_ref().map_or(base, |old| old.current);
        let (body, layout_width) = match slot.as_ref() {
            Some(old) if !expanded => (old.body.clone(), old.layout_width),
            _ => (view.panel.clone(), size.0),
        };
        let roster = match slot.as_ref() {
            Some(old) if !expanded && old.roster.total == view.roster.total => old.roster.clone(),
            _ => view.roster.clone(),
        };
        *slot = Some(Motion {
            roster,
            start: now,
            from,
            to: target,
            current: from,
            body,
            layout_width,
        });
        from != target
    });
    let instant = !active || SetTimer(hwnd, MOTION_TIMER, pace::FRAME_MS, None) == 0;
    animate(hwnd, instant);
}
// WS_EX_TRANSPARENT deliberately prevents WM_MOUSEMOVE. Sample the pointer
// without stealing focus, clicks, wheel events or input from the game.
unsafe fn hovering(hwnd: HWND) -> Option<(i32, i32, i32)> {
    let mut pt = POINT::default();
    let mut rect = RECT::default();
    (IsWindowVisible(hwnd) != 0
        && GetCursorPos(&mut pt) != 0
        && GetWindowRect(hwnd, &mut rect) != 0
        && pt.x >= rect.left
        && pt.x < rect.right
        && pt.y >= rect.top
        && pt.y < rect.bottom)
        .then_some((rect.right - rect.left, pt.x - rect.left, rect.bottom - pt.y))
}
unsafe fn refresh() {
    let hwnd = WINDOW.get();
    if hwnd.is_null() || HIDDEN.get() {
        return;
    }
    let (status, task_active) = status::current();
    let s = STATE.with_borrow_mut(|s| s.for_display(Instant::now(), task_active));
    let now = now_ms();
    let due = s.deadline.filter(|&t| t <= now);
    // Deliver once even if there is no game monitor or a task delays the local prompt.
    // Confirmation still owns the deadline. Re-applying it must not repeat a group message.
    if let Some(end) = due.filter(|&end| s.last_due != Some(end)) {
        STATE.with_borrow_mut(|s| s.last_due = Some(end));
        DUE.with(|slot| {
            if let Some(emit) = slot.get() {
                emit(end);
            }
        });
    }
    if due.is_none() {
        important::close();
    }
    if !s.continuous && !s.enabled && due.is_none() && s.message.is_none()
        && !s.has_enhanced() {
        if s.deadline.is_none() {
            close()
        } else {
            hide_unbound(hwnd);
        }
        return;
    }
    let Some((monitor, info)) =
        target_monitor(s.message.as_ref()).and_then(|m| monitor_info(m).map(|info| (m, info)))
    else {
        if due.is_some() {
            important::wait("game_not_visible");
        }
        hide_unbound(hwnd);
        return;
    };
    let r = info.rcWork;
    let (mut dx, mut dy) = (96, 96);
    let dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) >= 0 {
        dx.max(96) as i32
    } else {
        96
    };
    if let Some(end) = due {
        // A clickable window obstructs game input. Do not interrupt an ongoing task.
        if s.continuous || task_active || crate::visit::running() {
            important::wait("task_active");
        } else {
            important::show(
                important::Prompt::Fertilizer(end),
                info.rcMonitor,
                dpi,
                s.dark,
            );
        }
    }
    // The island remains entirely click-through, including when the prompt is visible.
    if !s.continuous
        && s.message.is_none()
        && ((!s.enabled && s.tracking.is_empty()) || (!EXCLUDED.get() && game_foreground()))
    {
        hide_unbound(hwnd);
        return;
    }
    let policy = reader::gdi_policy();
    let mut view = s.view(
        now,
        ticks(),
        std::array::from_fn(|i| {
            let v = READS[i].load(Relaxed);
            if v & 1 == 0 && !policy.enabled && !policy.forced {
                0
            } else {
                v
            }
        }),
        status,
        dpi,
        [r.left, r.top, r.right, r.bottom],
    );
    if let Some((width, x, bottom)) = hovering(hwnd).filter(|_| s.enabled || s.continuous) {
        let tick = ticks();
        let (start, offset) = HOVER.get().unwrap_or((tick, 0));
        let stable = MOTION.with_borrow(|slot| {
            slot.as_ref()
                .is_some_and(|m| m.current == m.to && m.roster.expanded())
        });
        let total = if s.continuous {
            s.history.len()
        } else {
            view.roster.total
        };
        let selected = paint::page_at(total, dpi, width, x, bottom).filter(|_| stable);
        let (start, offset) =
            selected.map_or((start, offset), |page| (tick, page as u64 * pace::PAGE_MS));
        HOVER.set(Some((start, offset)));
        let elapsed = tick.saturating_sub(start) + offset;
        if s.continuous {
            view.roster.history = Some(s.history.clone());
            view.roster.page =
                (elapsed / pace::PAGE_MS % total.div_ceil(PER_PAGE).max(1) as u64) as usize;
        } else {
            view.roster = Roster::new(s.today(now), Some(elapsed));
        }
    } else {
        HOVER.set(None);
    }
    if policy.forced && view.engine == "待机" {
        view.engine = "GDI待机";
    }
    view.face = VIEW.with_borrow(|old| next_face(old.as_ref(), &view.panel));
    if VIEW.with_borrow(|v| v.as_ref() != Some(&view)) {
        let px = |x: i32| x * dpi / 96;
        let layout = VIEW.with_borrow(|v| {
            v.as_ref().is_none_or(|old| {
                old.dpi != dpi
                    || old.work != view.work
                    || old.tracking != view.tracking
                    || old.panel != view.panel
                    || old.roster != view.roster
            })
        });
        let size = if layout {
            let dc = GetDC(hwnd);
            if dc.is_null() {
                return;
            }
            let size = paint::measure(
                dc,
                dpi,
                (r.right - r.left - px(12)).max(1),
                &view.tracking,
                view.panel.name,
                &view.panel.summary,
                &view.panel.detail,
                &view.roster,
            );
            ReleaseDC(hwnd, dc);
            Some(size)
        } else {
            None
        };
        let reset = VIEW.with_borrow(|v| {
            v.as_ref()
                .is_none_or(|old| old.work != view.work || old.dpi != view.dpi)
        });
        VIEW.set(Some(view.clone()));
        if let Some(size) = size {
            transition(hwnd, &view, size, reset);
        } else {
            InvalidateRect(hwnd, null(), 0);
            UpdateWindow(hwnd);
        }
    }
    #[cfg(not(test))]
    if IsWindowVisible(hwnd) == 0 {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_TIMER if WINDOW.get() == hwnd && wp == MOTION_TIMER => {
            animate(hwnd, false);
            0
        }
        WM_TIMER if WINDOW.get() == hwnd => {
            refresh();
            0
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r);
            if let Some(v) = VIEW.with_borrow(Clone::clone) {
                MOTION.with_borrow(|slot| {
                    if let Some(m) = slot.as_ref() {
                        let opacity = m.current.opacity();
                        let body = if opacity > 0. { &m.body } else { &v.panel };
                        paint::draw(
                            dc,
                            r.right,
                            m.layout_width,
                            opacity,
                            r.bottom,
                            v.dpi,
                            v.dark,
                            v.face,
                            v.engine,
                            &v.clock,
                            &v.fertilizer,
                            &v.tracking,
                            if opacity > 0. { body.name } else { "" },
                            &body.summary,
                            &body.detail,
                            if opacity > 0. && m.roster.total == v.roster.total {
                                &m.roster
                            } else {
                                &v.roster
                            },
                        );
                    }
                });
            }
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_open_reverses_from_the_last_painted_frame() {
        let start = Instant::now();
        let ms = std::time::Duration::from_millis;
        let small = Frame::new((222, 30), false);
        let large = Frame::new((306, 80), true);
        let mut m = Motion {
            start,
            from: small,
            to: large,
            current: small,
            body: status::current().0,
            roster: Default::default(),
            layout_width: large.width,
        };
        assert_eq!(m.at(start), small);
        assert_eq!(m.at(start + ms(300)), large);
        let mid = m.at(start + ms(120));
        assert!(mid.width > small.width && mid.width < large.width);
        m.from = mid;
        m.to = small;
        m.start = start + ms(120);
        assert_eq!(m.at(m.start), mid);
        let mut last = mid;
        for i in 1..=220 {
            let frame = m.at(m.start + ms(i));
            assert!(
                frame.width <= last.width
                    && frame.height <= last.height
                    && frame.opacity() <= last.opacity()
            );
            last = frame;
        }
        assert_eq!(last, small);
    }
    #[test]
    fn creatures_reset_at_six_and_page_without_losing_the_last_entry() {
        let mut state = State::default();
        state.entries = (0..13)
            .map(|n| Creature {
                name: n.to_string(),
                stars: 3,
            })
            .collect();
        let reset = 22 * 3600_000;
        assert_eq!(state.today(reset - 1).len(), 13);
        assert!(state.today(reset).is_empty());
        let list = |t| Roster::new(&state.entries, t);
        assert!(list(None).rows.is_none());
        assert_eq!(list(Some(0)).rows.unwrap().len(), PER_PAGE);
        assert_eq!(list(Some(pace::PAGE_MS * 2)).rows.unwrap()[0].name, "12");
        assert_eq!(list(Some(pace::PAGE_MS * 3)).page, 0);
        assert_eq!(Roster::new(&[], Some(0)).rows, Some(vec![]));
    }
    #[test]
    fn activity_tracks_real_reads_and_expires() {
        let mut reads = [0; 6];
        assert_eq!(activity(1000, reads, None), "待机");
        reads[5] = 2001;
        reads[4] = 2000;
        reads[1] = 2011;
        assert_eq!(activity(1010, reads, None), "混合");
        assert_eq!(activity(1010, reads, Some(1)), "WGC");
        assert_eq!(activity(1010, reads, Some(2)), "待机");
        reads[0] = 2020;
        assert_eq!(activity(3010, reads, Some(0)), "GDI");
        assert_eq!(activity(7011, reads, None), "待机");
        assert_eq!(fertilizer(Some(1001), 1000), "00:01");
        assert_eq!(fertilizer(Some(3_661_000), 0), "1:01:01");
        assert_eq!(fertilizer(None, 0), "--:--");
        assert_eq!(beijing_time(0), "08:00");
        assert_eq!(beijing_time(16 * 3600 * 1000), "00:00");
    }
    #[test]
    fn header_is_independent_of_task_receipt_and_confirmation() {
        let mut s = State {
            deadline: Some(38000),
            ..Default::default()
        };
        let render =
            |s: &State, now, task| s.view(now, 1000, [2001; 6], task, 96, [-1920, 0, 0, 1080]);
        let idle = render(&s, 0, Default::default());
        assert!(idle.panel.name.is_empty());
        let task = Notice::Cooking.panel("第 2 轮 · 等待出锅\n高品质开 · 换料停止");
        let running = render(&s, 0, task.clone());
        assert_eq!(
            (&idle.clock, &idle.fertilizer, idle.engine),
            (&running.clock, &running.fertilizer, running.engine)
        );
        assert_eq!(running.panel.name, "烹饪");
        let due = render(&s, 38000, task.clone());
        assert_eq!(due.fertilizer, "已好");
        assert_eq!(due.panel, task);
        s.message = Some(Message {
            kind: Notice::Recognition,
            body: "已更新\n第一项\n第二项".into(),
            until: Instant::now(),
            anchor: NoticeAnchor(0),
            token: None,
        });
        let receipt = render(&s, 38000, task);
        assert_eq!(receipt.panel.summary, "已更新");
        assert_eq!(receipt.panel.detail, "第一项\n第二项");

        s.message = None;
        assert!(render(&s, 38000, Default::default()).panel.name.is_empty());
    }
    #[test]
    fn game_tracks_moves_ignores_other_foreground_and_never_defaults_to_primary() {
        let game = 1usize as HWND;
        let other = 2usize as HWND;
        let screen = Cell::new(Some(-1920));
        let resolve = |w| if w == game { screen.get() } else { None };
        assert_eq!(
            choose_screen([other, game, other], resolve),
            Some((game, -1920))
        );
        screen.set(Some(3840));
        assert_eq!(
            choose_screen([other, game, other], resolve),
            Some((game, 3840))
        );
        screen.set(None);
        assert_eq!(choose_screen([other, game, other], resolve), None);
    }
    #[test]
    fn island_keeps_its_receipts_and_never_confirms_the_prompt() {
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        TEST_SCREEN.set(Some(null_mut()));
        let confirmed = std::rc::Rc::new(Cell::new(None));
        let cb = confirmed.clone();
        on_confirm(move |v| {
            cb.set(Some(v));
            true
        });
        change(|s| s.enabled = true).unwrap();
        let hwnd = WINDOW.get();
        assert!(!hwnd.is_null());
        assert!(VIEW.with_borrow(Option::is_none));
        TEST_SCREEN.set(Some(monitor));
        fertilizer_set(Some(now_ms() + 100000)).unwrap();
        let a = notice_anchor();
        capture_progress(a, 5, "正在识别…");
        capture_progress(a, 5, "正在上架…\n神秘熊发箍");
        STATE.with_borrow(|s| {
            let msg = s.message.as_ref().unwrap();
            let panel = msg.kind.panel(&msg.body);
            assert_eq!(panel.summary, "正在上架…");
            assert_eq!(panel.detail, "神秘熊发箍");
        });
        assert!(!unlock_notice("不抢占识别"));
        dismiss_capture(4);
        assert_eq!(token(), Some(5));
        let receipt = "购买结果\n肉 × 1\n蛋 × 2\n奶 × 3";
        notice(receipt, 5500);
        dismiss_capture(5);
        fertilizer_set(Some(1)).unwrap();
        assert_eq!(hwnd, WINDOW.get());
        assert_eq!(
            VIEW.with_borrow(|v| {
                let p = &v.as_ref().unwrap().panel;
                format!("{}\n{}", p.summary, p.detail)
            }),
            receipt
        );
        unsafe {
            let mask = WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE;
            assert_eq!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & mask, mask);
            if EXCLUDED.get() {
                assert!(obstruction::safe_overlay(hwnd, false))
            }
            {
                let _hidden = hide_for_capture();
                assert!(HIDDEN.get());
                assert_eq!(IsWindowVisible(hwnd), 0);
            }
            assert!(!HIDDEN.get());
            SendMessageW(hwnd, WM_LBUTTONUP, 0, 0);
            assert_eq!(confirmed.get(), None);
            STATE.with_borrow_mut(|s| s.message.as_mut().unwrap().until = Instant::now());
            refresh();
            assert_eq!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & mask, mask);
            assert_eq!(
                SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0),
                MA_NOACTIVATE as isize
            );
            SendMessageW(hwnd, WM_LBUTTONUP, 0, 0);
            assert_eq!(confirmed.get(), None);
            fertilizer_set(None).unwrap();
            TEST_SCREEN.set(Some(null_mut()));
            refresh();
            assert!(VIEW.with_borrow(Option::is_none));
            TEST_SCREEN.set(Some(monitor));
            refresh();
            assert!(VIEW.with_borrow(Option::is_some));
            assert_eq!(hwnd, WINDOW.get());
            change(|s| s.enabled = false).unwrap();
            assert_eq!(IsWindow(hwnd), 0);
        }
    }
    #[test]
    fn fertilizer_due_fires_once_without_a_game_or_local_confirmation() {
        TEST_SCREEN.set(Some(null_mut()));
        let events = std::rc::Rc::new(RefCell::new(Vec::new()));
        let received = events.clone();
        on_due(move |deadline| received.borrow_mut().push(deadline));
        fertilizer_set(Some(now_ms() + 60_000)).unwrap();
        fertilizer_set(None).unwrap();
        assert!(events.borrow().is_empty());
        fertilizer_set(Some(1)).unwrap();
        assert_eq!(*events.borrow(), [1]);
        assert!(!important::visible());
        assert!(STATE.with_borrow(|s| !s.enabled && s.deadline == Some(1)));
        fertilizer_set(Some(1)).unwrap();
        unsafe { refresh() }
        assert_eq!(*events.borrow(), [1]);

        TEST_SCREEN.set(Some(unsafe {
            MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
        }));
        assert!(continuous(true));
        fertilizer_set(Some(2)).unwrap();
        assert_eq!(*events.borrow(), [1, 2]);
        assert!(!important::visible());
        assert!(continuous(false));
        assert!(important::visible());
        assert_eq!(*events.borrow(), [1, 2]);
        fertilizer_set(None).unwrap();
        assert!(!important::visible());
        assert!(WINDOW.get().is_null());
    }
    #[test]
    fn tracking_survives_receipts_tasks_and_capture_without_enabling_the_idle_island() {
        let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        TEST_SCREEN.set(Some(monitor));
        let first = "焕彩 · 三色锦鲤（右上）";
        let second = "金色 · 黑鱼（中间）";
        for text in [" ", "无效\0内容", &"字".repeat(241), &"行\n".repeat(9)] {
            assert_eq!(set_tracking(text, true), "failed");
        }
        assert_eq!(set_tracking(first, false), "failed");
        assert!(WINDOW.get().is_null());
        assert_eq!(set_tracking(first, true), "accepted");
        let hwnd = WINDOW.get();
        assert!(!hwnd.is_null());
        let view = || VIEW.with_borrow(|v| v.clone().unwrap());
        assert_eq!(view().tracking.as_ref(), first);
        assert_eq!(set_tracking(first, true), "accepted");
        assert_eq!(report_enhanced("sync", "已同步", false), "accepted");
        assert_eq!(view().panel.summary, "已同步");
        assert_eq!(report_enhanced("fruit", "读取耕地", true), "accepted");
        assert_eq!(view().panel.name, "培育");
        assert_eq!(report_enhanced("fruit", "读取耕地", true), "accepted");
        assert_eq!(report_enhanced("fruit", "已生成方案", false), "accepted");
        assert_eq!(view().panel.summary, "已生成方案");
        assert_eq!(report_enhanced("fruit", "已取消同步", false), "accepted");
        assert_eq!(view().panel.summary, "已取消同步");
        assert_eq!(report_enhanced("inventory", "正在读取", true), "accepted");
        assert_eq!(view().panel.name, "查看背包");
        assert_eq!(report_enhanced("market", "正在上传", true), "deferred");
        assert_eq!(report_enhanced("inventory", "已读取 2 种物品", false), "accepted");
        assert_eq!(view().panel.summary, "已读取 2 种物品");
        assert_eq!(view().tracking.as_ref(), first);
        assert_eq!(report_enhanced("inventory", "已取消", false), "accepted");
        assert_eq!(view().panel.summary, "已取消");
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        assert_eq!(view().panel.name, "行情上传");
        assert_eq!(report_enhanced("needs", "登记完成", false), "accepted");
        assert_eq!(view().panel.name, "图鉴登记");
        assert_eq!(view().panel.summary, "登记完成");
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        assert_eq!(view().tracking.as_ref(), first);
        assert!(continuous(true));
        capture_progress(notice_anchor(), 72, "正在识别");
        assert_eq!(set_tracking(second, true), "accepted");
        assert_eq!(report_enhanced("fruit", "读取未完成", false), "deferred");
        assert_eq!(token(), Some(72));
        assert_eq!(view().tracking.as_ref(), second);
        assert_eq!(view().panel.name, "持续录入");
        dismiss_capture(72);
        assert!(continuous(false));
        assert_eq!(view().panel.summary, "读取未完成");
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        let task = Notice::Cooking.panel("等待出锅");
        let snapshot = STATE.with_borrow(Clone::clone);
        let v = snapshot.view(0, 0, [0; 6], task.clone(), 96, [0; 4]);
        assert_eq!(v.panel, task);
        assert_eq!(v.tracking.as_ref(), second);
        TEST_SCREEN.set(Some(null_mut()));
        unsafe { refresh() }
        assert!(VIEW.with_borrow(Option::is_none));
        TEST_SCREEN.set(Some(monitor));
        unsafe { refresh() }
        assert_eq!(WINDOW.get(), hwnd);
        assert_eq!(view().tracking.as_ref(), second);
        assert_eq!(set_tracking(first, false), "failed");
        assert_eq!(view().tracking.as_ref(), second);
        assert_eq!(set_tracking("", false), "accepted");
        assert!(WINDOW.get().is_null());
        change(|s| s.enabled = true).unwrap();
        assert_eq!(set_tracking(first, true), "accepted");
        assert_eq!(set_tracking("", true), "accepted");
        assert!(view().tracking.is_empty());
        assert!(STATE.with_borrow(|s| s.enabled));
        shutdown();
    }
    #[test]
    fn help_reports_do_not_open_tracking_or_interrupt_continuous_recording() {
        TEST_SCREEN.set(Some(unsafe {
            MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
        }));
        let view = || VIEW.with_borrow(|v| v.clone().unwrap());
        assert_eq!(report_enhanced("help", "已开启", false), "accepted");
        assert_eq!(view().panel.name, "图鉴帮助");
        assert!(view().tracking.is_empty());
        assert!(continuous(true));
        for _ in 0..2 {
            assert_eq!(report_enhanced("help", "未确认房主，已跳过", false), "deferred");
        }
        assert_eq!(view().panel.name, "持续录入");
        assert!(continuous(false));
        assert_eq!(view().panel.name, "图鉴帮助");
        assert_eq!(view().panel.summary, "未确认房主，已跳过");
        assert_eq!(report_enhanced("help", "已提醒 1 位群友", false), "accepted");
        assert_eq!(view().panel.summary, "已提醒 1 位群友");
        assert!(view().tracking.is_empty());
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        assert!(WINDOW.get().is_null());
    }
    #[test]
    fn enhanced_reports_leave_capture_continuous_and_tasks_in_control() {
        TEST_SCREEN.set(Some(unsafe {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        }));
        assert_eq!(report_enhanced("unknown", "invalid", false), "failed");
        assert_eq!(report_enhanced("diagnostics", "正在打开日志目录", true), "accepted");
        assert_eq!(report_enhanced("diagnostics", "已请求系统打开日志目录", false), "accepted");
        assert_eq!(report_enhanced("diagnostics", "正在诊断运行环境", true), "accepted");
        assert_eq!(report_enhanced("diagnostics", "环境诊断 · 获取模块列表失败 · Win32 5", false), "accepted");
        assert_eq!(report_enhanced("tracking", "已开启", false), "accepted");
        assert_eq!(Notice::Panel.title(), "插件窗口");
        assert_eq!(VIEW.with_borrow(|v| v.as_ref().unwrap().panel.name), "生物追踪");
        assert_eq!(report_enhanced("sync", " ", false), "failed");
        assert_eq!(report_enhanced("enhanced", "已开启", false), "accepted");
        let panel = || VIEW.with_borrow(|v| v.as_ref().unwrap().panel.clone());
        assert_eq!(panel().name, "增强辅助");
        assert_eq!(report_enhanced("sync", "正在读取", true), "accepted");
        assert_eq!(panel().name, "数据同步");
        assert_eq!(report_enhanced("diagnostics", "无法打开日志目录", false), "deferred");
        assert_eq!(report_enhanced("qq", "正在发送", true), "deferred");
        assert_eq!(panel().name, "数据同步");
        capture_progress(notice_anchor(), 41, "正在识别");
        assert_eq!(report_enhanced("diagnostics", "环境诊断失败，请重试", false), "deferred");
        assert_eq!(report_enhanced("qq", "发送超时", false), "deferred");
        assert_eq!(report_enhanced("market", "正在上传", true), "deferred");
        assert_eq!(token(), Some(41));
        assert_eq!(panel().name, "手动识别");
        dismiss_capture(41);
        assert_eq!(panel().name, "数据同步");
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        assert_eq!(panel().name, "QQ 群");
        assert_eq!(panel().summary, "发送超时");
        assert_eq!(report_enhanced("market", "已确认 2 批\n菜价 3 · 商品 18", false), "deferred");
        assert_eq!(panel().name, "QQ 群");
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        assert_eq!(panel().name, "行情上传");
        assert_eq!(panel().detail, "菜价 3 · 商品 18");
        let mut snapshot = STATE.with_borrow(Clone::clone);
        assert!(snapshot.for_display(Instant::now(), true).message.is_none());
        assert!(continuous(true));
        assert_eq!(report_enhanced("diagnostics", "正在打开日志目录", true), "deferred");
        assert_eq!(report_enhanced("qq", "已取消绑定", false), "deferred");
        assert_eq!(report_enhanced("market", "请核对发布结果", false), "deferred");
        assert_eq!(panel().name, "持续录入");
        assert!(panel().detail.is_empty());
        assert!(continuous(false));
        assert_eq!(panel().summary, "已取消绑定");
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        assert_eq!(panel().summary, "请核对发布结果");
        STATE.with_borrow_mut(|s| s.enhanced.as_mut().unwrap().until = Instant::now());
        unsafe { refresh() }
        assert!(STATE.with_borrow(|s| s.enhanced.is_none()));
        assert!(WINDOW.get().is_null());
    }
    #[test]
    fn continuous_status_outlives_results_even_with_idle_island_off() {
        TEST_SCREEN.set(Some(unsafe {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        }));
        assert!(continuous(true));
        let panel = || VIEW.with_borrow(|v| v.as_ref().unwrap().panel.clone());
        assert_eq!(panel().name, "持续录入");
        assert!(panel().summary.contains("Alt+W 退出"));
        let text = "已上架 2 种商品\n商品甲、商品乙";
        Notice::Recognition.notify(text, 5500);
        Notice::Food.notify("过期的自动操作回执", 1000);
        assert_eq!(panel().detail, text);
        dismiss();
        assert_eq!(panel().name, "持续录入");
        assert!(panel().detail.is_empty());
        let item = |i| Recorded {
            key: format!("creatures:{i}"),
            value: 2,
            name: format!("生物{i}"),
            detail: "生物 · 2星".into(),
        };
        capture_history((0..8).map(item).collect());
        assert_eq!(panel().summary, "本轮 8 项 · 悬停查看 · Alt+W 退出");
        assert_eq!(panel().detail, "最近　生物0、生物1、生物2");
        let list = Roster {
            total: 1,
            history: Some(STATE.with_borrow(|s| s.history.clone())),
            page: 1,
            ..Default::default()
        };
        assert_eq!(list.total, 1);
        assert_eq!(list.list_len(), 8);
        assert_eq!(list.recorded().unwrap(), &[item(6), item(7)]);
        assert!(continuous(false));
        assert!(STATE.with_borrow(|s| s.history.is_empty()));
        assert!(WINDOW.get().is_null());
    }
    #[test]
    fn closed_idle_setting_still_allows_receipts_and_rescheduling() {
        fertilizer_set(Some(1)).unwrap();
        fertilizer_set(Some(now_ms() + 40000)).unwrap();
        assert!(!important::visible());
        assert!(STATE.with_borrow(|s| s.deadline.unwrap() > now_ms()));
        fertilizer_set(None).unwrap();
        assert!(WINDOW.get().is_null());
        assert!(unlock_notice("已录入"));
        assert!(!WINDOW.get().is_null());
        dismiss();
        assert!(WINDOW.get().is_null());
    }
}
