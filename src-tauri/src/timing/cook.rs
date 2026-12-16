//! 自动烹饪的采样、看门狗与安全时限。点击间隔仍由共享 Repeat 控制。
use std::time::Duration;

// 仅在出现可用候选时加速复核，长时间等待沿用各阶段的采样周期。
pub(crate) const MENU: Duration = Duration::from_millis(200);
pub(crate) const ANIMATION: Duration = Duration::from_millis(40);
pub(crate) const RESULT: Duration = Duration::from_millis(80);
pub(crate) const RETURN: Duration = Duration::from_millis(125);
pub(crate) const INGREDIENT_VERIFY: Duration = Duration::from_millis(160);
pub(crate) const VERIFY: Duration = Duration::from_millis(40);

pub(crate) const POLL: Duration = Duration::from_millis(5);
pub(crate) const VISIBILITY: Duration = Duration::from_millis(50);
pub(crate) const MAX_AGE: Duration = Duration::from_millis(500);
pub(crate) const BLACK_TIMEOUT: Duration = Duration::from_secs(2);
pub(crate) const STEP_TIMEOUT: Duration = Duration::from_secs(45);
pub(crate) const COMPLETION_POLL_MS: u32 = 25;
pub(crate) const FAULT_NOTICE_MS: u32 = 5500;
pub(crate) const FINISH_NOTICE_MS: u32 = 3500;
