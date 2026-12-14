//! Alt+F owns the normal experience input worker. A separate read-only HUD
//! sampler cannot delay key release, even when desktop capture stalls.
use super::*;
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
    let _ = app.run_on_main_thread(|| win::notice(STOP, 1200));
    true
}

pub(crate) fn start_tree(app: &AppHandle, hwnd: usize, pid: u32) {
    let Some(state) = app.try_state::<Arc<Control>>() else {
        return;
    };
    let mut target = state.tree_target.lock().unwrap();
    let blocked = COOKING | CLOSED | FAULT | UNAVAILABLE | TREE;
    let current = state.gate.load(SeqCst);
    let prior = if current & blocked == 0 {
        state.update(|v| if v & blocked == 0 { v | TREE } else { v })
    } else {
        current
    };
    let message = if prior & COOKING != 0 {
        "请先停止自动烹饪"
    } else if prior & blocked != 0 {
        "自动砍树暂不可用"
    } else {
        *target = Some((hwnd, pid));
        "自动砍树已开始，再按 Alt+F 停止"
    };
    drop(target);
    let _ = app.run_on_main_thread(move || win::notice(message, 1000));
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
    food: Option<Food>,
}
#[derive(Debug, PartialEq)]
enum Food {
    Empty,
    Eating,
    Available,
}
// Only the controller can end recovery. A low frame queued while the sampler
// skipped the slot check cannot authorize input, even just after recovery.
fn check_slot(feeding: &mut Feeding, hungry: bool, food: Option<Food>) -> Option<bool> {
    if feeding.waiting(hungry, food == Some(Food::Eating)) || (hungry && food.is_none()) {
        return None;
    }
    Some(food == Some(Food::Empty))
}
impl Reading {
    // Stamina is transient. A usable frame without the low-stamina glyph
    // is sufficient, even if neither the number nor the Z keycap is visible.
    fn from_pixels(captured: Instant, pixels: &[u8], waiting: bool) -> Self {
        let low = (pixels.len() == 1280 * 720 * 4 && !black_frame(&pixels[HUD_ROW * 1280 * 4..]))
            .then(|| feed::detect(pixels));
        Self {
            captured,
            low,
            food: (low == Some(true) && !waiting).then(|| {
                if feed::eating(pixels) {
                    Food::Eating
                } else if feed::no_food(pixels) {
                    Food::Empty
                } else {
                    Food::Available
                }
            }),
        }
    }
}
type Sample = Result<Reading, &'static str>;
fn sample(
    hwnd: usize,
    rect: RECT,
    tx: &mpsc::SyncSender<Sample>,
    done: &AtomicBool,
    waiting: &AtomicBool,
) -> Result<(), &'static str> {
    let mut source = Source::with_region(hwnd as HWND, rect, Some(hud), false, false)?;
    while !done.load(SeqCst) {
        let start = Instant::now();
        let reading = match source.next()? {
            Some(frame) => Reading::from_pixels(frame.captured, frame.bgra, waiting.load(SeqCst)),
            None => Reading::from_pixels(start, &[], false),
        };
        let low = reading.low == Some(true);
        if tx.send(Ok(reading)).is_err() {
            break;
        }
        let interval = if low {
            Duration::from_millis(FEED_INTERVAL_MS)
        } else {
            IDLE_INTERVAL
        };
        thread::sleep(interval.saturating_sub(start.elapsed()));
    }
    Ok(())
}

