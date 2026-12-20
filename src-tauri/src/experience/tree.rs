//! Alt+F owns the normal experience input worker. A separate read-only HUD
//! sampler cannot delay key release, even when desktop capture stalls.
use super::*;
use crate::codex::win::island::Task;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

const STOP: &str = "自动砍树已停止";
const LOST: &str = "自动砍树已停止，请检查游戏窗口和鼠标位置";
const NO_FRAME: &str = "自动砍树已停止，无法获取有效游戏画面";
use crate::timing::{
    assist::{TREE_NO_FRAME, TREE_POLL as POLL},
    SHORTCUT_POLL, SHORTCUT_TIMEOUT,
};

pub(crate) fn stop_tree(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<Arc<Control>>() else {
        return false;
    };
    let mut target = state.tree_target.lock().unwrap();
    if target.take().is_none() || state.gate.load(SeqCst) & TREE == 0 {
        return false;
    }
    state.update(|v| v & !TREE);
    drop(target);
    let _ = app.run_on_main_thread(|| win::island::Notice::Tree.notify(STOP, 1200));
    true
}

const TREE_BLOCKED: u64 = COOKING | CLOSED | FAULT | UNAVAILABLE | TREE | REEL_ACTIVE;
fn request_tree(state: &Control) -> u64 {
    state.update_unless(TREE_BLOCKED, |v| v | TREE)
}
pub(crate) fn start_tree(app: &AppHandle, hwnd: usize, pid: u32) {
    let Some(state) = app.try_state::<Arc<Control>>() else {
        return;
    };
    let mut target = state.tree_target.lock().unwrap();
    let prior = request_tree(&state);
    let message = if prior & COOKING != 0 {
        "请先停止自动烹饪"
    } else if prior & TREE_BLOCKED != 0 {
        "自动砍树暂不可用"
    } else {
        *target = Some((hwnd, pid));
        "自动砍树已开始，再按 Alt+F 停止"
    };
    drop(target);
    let _ = app.run_on_main_thread(move || win::island::Notice::Tree.notify(message, 1000));
}

// Version 4 studio key/hold steps run once. The final loop is a jump only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Key(u16),
    Mouse,
    Wait,
}
use Action::{Key, Mouse, Wait};
const STEPS: [(Action, u64); 10] = [
    (Key(VK_W), 1000),
    (Wait, 50),
    (Mouse, 2500),
    (Wait, 50),
    (Key(VK_F), 1500),
    (Wait, 100),
    (Key(VK_D), 400),
    (Wait, 50),
    (Key(VK_F), 1500),
    (Wait, 50),
];
#[derive(Default)]
struct Progress {
    index: usize,
    elapsed: Duration,
    started: Option<Instant>,
    clear: u8,
}
impl Progress {
    fn observe(&mut self, low: Option<bool>) {
        self.clear = if low == Some(false) {
            (self.clear + 1).min(2)
        } else {
            0
        };
    }
    fn step(&self) -> Action {
        STEPS[self.index].0
    }
    fn pause(&mut self, now: Instant) {
        if let Some(start) = self.started.take() {
            self.elapsed += now.saturating_duration_since(start);
            if self.elapsed >= Duration::from_millis(STEPS[self.index].1) {
                self.index = (self.index + 1) % STEPS.len();
                self.elapsed = Duration::ZERO;
            }
        }
    }
    fn remaining(&self, now: Instant) -> Duration {
        let running = self
            .started
            .map_or(Duration::ZERO, |start| now.saturating_duration_since(start));
        Duration::from_millis(STEPS[self.index].1).saturating_sub(self.elapsed + running)
    }
}

