use super::{vision::Screen, Action, Session};
use crate::{
    codex::win,
    cooking::desktop,
    diagnostics::{ShopRun, ShopStep},
};
use std::time::Instant;

pub(super) struct Trace<'a> {
    log: ShopRun<'a>,
    step: ShopStep,
    waiting: Option<&'static str>,
}

impl<'a> Trace<'a> {
    pub(super) fn new(log: ShopRun<'a>) -> Self {
        let step = ShopStep {
            stage: "shortcut",
            ..Default::default()
        };
        log.log(step, "start", "alt_b");
        Self {
            log,
            step,
            waiting: None,
        }
    }
    pub(super) fn begin(&mut self, session: &Session) {
        self.step = session.step_info();
        self.log.log(self.step, "ready", "keys_released");
    }
    pub(super) fn wait(&mut self, reason: &'static str) {
        if self.waiting != Some(reason) {
            self.log.log(self.step, "wait", reason);
            self.waiting = Some(reason);
        }
    }
    pub(super) fn observe_frame(
        &mut self,
        session: &mut Session,
        frame: &[u8],
        captured: Instant,
    ) -> Result<Action, &'static str> {
        let mut checks = ["icon_uncertain"; 3];
        let view = super::vision::inspect(frame, &mut checks);
        let result = self.observe(session, view, captured);
        if matches!(
            result,
            Err("未能确认所选商品或单价，请检查杂货小物页") | Ok(Action::ClearHover(..))
        ) {
            for item in session.missing_items() {
                let step = ShopStep {
                    item: Some(item),
                    ..self.step
                };
                self.log.log(step, "slot_check", checks[item]);
            }
        }
        result
    }
    pub(super) fn observe(
        &mut self,
        session: &mut Session,
        view: Option<Screen>,
        captured: Instant,
    ) -> Result<Action, &'static str> {
        let result = session.step_at(view, captured);
        let next = session.step_info();
        if next.done > self.step.done {
            self.step.done = next.done;
            self.log.log(self.step, "confirmed", "debit");
        }
        match result {
            Ok(Action::Wait) => self.wait(match view {
                None => "unrecognized",
                Some(Screen::Store { .. }) if session.retry_slot_missing() => {
                    "retry_item_uncertain"
                }
                Some(Screen::Store { .. }) => "store",
                Some(Screen::Dialog { quantity, .. }) if quantity < self.step.expected => {
                    "old_quantity"
                }
                Some(Screen::Dialog {
                    plus: false,
                    quantity,
                    ..
                }) if quantity < self.step.batch => "plus_unavailable",
                Some(Screen::Dialog { .. }) => "dialog",
                Some(Screen::Reward(_)) => "reward",
            }),
            Ok(Action::ClearHover(..)) => {
                self.log.log(self.step, "move_plan", "retry_item_uncertain");
            }
            Ok(Action::Click(..)) => {
                // Session has selected the next stage. Keep the pending input as
                // the current step until Windows accepts the full click.
                self.step = ShopStep {
                    stage: session.click_target(),
                    ..next
                };
                self.log.log(self.step, "plan", "confirmed_frame_pair");
            }
            _ => {}
        }
        result
    }
    pub(super) fn hover_result(&mut self, moved: bool) {
        if moved {
            self.log.log(self.step, "moved", "clear_hover");
        } else {
            self.log
                .log(self.step, "move_skipped", "pointer_changed_or_busy");
        }
        self.waiting = None;
    }
    pub(super) fn accepted(&mut self, session: &Session) {
        self.log.log(self.step, "sent", "input_accepted");
        self.step = session.step_info();
        self.waiting = None;
    }
    pub(super) fn finish(self, result: Result<(), &'static str>) {
        match result {
            Ok(()) => self.log.log(self.step, "complete", "verified"),
            Err(error) => self.log.log(self.step, "stop", reason(error)),
        }
    }
}

fn reason(error: &str) -> &'static str {
    match error {
        "已手动停止" => "manual_stop",
        "游戏已失焦" | desktop::LOST | win::FOREGROUND => "focus_lost",
        win::MOVED => "window_moved",
        win::OFFSCREEN => "offscreen",
        win::OBSCURED | desktop::POINT_BLOCKED => "blocked",
        "请松开 Alt+B 后重试" => "shortcut_timeout",
        "单步等待超时，请检查游戏画面" => "click_timeout",
        "画面过期，已放弃点击" | "画面采集超时，已丢弃过期帧" => {
            "stale_frame"
        }
        "点击已取消，请松开按键并保持光标稳定" => "input_busy",
        "按钮位置无效"
        | "无法移动鼠标"
        | "无法检查鼠标位置"
        | "系统未接受点击，请检查游戏与工具箱的运行权限" => "input_failed",
        "左键释放失败，请手动按下再松开左键并重启工具箱" => "release_failed",
        "余额不足，无法购买" => "insufficient_funds",
        "余额变化与本次购买不符，请核对" => "debit_mismatch",
        "未能确认所选商品或单价，请检查杂货小物页" | "无法定位商品" => {
            "item_uncertain"
        }
        "补点前商店余额发生变化，请核对" => "retry_balance_changed",
        "补点前商品位置发生变化，请核对" => "retry_slot_changed",
        "未能重新确认原商品和单价，已停止补点" => "retry_item_timeout",
        "购买弹窗商品不符，请核对" => "dialog_item_mismatch",
        "购买弹窗余额不符，请核对" => "dialog_balance_mismatch",
        "购买数量与预期不符，请核对" => "quantity_mismatch",
        "获得物品与所选商品不符" => "reward_mismatch",
        "未能确认杂货小物页的商品和余额，请核对" => "store_timeout",
        "未能确认购买弹窗，已停止，请核对商品" => "dialog_timeout",
        "未能确认购买数量增加，已停止，请核对数量" => "quantity_timeout",
        "已点击购买，未能确认到账，请勿重复购买" => "reward_timeout",
        "未能确认扣款，请核对余额，勿重复购买" => "debit_timeout",
        "请使用至少 1280×720 的 16:9 游戏窗口" | "无法获取游戏窗口缩放比例" => {
            "window_invalid"
        }
        _ => "capture_failed",
    }
}