fn drive(
    lease: &Reservation<'_>,
    game: &Game,
    feeding: &mut Feeding,
    app: &AppHandle,
    rx: Receiver<Sample>,
    waiting: &AtomicBool,
) -> Result<(), &'static str> {
    let mut progress = Progress::default();
    let mut held = None;
    let mut after = Instant::now();
    let mut seen = after;
    let mut last = after;
    while lease.valid() {
        if !game.valid_for_feed() || !input::pointer_in_game(game) {
            return Err(LOST);
        }
        let mut low = None;
        match rx.try_recv() {
            Ok(result) => {
                let reading = result?;
                if reading.captured > after && reading.captured.elapsed() <= MAX_AGE {
                    if reading.captured.saturating_duration_since(last) > MAX_AGE {
                        progress.observe(None);
                        feeding.clear_seen = false;
                    }
                    last = reading.captured;
                    if reading.low.is_some() {
                        seen = last;
                    }
                    progress.observe(reading.low);
                    low = reading.low.map(|value| (value, reading.food));
                } else {
                    progress.observe(None);
                }
            }
            Err(TryRecvError::Disconnected) => return Err(NO_FRAME),
            Err(TryRecvError::Empty) => (),
        }
        if last.elapsed() > MAX_AGE {
            progress.observe(None);
        }
        if progress.clear == 0 && low.is_none() {
            feeding.restock_seen = false;
            feeding.clear_seen = false;
        }
        if seen.elapsed() > TREE_NO_FRAME {
            return Err(NO_FRAME);
        }
        let now = Instant::now();
        if progress.clear < 2 || progress.remaining(now).is_zero() {
            drop(held.take());
            progress.pause(Instant::now());
            if !lease.valid() {
                break;
            }
        }
        if let Some((hungry, food)) = low {
            let slot = check_slot(feeding, hungry, food);
            waiting.store(feeding.eating, SeqCst);
            let Some(empty) = slot else { continue };
            if hungry {
                diag::hit(Feature::Feed);
            }
            match feeding.observe(hungry, empty, true, Instant::now()) {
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
                    after = Instant::now();
                    feeding.finish(result, after);
                    if result == input::FeedResult::Failed {
                        return Err("自动砍树已停止，喂食按键发送失败");
                    }
                }
                FeedAction::None if hungry && !empty => {
                    diag::blocked(Feature::Feed, wait_reason(&feeding.repeat, Instant::now()))
                }
                _ => (),
            }
        }
        if progress.clear == 2 && progress.started.is_none() && lease.valid() {
            held = begin(progress.step(), lease, game)?;
            progress.started = Some(Instant::now());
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
    let waiting = &AtomicBool::new(feeding.eating);
    let rect = game.rect;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::scope(|scope| {
        let stop = &done;
        thread::Builder::new()
            .name("tree-hud".into())
            .spawn_scoped(scope, move || {
                if let Err(reason) = sample(target.0, rect, &tx, stop, waiting) {
                    let _ = tx.send(Err(reason));
                }
            })
            .map_err(|_| "无法启动体力检测")?;
        let result = drive(&lease, &game, feeding, app, rx, waiting);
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
            let _ = app.run_on_main_thread(move || win::notice(reason, 2500));
        }
    } else if current & TREE == 0 {
        active.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skipped_slot_checks_cannot_trigger_feeding_after_recovery() {
        let mut f = Feeding::default();
        assert_eq!(check_slot(&mut f, true, Some(Food::Eating)), None);
        assert_eq!(check_slot(&mut f, true, Some(Food::Available)), None);
        assert_eq!(check_slot(&mut f, false, None), None);
        assert_eq!(check_slot(&mut f, false, None), Some(false));
        assert!(!f.eating);
        assert_eq!(check_slot(&mut f, true, None), None);
        assert_eq!(check_slot(&mut f, true, Some(Food::Empty)), Some(true));
        assert_eq!(check_slot(&mut f, true, Some(Food::Available)), Some(false));
    }

    #[test]
    fn replay_eating_banner_and_low_stamina() {
        use crate::realtime::scaler::Scaler;
        use std::{fs, io::BufReader};
        let Some(root) = std::env::var_os("FEED_REPLAY_DIR") else {
            return;
        };
        let mut count = 0;
        for entry in fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            let mut reader = png::Decoder::new(BufReader::new(fs::File::open(&path).unwrap()))
                .read_info()
                .unwrap();
            let mut buf = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut buf).unwrap();
            assert_eq!(info.color_type, png::ColorType::Rgba);
            let pixels = Scaler::assists(
                info.width as usize,
                info.height as usize,
                true,
                false,
                false,
            )
            .normalize(&buf[..info.buffer_size()]);
            let sample = Reading::from_pixels(Instant::now(), &pixels, false);
            let positive = path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("eat-");
            assert_eq!(feed::eating(&pixels), positive, "{path:?}");
            if positive {
                assert_eq!(sample.low, Some(true), "{path:?}");
                assert_eq!(sample.food, Some(Food::Eating));
                let paused = Reading::from_pixels(Instant::now(), &pixels, true);
                assert_eq!(paused.low, Some(true));
                assert_eq!(paused.food, None);
                count += 1;
            }
        }
        assert!(count > 0);
    }

    #[test]
    fn hidden_stamina_starts_and_resumes_but_invalid_frames_do_not() {
        let now = Instant::now();
        let hidden = vec![95; 1280 * 720 * 4];
        let black = vec![0; 1280 * 720 * 4];
        let mut p = Progress::default();
        for _ in 0..2 {
            for pixels in [&hidden[..], &black, &hidden, &hidden[..12]] {
                p.observe(Reading::from_pixels(now, pixels, true).low);
                assert!(p.clear < 2);
            }
            for _ in 0..2 {
                p.observe(Reading::from_pixels(now, &hidden, true).low);
            }
            assert_eq!(p.clear, 2);
            p.observe(Some(true));
            assert_eq!(p.clear, 0);
        }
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
        assert_eq!(f.observe(true, true, true, start), FeedAction::Notify);
        assert_eq!(f.observe(true, true, true, start), FeedAction::None);
        assert_eq!(f.observe(true, false, true, start), FeedAction::None);
        assert_eq!(f.observe(true, false, true, start), FeedAction::Press);
        f.finish(input::FeedResult::Handled, start);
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