struct TreeKey<'a>(&'a Control, u16);
impl Drop for TreeKey<'_> {
    fn drop(&mut self) {
        for _ in 0..12 {
            if input::send_key(self.1, &[KEYEVENTF_KEYUP]) == 1 {
                self.0.tree_key.store(0, SeqCst);
                return;
            }
            thread::sleep(POLL);
        }
        self.0.update(|v| (v & !(TREE | ENABLED)) | FAULT | CLOSED);
    }
}
pub(super) fn emergency_up(state: &Control) {
    let key = state.tree_key.load(SeqCst) as u16;
    if key != 0 {
        input::send_key(key, &[KEYEVENTF_KEYUP]);
    }
}
// Keep the ownership guards alive until the deadline, a pause or any exit.
#[allow(dead_code)]
enum Held<'a> {
    Keyboard(TreeKey<'a>),
    Pointer(input::Button<'a, fn(&[u32]) -> u32>),
}
fn begin<'a>(
    action: Action,
    lease: &Reservation<'a>,
    game: &Game,
) -> Result<Option<Held<'a>>, &'static str> {
    if !game.valid_for_feed() || !input::pointer_in_game(game) || !lease.valid() {
        return Err(LOST);
    }
    if input::occupied()
        || [VK_SHIFT, VK_W, VK_F, VK_D, VK_Z]
            .into_iter()
            .any(input::pressed)
    {
        return Err("自动砍树已停止，请松开鼠标和操作按键");
    }
    match action {
        Wait => Ok(None),
        Key(key) => {
            if input::send_key(key, &[0]) != 1 {
                return Err("系统未接受砍树按键");
            }
            lease.0.tree_key.store(key.into(), SeqCst);
            Ok(Some(Held::Keyboard(TreeKey(lease.0, key))))
        }
        Mouse => {
            let mut button = input::Button {
                state: lease.0,
                send: input::send as fn(&[u32]) -> u32,
                down: false,
            };
            button.press(true)?;
            Ok(Some(Held::Pointer(button)))
        }
    }
}

struct Reading {
    captured: Instant,
    low: Option<bool>,
    empty: bool,
    icons: feed::Icons,
}
impl Reading {
    // Stamina is transient. A usable frame without the low-stamina glyph
    // is sufficient, even if neither the number nor the Z keycap is visible.
    fn from_pixels(captured: Instant, pixels: &[u8]) -> Self {
        let low = (pixels.len() == 1280 * 720 * 4 && !black_frame(&pixels[HUD_ROW * 1280 * 4..]))
            .then(|| feed::detect(pixels));
        Self {
            captured,
            low,
            empty: low == Some(true) && feed::no_food(pixels),
            icons: if low.is_some() {
                feed::read(pixels)
            } else {
                feed::Icons::default()
            },
        }
    }
}

impl Progress {
    fn missing(&mut self, feeding: &mut Feeding) {
        self.observe(None);
        feeding.interrupt();
    }

    fn sample(
        &mut self,
        reading: Reading,
        feeding: &mut Feeding,
    ) -> Option<(bool, bool, feed::Availability)> {
        let Some(low) = reading.low else {
            self.missing(feeding);
            return None;
        };
        let availability = feeding
            .readiness
            .observe_sample(reading.icons, reading.captured, low);
        // Stop a running chop as soon as stamina is low, even before Z is eligible.
        // A hidden number during consumption is not a clear frame for restarting.
        self.observe(Some(low || availability.consuming));
        Some((low, reading.empty, availability))
    }
}
type Sample = Result<Option<Reading>, &'static str>;
fn sample(
    hwnd: usize,
    rect: RECT,
    tx: &mpsc::SyncSender<Sample>,
    done: &AtomicBool,
) -> Result<(), &'static str> {
    let mut source = Source::tree(hwnd as HWND, rect, hud)?;
    while !done.load(SeqCst) {
        let start = Instant::now();
        let reading = source
            .next()?
            .map(|frame| Reading::from_pixels(frame.captured, frame.bgra));
        if tx.send(Ok(reading)).is_err() {
            break;
        }
        thread::sleep(IDLE_INTERVAL.saturating_sub(start.elapsed()));
    }
    Ok(())
}

