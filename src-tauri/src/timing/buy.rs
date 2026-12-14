//! 自动购买的采样、超时与提示时长。
use std::time::Duration;

pub(crate) const RETRY_INTERVAL: Duration = Duration::from_millis(8);
pub(crate) const STEP_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const MAX_FRAME_AGE: Duration = Duration::from_millis(400);
pub(crate) const MAX_FRAME_GAP: Duration = Duration::from_millis(500);
pub(crate) const SAMPLE_INTERVAL: Duration = Duration::from_millis(65);
// 仅在已点击加号、等待数量递增时加快采样，仍需连续两帧确认。
pub(crate) const PLUS_INTERVAL: Duration = Duration::from_millis(25);
pub(crate) const START_NOTICE_MS: u32 = 3500;
pub(crate) const FINISH_NOTICE_MS: u32 = 5500;
