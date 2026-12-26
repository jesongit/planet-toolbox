//! Alt+F on the spare bag. Each click consumes a pair of fresh observations.
//! Advance when the drop button disappears, without checking the old slot.
mod vision;
use super::{diag::AltF, dialog_click, input, Game, Reason, Reservation, Source, MAX_AGE};
use crate::{codex::win::island::Task, timing::backpack as pace};
use std::{thread, time::Instant};
pub(super) const CANCELLED: &str = "已取消一键丢东西";
pub(super) const TIMEOUT: &str = "等待备用背包画面超时，请重试";

const SLOTS: u32 = 32;
const FULL: &str = "周围没有空间堆放物品了，已停止丢东西";
const PROMPT: &str = "发现游戏提示，已停止丢东西，请核对";
const LOST: &str = "未确认右上角「备用」，已停止丢东西";
const DETAIL: &str = "请收起物品详情，再按 Alt+F";
const GRID: &str = "背包格子画面不稳定，已停止丢东西";
const NO_DIALOG: &str = "等待物品详情出现超时，已停止丢东西";
const MISSING: &str = "点击物品后未识别到「丢在地上」，已停止";
const FIRST: &str = "第一次点击后「丢在地上」未消失，已停止";
const SECOND: &str = "第二次点击后「丢在地上」未消失，已停止";
const UNCLEAR: &str = "无法确认「丢在地上」按钮是否消失，已停止";
const STALE: &str = "背包画面中断，已停止丢东西";
const FOCUS: &str = "游戏失去前台，已停止丢东西";
const BLOCKED: &str = "游戏窗口变化或被遮挡，已停止丢东西";
const MANUAL: &str = "检测到手动操作，已停止丢东西";
const GUARD: &str = "未确认安全落点，已停止丢东西";
type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn reason(error: &str) -> &'static str {
    match error {
        LOST => "missing_spare",
        TIMEOUT => "timeout_spare",
        CANCELLED => "cancelled",
        "Alt+F 画面已过期，请重试" => "stale_frame",
        "请结束对话后再按 Alt+F" => "dialogue",
        FULL => "no_space",
        PROMPT => "game_prompt",
        DETAIL => "timeout_menu_open",
        GRID => "timeout_grid",
        NO_DIALOG => "timeout_dialog_missing",
        MISSING => "timeout_drop_missing",
        FIRST => "timeout_first_visible",
        SECOND => "timeout_second_visible",
        UNCLEAR => "timeout_button_unclear",
        STALE => "stale_frame",
        FOCUS | crate::codex::win::FOREGROUND => "focus_lost",
        BLOCKED | crate::codex::win::OBSCURED => "window_blocked",
        MANUAL | input::OCCUPIED => "manual_input",
        input::OUTSIDE => "pointer_outside",
        input::FAILED => "input_failed",
        GUARD => "click_guard",
        "无法移动到目标位置" => "move_failed",
        "点击中断，已停止丢东西" => "click_interrupted",
        _ => "capture_failed",
    }
}

pub(super) fn check(a: &[u8]) -> Result<()> {
    if !vision::spare(a) {
        return Err(LOST);
    }
    if let Some(reason) = vision::banner(a) {
        return Err(reason);
    }
    Ok(())
}