fn drive(
    lease: &Reservation<'_>,
    game: &Game,
    feeding: &mut Feeding,
    app: &AppHandle,
    rx: Receiver<Sample>,
) -> Result<(), &'static str> {
    let _status = Task::Tree.begin();
    let mut cycle = 1u64;
    let mut displayed = None;
    let mut show = |cycle: u64, index: usize, state: &'static str| {
        let current = (cycle, index, state);
        if displayed != Some(current) {
            displayed = Some(current);
            Task::Tree.update(
                format!("第 {cycle} 轮 · {state}"),
                format!("步骤 {}/{} · 自动补给开", index + 1, STEPS.len()),
            );
        }
    };
    let mut progress = Progress::default();
    show(cycle, progress.index, "检查体力");
    let mut held = None;
    let mut after = Instant::now();
    let mut seen = after;
    let mut last = after;
    let mut confirmed = false;
    while lease.valid() {
        if !game.valid_for_feed() || !input::pointer_in_game(game) {
            return Err(LOST);
        }
        let mut low = None;
        match rx.try_recv() {
            Ok(Err(reason)) => return Err(reason),
            Ok(Ok(None)) => {
                // Only a just-completed press may survive a brief empty poll.
                // No active tree input is held while waiting for that sample.
                if after <= last {
                    progress.missing(feeding);
                    confirmed = false;
                    show(cycle, progress.index, "暂停 · 等待画面");
                }
            }
            Ok(Ok(Some(reading))) => {
                // Discard frames captured during the press; they cannot confirm,
                // retry or erase the attempt just completed on the input thread.
                if reading.captured <= last || reading.captured.elapsed() > MAX_AGE {
                    progress.missing(feeding);
                    confirmed = false;
                } else if reading.captured > after {
                    if reading.captured.saturating_duration_since(last) > MAX_AGE {
                        progress.missing(feeding);
                        confirmed = false;
                    }
                    last = reading.captured;
                    low = progress.sample(reading, feeding);
                    if low.is_some() {
                        seen = last;
                    } else {
                        confirmed = false;
                    }
                }
            }
            Err(TryRecvError::Disconnected) => return Err(NO_FRAME),
            Err(TryRecvError::Empty) => (),
        }
        let stale = last.elapsed() > MAX_AGE;
        if stale {
            progress.missing(feeding);
            low = None;
            confirmed = false;
        }
        if seen.elapsed() > TREE_NO_FRAME {
            return Err(NO_FRAME);
        }
        let now = Instant::now();
        if progress.clear < 2 || progress.remaining(now).is_zero() {
            drop(held.take());
            let previous = progress.index;
            progress.pause(Instant::now());
            if progress.index < previous {
                cycle = cycle.saturating_add(1);
            }
            if !lease.valid() {
                break;
            }
        }
        if let Some((hungry, empty, availability)) = low {
            confirmed = availability.confirmed || (confirmed && availability.consuming);
            if hungry {
                diag::hit(Feature::Feed);
            }
            match feeding.decide(hungry, empty, true, &availability) {
                FeedAction::Notify => {
                    let token = lease.1;
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        if handle.state::<Arc<Control>>().gate.load(SeqCst) == token
                            && win::game_foreground()
                        {
                            win::food_notice("食物不足，自动砍树已暂停，请补充食物");
                        }
                    });
                }
                FeedAction::Press => {
                    let result = input::perform_feed(lease, game, last);
                    after = if result == input::FeedResult::Handled {
                        Instant::now()
                    } else {
                        last
                    };
                    feeding.finish(result);
                    if result == input::FeedResult::Failed {
                        return Err("自动砍树已停止，喂食按键发送失败");
                    }
                }
                FeedAction::None => (),
            }
            if hungry || availability.consuming {
                show(
                    cycle,
                    progress.index,
                    if empty {
                        "暂停 · 请补充食物"
                    } else if confirmed {
                        "暂停 · 喂食成功"
                    } else if availability.consuming {
                        "暂停 · 进食中"
                    } else if !availability.ready {
                        "暂停 · 等待喂食"
                    } else {
                        "暂停 · 自动喂食"
                    },
                );
            } else if progress.clear < 2 {
                show(cycle, progress.index, "复核体力");
            }
        } else if stale || (progress.clear == 0 && last > seen) {
            show(cycle, progress.index, "暂停 · 等待画面");
        }
        if progress.clear == 2 && progress.started.is_none() && lease.valid() {
            held = begin(progress.step(), lease, game)?;
            progress.started = Some(Instant::now());
            let action = match progress.step() {
                Key(VK_W) => "按住 W",
                Key(VK_D) => "按住 D",
                Key(VK_F) => "按住 F",
                Key(_) => "按住按键",
                Mouse => "按住左键",
                Wait => "动作间隔",
            };
            show(cycle, progress.index, action);
        }
        thread::park_timeout(POLL.min(progress.remaining(Instant::now())));
    }
    Ok(())
}

