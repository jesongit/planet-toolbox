//! Only the cooking hotkey and application teardown cancel a running job.
//! Ordinary input is sampled before each click, without global keyboard or mouse hooks.
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const CLICK_TAG: usize = 0x584A434F4F4B;
static INTERRUPTED: AtomicBool = AtomicBool::new(true);

pub(super) fn start() {
    INTERRUPTED.store(false, Ordering::Release);
}
pub(super) fn stop() {
    INTERRUPTED.store(true, Ordering::Release);
}
pub(super) fn check() -> Result<(), &'static str> {
    if INTERRUPTED.load(Ordering::Acquire) {
        Err("已手动停止")
    } else {
        Ok(())
    }
}