// The grid follows the curved left edge of the bag.
fn slot(index: u32) -> Option<(i32, i32)> {
    let &(x, y) = [
        (936, 99),
        (928, 167),
        (923, 236),
        (920, 305),
        (919, 374),
        (920, 443),
        (921, 512),
        (925, 581),
    ]
    .get((index / 4) as usize)?;
    let col = (index % 4) as i32;
    Some((x + 70 * col, y + 2 * col))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Click {
    Item(u32),
    Drop,
    Quantity,
}
impl Click {
    pub(super) fn point(self) -> Option<(i32, i32)> {
        match self {
            Self::Item(i) => slot(i),
            // Keep the pointer on the face, clear of all four glyphs on retries.
            Self::Drop => Some((815, 475)),
            Self::Quantity => Some((805, 553)),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Menu {
    Closed,
    Detail,
    DropUnclear,
    QuantityUnclear,
    Conflict,
    Drop,
    Quantity,
}

#[derive(Default)]
struct Sequence {
    menu: Option<Menu>,
    retry_at: Option<Instant>,
    step_started: Option<Instant>,
    previous: Option<(Action, Instant)>,
    next: u32,
    last: Option<Click>,
    count: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Wait,
    Click(Click),
    Done,
}
impl Sequence {
    // The item can be retried only until the dialog first appears. After
    // that, follow the buttons without checking the ring or the old icon.
    fn read(&mut self, a: &[u8]) -> Result<Action> {
        check(a)?;
        let mut menu = vision::menu(a);
        if matches!(self.last, Some(Click::Item(_))) && menu == Menu::Closed && vision::detail(a) {
            menu = Menu::Detail;
        }
        self.menu = Some(menu);
        if let Some(Click::Item(i)) = self.last {
            // Once any dialog is visible, a fading or covered button must
            // never re-arm item clicks. Only an identified Drop can proceed.
            if menu != Menu::Closed {
                self.retry_at = None;
            } else if self.retry_at.is_some() && vision::occupied(a, i) {
                return Ok(Action::Click(Click::Item(i)));
            }
        }
        Ok(self.candidate(menu, |start| vision::next_item(a, start)))
    }

    fn sent(&mut self, click: Click, now: Instant) {
        // Time out only while we cannot find a safe target to click.
        debug_assert_eq!(self.last, Some(click));
        self.step_started = Some(now);
        self.retry_at = Some(now + pace::RETRY);
    }

    fn expired(&self, now: Instant) -> bool {
        self.step_started
            .is_some_and(|start| now.saturating_duration_since(start) >= pace::STEP)
    }

    fn stage(&self) -> &'static str {
        match self.last {
            None => "scan",
            Some(Click::Item(_)) => "item",
            Some(Click::Drop) => "drop_1",
            Some(Click::Quantity) => "drop_2",
        }
    }

    fn timeout(&self) -> &'static str {
        match (self.last, self.menu) {
            (None, None | Some(Menu::Closed)) => GRID,
            (None, _) => DETAIL,
            (Some(Click::Item(_)), _) if self.retry_at.is_some() => NO_DIALOG,
            (Some(Click::Item(_)), _) => MISSING,
            (Some(Click::Drop), Some(Menu::Drop | Menu::Quantity)) => FIRST,
            (Some(Click::Quantity), Some(Menu::Drop | Menu::Quantity)) => SECOND,
            _ => UNCLEAR,
        }
    }

    fn candidate(&self, menu: Menu, find: impl FnOnce(u32) -> Action) -> Action {
        match (self.last, menu) {
            (None | Some(Click::Drop | Click::Quantity), Menu::Closed) => find(self.next),
            (Some(_), Menu::Drop) => Action::Click(Click::Drop),
            (Some(Click::Drop | Click::Quantity), Menu::Quantity) => Action::Click(Click::Quantity),
            _ => Action::Wait,
        }
    }

    fn observe(&mut self, current: Action, now: Instant) -> Action {
        if current == Action::Wait {
            self.previous = None;
            return Action::Wait;
        }
        let Some((_, since)) = self.previous.filter(|(candidate, _)| *candidate == current) else {
            self.previous = Some((current, now));
            return Action::Wait;
        };
        if now <= since {
            return Action::Wait;
        }
        // A repeat requires two new observations of this exact target.
        // Never advance the slot or the processed count for a retry.
        if self.last.map(Action::Click) == Some(current) {
            if !self.retry_at.is_some_and(|due| now >= due) {
                return Action::Wait;
            }
            self.previous = None;
            return current;
        }
        // The first button can flash back just before the no-space banner.
        // Measure stability from its return, not from the last quantity press.
        if self.last == Some(Click::Quantity)
            && current == Action::Click(Click::Drop)
            && now.duration_since(since) < pace::RETRY
        {
            return Action::Wait;
        }
        if matches!(current, Action::Click(Click::Item(_)) | Action::Done) && self.last.is_some() {
            // The quantity panel can vanish for two frames before the
            // original button and the out-of-space banner return.
            if now.duration_since(since) < pace::BUTTON_GONE {
                return Action::Wait;
            }
            self.count += 1;
        }
        self.previous = None;
        self.retry_at = None;
        if let Action::Click(click) = current {
            if let Click::Item(i) = click {
                self.next = i + 1;
            }
            self.last = Some(click);
        }
        current
    }
}

pub(super) fn run(lease: &Reservation<'_>, game: &Game, trace: AltF) -> Result<()> {
    let _status = Task::Backpack.begin();
    let mut sequence = Sequence::default();
    trace.log(0, "scan", "start", "spare_confirmed");
    let result = drive(lease, game, trace, &mut sequence);
    let outcome = match result {
        Ok(code) => code,
        Err(error) => reason(error),
    };
    trace.log(sequence.next, sequence.stage(), "stop", outcome);
    result.map(|_| ())
}

fn drive(
    lease: &Reservation<'_>,
    game: &Game,
    trace: AltF,
    sequence: &mut Sequence,
) -> Result<&'static str> {
    let mut source = Source::new(game.hwnd, game.rect)?;
    let mut last = Instant::now();
    sequence.step_started = Some(last);
    let mut before = input::last_input();
    while lease.valid() {
        if !game.valid() {
            return Err(if game.invalid_reason() == Reason::Focus {
                FOCUS
            } else {
                BLOCKED
            });
        }
        if !input::pointer_in_game(game) {
            return Err(input::OUTSIDE);
        }
        if input::occupied() || input::last_input() != before {
            return Err(MANUAL);
        }
        if last.elapsed() > MAX_AGE {
            return Err(STALE);
        }
        if sequence.expired(Instant::now()) {
            return Err(sequence.timeout());
        }
        if let Some(f) = source.next()? {
            if f.captured <= last
                || f.captured.elapsed() > MAX_AGE
                || f.captured.duration_since(last) > MAX_AGE
            {
                return Err(STALE);
            }
            last = f.captured;
            let old_menu = sequence.menu;
            let view = match sequence.read(f.bgra) {
                // Freeze on the first banner frame. During fade-in we only
                // refine the message, with no path back to another click.
                Err(PROMPT) => {
                    for _ in 0..pace::BANNER_SAMPLES {
                        thread::park_timeout(pace::SAMPLE);
                        if !lease.valid() || !game.valid() {
                            break;
                        }
                        if let Ok(Some(next)) = source.next() {
                            if check(next.bgra) == Err(FULL) {
                                return Err(FULL);
                            }
                        }
                    }
                    return Err(PROMPT);
                }
                v => v?,
            };
            let slot = sequence.next;
            let stage = sequence.stage();
            if sequence.menu != old_menu {
                let state = match sequence.menu {
                    Some(Menu::Drop) => "drop_1",
                    Some(Menu::Quantity) => "drop_2",
                    Some(Menu::Detail) => "detail",
                    Some(Menu::DropUnclear) => "drop_1_label_unclear",
                    Some(Menu::QuantityUnclear) => "drop_2_label_unclear",
                    Some(Menu::Conflict) => "drop_label_conflict",
                    _ => "closed",
                };
                trace.log(slot, stage, "menu", state);
            }
            let count = sequence.count;
            let action = sequence.observe(view, last);
            if sequence.count != count {
                trace.log(slot, stage, "advance", "button_gone");
            }
            match action {
                Action::Wait => {}
                Action::Done => {
                    crate::codex::win::island::Notice::General.notify(
                        &format!("备用背包当前可见整行已处理，共 {} 格", sequence.count),
                        3500,
                    );
                    return Ok("visible_rows_complete");
                }
                Action::Click(click) => {
                    if sequence.retry_at.is_some() {
                        let reason = match click {
                            Click::Item(_) => "dialog_absent",
                            Click::Drop | Click::Quantity => "button_still_visible",
                        };
                        trace.log(sequence.next, sequence.stage(), "retry", reason);
                    }
                    trace.log(
                        sequence.next,
                        sequence.stage(),
                        "planned",
                        "spare_confirmed",
                    );
                    dialog_click::perform(
                        lease,
                        game,
                        last,
                        dialog_click::Target::Backpack(click),
                        before,
                    )
                    .map_err(|e| if e.is_empty() { GUARD } else { e })?;
                    last = Instant::now();
                    sequence.sent(click, last);
                    before = input::last_input();
                    trace.log(sequence.next, sequence.stage(), "sent", "input_accepted");
                    Task::Backpack.update(
                        format!("已处理 {} 格", sequence.count),
                        "备用背包 · Alt+F 停止".into(),
                    );
                }
            }
        }
        thread::park_timeout(pace::SAMPLE);
    }
    Ok("cancelled")
}

#[cfg(test)]
mod tests;