fn session(
    state: &Control,
    token: u64,
    target: (usize, u32),
    feeding: &mut Feeding,
    app: &AppHandle,
) -> Result<(), &'static str> {
    let Some(lease) = state.reserve(token) else {
        return Err("其他自动操作正在运行");
    };
    let game = Game::bind(Some(hud))?;
    if (game.hwnd as usize, game.pid) != target {
        return Err(LOST);
    }
    let start = Instant::now();
    while input::pressed(VK_MENU) || input::pressed(VK_F) {
        if !lease.valid() {
            return Ok(());
        }
        if !game.valid_for_feed() || start.elapsed() > SHORTCUT_TIMEOUT {
            return Err("请松开 Alt+F 后重试");
        }
        thread::park_timeout(SHORTCUT_POLL);
    }
    let done = AtomicBool::new(false);
    let rect = game.rect;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::scope(|scope| {
        let stop = &done;
        thread::Builder::new()
            .name("tree-hud".into())
            .spawn_scoped(scope, move || {
                if let Err(reason) = sample(target.0, rect, &tx, stop) {
                    let _ = tx.send(Err(reason));
                }
            })
            .map_err(|_| "无法启动体力检测")?;
        let result = drive(&lease, &game, feeding, app, rx);
        done.store(true, SeqCst);
        result
    })
}

