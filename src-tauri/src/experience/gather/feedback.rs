use super::{AppHandle, Run, Step};
use crate::{codex::win::island::Notice, timing::gather};

#[derive(Default)]
pub(super) struct Feedback {
    pub(super) confirmed: usize,
    pub(super) limited: usize,
    pub(super) unsupported: bool,
    enabled: usize,
    skipped: Option<&'static str>,
}

impl Feedback {
    pub(super) fn review(&mut self, count: usize, skips: &[(usize, &'static str)]) {
        self.enabled = count;
        self.skipped = skips.iter().map(|s| s.1).find(|&s| s != "already_handled");
    }
    pub(super) fn progress(&self, step: Step, row: usize, whitelist: bool) -> String {
        let info = match step {
            Step::Summary | Step::SummaryClosed => return "Esc 停止".into(),
            Step::Confirm => format!("第 {row} 位访客"),
            _ if self.confirmed > 0 => format!("已点确认 {} 次", self.confirmed),
            _ if whitelist => "白名单已开".into(),
            _ => "白名单已关".into(),
        };
        format!("{info} · Esc 停止")
    }
    fn message(&self, step: Step, reason: Option<&str>) -> String {
        if step == Step::SummaryClosed && reason.is_none() {
            return "已关闭好友互动总结".into();
        }
        let mut details = vec![];
        if self.confirmed > 0 {
            details.push(format!("已点确认 {} 次，需对方接受", self.confirmed));
        }
        if self.limited > 0 {
            details.push(format!("{} 人今日次数已满", self.limited));
        }
        let summary = if let Some(reason) = reason {
            let why = match reason {
                "manual_stop" => "已手动停止",
                "busy" => "其他任务正在运行",
                "settings_unavailable" => "设置读取失败",
                "empty_list" => "白名单为空",
                "game_path_missing" => "无法定位游戏目录",
                "font_missing" | "font_read" | "font_invalid" => "无法读取游戏字体",
                "no_templates" => "无法生成昵称模板",
                "focus" => "游戏已失焦",
                "blocked" => "游戏窗口被遮挡或超出屏幕",
                "moved" => "游戏窗口位置或大小变化",
                "interrupted" => "设置已变更或任务中断",
                "pointer_moved" => "鼠标未停在目标位置",
                "input_busy" => "鼠标或按键被占用",
                "stale" => "游戏画面已过期",
                "capture_failed" => "无法获取游戏画面",
                "input_failed" | "input_fault" => "输入失败，请检查按键和鼠标",
                "timeout_icon" => "未找到联机图标",
                "timeout_list" => "未确认访客列表",
                "timeout_confirm_or_limit" => "未看到确认框或次数上限提示",
                "timeout_close" => "未确认面板关闭",
                "timeout_close_visible" => "访客面板仍在，关闭超时",
                "timeout_close_owner" => "未能确认房主面板",
                "timeout_close_button" => "未能确认关闭按钮",
                "timeout_close_list" => "未能确认访客列表或满员标记",
                "timeout_close_home" => "访客面板已不见，未确认返回主界面",
                "summary_uncertain" => "无法再次确认标题和关闭按钮",
                "summary_visible" => "出现好友互动总结",
                "timeout_summary" => "等待总结画面超时",
                "timeout_summary_close" => "未确认好友互动总结关闭",
                _ => "操作超时",
            };
            if matches!(
                reason,
                "busy"
                    | "settings_unavailable"
                    | "empty_list"
                    | "game_path_missing"
                    | "font_missing"
                    | "font_read"
                    | "font_invalid"
                    | "no_templates"
            ) {
                format!("未启动 · {why}")
            } else {
                format!("{}中止 · {why}", step.info().1)
            }
        } else {
            if self.unsupported {
                details.push("部分昵称无法生成模板".into());
            }
            if let Some(s) = self.skipped {
                details.push(
                    match s {
                        "duplicate_name" => "重名已跳过",
                        "name_ambiguous" => "字形相近已跳过",
                        "name_length_mismatch" | "name_text_mismatch" => "未匹配白名单的访客已跳过",
                        _ => "昵称不清已跳过",
                    }
                    .into(),
                );
            }
            if self.enabled >= 3 {
                "采集名额已满 3/3".into()
            } else if details.is_empty() {
                "没有待邀请的访客".into()
            } else {
                format!("本轮结束 · 已开启 {}/3", self.enabled)
            }
        };
        format!("{summary}\n{}", details.join(" · "))
    }
}
impl Run {
    pub(super) fn notify(&self, app: &AppHandle, reason: Option<&str>) {
        let text = self.feedback.message(self.step, reason);
        let _ = app.run_on_main_thread(move || Notice::Gather.notify(&text, gather::NOTICE_MS));
    }
}

#[test]
fn summary_feedback_requires_observed_return() {
    let f = Feedback::default();
    assert_eq!(f.progress(Step::Summary, 0, false), "Esc 停止");
    assert_eq!(f.message(Step::SummaryClosed, None), "已关闭好友互动总结");
    for (step, reason, expected) in [
        (Step::Summary, "summary_uncertain", "无法再次确认"),
        (Step::Summary, "manual_stop", "手动停止"),
        (Step::SummaryClosed, "timeout_summary_close", "未确认"),
    ] {
        let text = f.message(step, Some(reason));
        assert!(text.contains(expected) && !text.contains("已关闭"));
    }
}

#[test]
fn notice_distinguishes_confirmation_from_capacity_and_interruptions() {
    let mut f = Feedback::default();
    assert!(f
        .message(Step::Icon, Some("pointer_moved"))
        .contains("鼠标未停"));
    assert!(f
        .message(Step::Icon, Some("font_missing"))
        .contains("游戏字体"));
    assert!(f
        .message(Step::Confirm, Some("timeout_confirm_or_limit"))
        .contains("确认框"));
    assert!(f
        .message(Step::List, Some("manual_stop"))
        .contains("手动停止"));
    for (reason, missing) in [
        ("timeout_close_owner", "房主面板"),
        ("timeout_close_button", "关闭按钮"),
        ("timeout_close_list", "访客列表或满员标记"),
    ] {
        let text = f.message(Step::Closed, Some(reason));
        assert!(text.contains(missing) && !text.contains("已关闭"));
    }
    f.review(1, &[(1, "name_ambiguous")]);
    f.confirmed = 2;
    f.limited = 1;
    let text = f.message(Step::Closed, None);
    for part in [
        "1/3",
        "确认 2 次",
        "需对方接受",
        "1 人今日次数已满",
        "字形相近",
    ] {
        assert!(text.contains(part));
    }
    f.review(3, &[]);
    assert!(f.message(Step::Closed, None).contains("已满 3/3"));
}