pub(super) fn run(state: &Control, token: u64, feeding: &mut Feeding, app: &AppHandle) {
    let Some(target) = *state.tree_target.lock().unwrap() else {
        return;
    };
    let result = session(state, token, target, feeding, app);
    let mut active = state.tree_target.lock().unwrap();
    let current = state.gate.load(SeqCst);
    if current == token {
        active.take();
        state.update(|v| v & !TREE);
        if let Err(reason) = result {
            let reason = win::explain(reason);
            let _ = app.run_on_main_thread(move || win::island::Notice::Tree.notify(&reason, 5500));
        }
    } else if current & TREE == 0 {
        active.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_stamina_starts_and_resumes_but_invalid_frames_do_not() {
        let now = Instant::now();
        let hidden = vec![95; 1280 * 720 * 4];
        let black = vec![0; 1280 * 720 * 4];
        let mut p = Progress::default();
        for _ in 0..2 {
            for pixels in [&hidden[..], &black, &hidden, &hidden[..12]] {
                p.observe(Reading::from_pixels(now, pixels).low);
                assert!(p.clear < 2);
            }
            for _ in 0..2 {
                p.observe(Reading::from_pixels(now, &hidden).low);
            }
            assert_eq!(p.clear, 2);
            p.observe(Some(true));
            assert_eq!(p.clear, 0);
        }
    }
    #[test]
    fn low_stamina_pauses_before_ready_and_consuming_holds_the_pause() {
        let mut p = Progress {
            clear: 2,
            ..Default::default()
        };
        let mut f = Feeding::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let frame = |ms, low, running, cup| Reading {
            captured: at(ms),
            low: Some(low),
            empty: false,
            icons: feed::Icons { running, cup },
        };
        let (_, _, a) = p.sample(frame(0, true, false, false), &mut f).unwrap();
        assert_eq!(p.clear, 0);
        assert_eq!(f.decide(true, false, true, &a), FeedAction::None);
        p.missing(&mut f);
        let (_, _, a) = p.sample(frame(80, true, true, false), &mut f).unwrap();
        assert_eq!(p.clear, 0);
        assert_eq!(f.decide(true, false, true, &a), FeedAction::Press);
        f.finish(input::FeedResult::Handled);
        // A successful press starts the burst; another fresh low frame is enough.
        let (_, _, a) = p.sample(frame(160, true, false, false), &mut f).unwrap();
        assert_eq!(f.decide(true, false, true, &a), FeedAction::Press);
        f.finish(input::FeedResult::Handled);
        for ms in (240..=2560).step_by(80) {
            let (_, _, a) = p.sample(frame(ms, true, true, true), &mut f).unwrap();
            assert_eq!(a.confirmed, ms == 240);
            assert!(a.consuming);
            assert_eq!(p.clear, 0);
            assert_eq!(f.decide(true, false, true, &a), FeedAction::None);
        }
        // The low number can outlast the cup.
        for ms in (2640..=3440).step_by(80) {
            let (_, _, a) = p.sample(frame(ms, true, true, false), &mut f).unwrap();
            assert_eq!(p.clear, 0);
            assert_eq!(f.decide(true, false, true, &a), FeedAction::None);
        }
        p.sample(frame(3520, false, true, false), &mut f).unwrap();
        assert_eq!(p.clear, 1);
        p.sample(frame(3600, false, true, false), &mut f).unwrap();
        assert_eq!(p.clear, 2);
        let (_, _, a) = p.sample(frame(3680, true, true, false), &mut f).unwrap();
        assert_eq!(f.decide(true, false, true, &a), FeedAction::Press);
    }
    #[test]
    fn missing_sample_interrupts_hold_until_two_new_confirmations() {
        let start = Instant::now();
        let mut p = Progress {
            index: 2,
            started: Some(start),
            clear: 2,
            ..Default::default()
        };
        let timeout = start + Duration::from_micros(133271);
        p.observe(Reading::from_pixels(start, &[]).low);
        assert_eq!(p.clear, 0);
        p.pause(timeout);
        let left = p.remaining(timeout);
        assert!(p.started.is_none());
        for _ in 0..8 {
            p.observe(None);
        }
        p.observe(Some(false));
        assert_eq!(p.clear, 1);
        p.observe(Some(false));
        assert_eq!(p.clear, 2);
        assert_eq!(p.remaining(timeout + Duration::from_secs(1)), left);
    }
    #[test]
    fn studio_cycle_keeps_individual_holds_and_delays() {
        let mut p = Progress::default();
        let start = Instant::now();
        let mut now = start;
        let mut actions = vec![];
        for _ in 0..10 {
            if p.step() != Wait {
                actions.push((p.step(), now.duration_since(start).as_millis()));
            }
            p.started = Some(now);
            now += p.remaining(now);
            p.pause(now);
        }
        assert_eq!(
            actions,
            [
                (Key(VK_W), 0),
                (Mouse, 1050),
                (Key(VK_F), 3600),
                (Key(VK_D), 5200),
                (Key(VK_F), 5650)
            ]
        );
        assert_eq!(now.duration_since(start), Duration::from_millis(7200));
        assert_eq!(p.step(), Key(VK_W));
    }
    #[test]
    fn paused_chop_resumes_only_remaining_time_after_two_valid_frames() {
        let start = Instant::now();
        let mut p = Progress {
            index: 2,
            started: Some(start),
            clear: 2,
            ..Default::default()
        };
        p.observe(Some(true));
        assert_eq!(p.clear, 0);
        p.pause(start + Duration::from_millis(700));
        let mut f = Feeding::default();
        assert_eq!(f.observe(true, true, true), FeedAction::Notify);
        assert_eq!(f.observe(true, true, true), FeedAction::None);
        assert_eq!(f.observe(true, false, true), FeedAction::None);
        assert_eq!(f.observe(true, false, true), FeedAction::Press);
        f.finish(input::FeedResult::Handled);
        for hud in [
            None,
            Some(false),
            Some(true),
            Some(false),
            None,
            Some(false),
        ] {
            p.observe(hud);
            assert!(p.clear < 2);
        }
        p.observe(Some(false));
        assert_eq!(p.clear, 2);
        let resumed = start + Duration::from_secs(20);
        assert_eq!(p.step(), Mouse);
        assert_eq!(p.remaining(resumed), Duration::from_millis(1800));
        p.started = Some(resumed);
        p.pause(resumed + Duration::from_millis(1800));
        assert_eq!(p.step(), Wait);
        assert_eq!(p.remaining(resumed), Duration::from_millis(50));
    }
    #[test]
    fn tree_shortcut_does_not_interrupt_a_reel_even_while_released() {
        let state = Control::default();
        state.update(|_| REEL | FEEDING);
        let token = state.gate.load(SeqCst);
        let lease = state.reserve_reel(token).unwrap();
        for down in [true, false] {
            state.down.store(down, SeqCst);
            assert_ne!(request_tree(&state) & TREE_BLOCKED, 0);
            assert!(lease.valid());
            assert_eq!(state.gate.load(SeqCst) & TREE, 0);
        }
        drop(lease);
        assert_eq!(request_tree(&state), token);
        assert_ne!(state.gate.load(SeqCst) & TREE, 0);
        assert!(state.reserve_reel(token).is_none());
    }

    #[test]
    fn tree_reserves_input_without_changing_switches_and_stop_invalidates_lease() {
        for selected in [0, REEL, ENABLED] {
            let state = Control::default();
            state.update(|_| selected | TREE);
            let token = state.gate.load(SeqCst);
            let lease = state.reserve(token).unwrap();
            assert!(!state.pause());
            assert!(lease.valid());
            assert!(state.reserve_action(token, false).is_none());
            assert_eq!(state.status().feeding, selected & FEEDING != 0);
            state.update(|v| v & !TREE);
            assert!(!lease.valid());
            drop(lease);
            assert_eq!(state.gate.load(SeqCst) & (ENABLED | TREE | BUSY), selected);
            assert!(state.pause());
            assert!(state.reserve(state.gate.load(SeqCst)).is_none());
        }
    }
}
