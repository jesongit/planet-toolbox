//! Native automation timings. Polling only requests a fresh observation.
//! Input deadlines and safety checks are enforced separately by each worker.
use std::time::Duration;

pub(crate) mod diagnostic_upload {
    use super::Duration;
    pub const SAMPLE: Duration = Duration::from_secs(1);
    pub const CONNECT: Duration = Duration::from_secs(10);
    pub const REQUEST: Duration = Duration::from_secs(60);
    pub const RETRY: [u64; 2] = [2, 8];
    pub const WARN: Duration = Duration::from_secs(10);
}

pub(crate) mod gather {
    use super::Duration;
    pub const NOTICE_MS: u32 = 5500;
    pub const POINTER_STABLE: Duration = Duration::from_millis(360);
    // Allow the list to animate out before collecting two new retry frames.
    pub const CLOSE_RETRY: Duration = Duration::from_millis(450);
}

pub(crate) mod buy;
pub(crate) mod cook;

pub(crate) mod backpack {
    use super::Duration;
    pub const POLL: Duration = Duration::from_millis(8);
    pub const FRAME: Duration = Duration::from_millis(850);
    pub const CONFIRM: Duration = Duration::from_millis(80);
    pub const SAMPLE: Duration = Duration::from_millis(50);
    pub const STEP: Duration = Duration::from_millis(2500);
    pub const RETRY: Duration = Duration::from_millis(300);
    pub const HOVER: Duration = Duration::from_millis(65);
    pub const PRESS: Duration = Duration::from_millis(65);
    pub const BUTTON_GONE: Duration = Duration::from_millis(100);
    pub const BANNER_SAMPLES: usize = 4;
}

pub(crate) const START_DEBOUNCE: Duration = Duration::from_millis(600);
pub(crate) const SHORTCUT_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const SHORTCUT_POLL: Duration = Duration::from_millis(8);
pub(crate) const REPEAT_INTERVAL: Duration = Duration::from_millis(50);
pub(crate) const SKIP_RETRY: Duration = Duration::from_millis(600);

pub(crate) mod visit {
    use super::Duration;
    pub const STEP: Duration = Duration::from_secs(5);
    pub const FOCUS: Duration = Duration::from_secs(2);
    pub const READY: Duration = Duration::from_millis(360);
    pub const ALT_UNLOCK: Duration = Duration::from_millis(120);
    pub const HOVER: Duration = Duration::from_millis(65);
    pub const SETTLE: Duration = Duration::from_millis(130);
    pub const SAMPLE: Duration = Duration::from_millis(45);
    pub const GAP: Duration = Duration::from_millis(450);
    pub const NOTICE_MS: u32 = 5500;
}

pub(crate) mod assist {
    use super::Duration;
    pub(crate) const IDLE_INTERVAL: Duration = Duration::from_millis(80);
    pub(crate) const CONFIRM_WAIT: Duration = Duration::from_millis(32);
    pub(crate) const MAX_AGE: Duration = Duration::from_millis(300);
    pub(crate) const ABSENCE: Duration = Duration::from_millis(120);
    pub(crate) const REEL_POLL: Duration = Duration::from_millis(8);
    pub(crate) mod reel {
        use super::Duration;
        pub const FRAME: Duration = Duration::from_millis(40);
        pub const STALE: Duration = Duration::from_millis(180);
        // A delayed sample cannot authorize input. Allow one more fresh read
        // without advancing the watchdog until a valid observation arrives.
        pub const MAX_GAP: Duration = Duration::from_millis(360);
        pub const BACKGROUND: std::ops::RangeInclusive<Duration> =
            Duration::from_millis(350)..=Duration::from_millis(950);
        pub const IDLE: Duration = Duration::from_millis(800);
        pub const LIFT: Duration = Duration::from_millis(1100);
        pub const HOLD: Duration = Duration::from_millis(160);
        pub const RELEASE: Duration = Duration::from_millis(45);
        pub const LIMIT: Duration = Duration::from_secs(45);
    }
    pub(crate) const PULSE_DURATION: Duration = Duration::from_millis(20);
    pub(crate) const PULSE_POLL: Duration = Duration::from_millis(4);
    // Each new press requires a fresh HUD sample captured after release.
    pub(crate) const FEED_HOLD_MS: u64 = 50;
    // Minimum time between accepted Z key-downs, including the hold.
    pub(crate) const FEED_INTERVAL: Duration = Duration::from_millis(200);
}

pub(crate) mod capture {
    use super::Duration;
    pub(crate) const WGC_FRAME_WAIT: Duration = Duration::from_millis(120);
    pub(crate) const WGC_REBUILD_INTERVAL: Duration = Duration::from_secs(5);
    pub(crate) const WGC_GPU_WAIT: Duration = Duration::from_millis(6);
    pub(crate) const WGC_COOK_WAIT: Duration = Duration::from_millis(160);
    pub(crate) const WGC_SHOP_WAIT: Duration = Duration::from_millis(150);
    pub(crate) const WGC_UNLOCK_WAIT: Duration = Duration::from_millis(160);
    pub(crate) const WGC_MANUAL_WAIT: Duration = Duration::from_millis(250);
    // Includes the native calls outside of frame polling, including session teardown.
    pub(crate) const MANUAL_TIMEOUT: Duration = Duration::from_secs(2);
    pub(crate) const STALL_POLL: Duration = Duration::from_secs(1);
    pub(crate) const EXIT_GRACE: Duration = Duration::from_secs(1);
    pub(crate) const WGC_READBACK: Duration = Duration::from_millis(25);
    pub(crate) const WGC_EVENT_WAIT: Duration = Duration::from_millis(12);
    pub(crate) const WGC_POLL: Duration = Duration::from_millis(2);
    pub(crate) const WGC_RETRY: Duration = Duration::from_secs(30);
    pub(crate) const DOUBLE_PRESS: Duration = Duration::from_millis(450);
    pub(crate) const CONTINUOUS_INTERVAL: Duration = Duration::from_millis(800);
    pub(crate) const CONTINUOUS_POLL: Duration = Duration::from_millis(100);
    pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
    pub(crate) const INTERVAL: Duration = Duration::from_millis(200);
    pub(crate) const TTL: Duration = Duration::from_secs(3);
    pub(crate) const SHARE_WAIT: Duration = Duration::from_millis(150);
}

pub(crate) mod island {
    pub(crate) const ENHANCED_RESULT_MS: u64 = 5500;
    pub(crate) const ENHANCED_PROGRESS_MS: u64 = 15000;
    pub(crate) const ENHANCED_WAIT_MS: u64 = 30000;
    pub(crate) const PAGE_MS: u64 = 5000;
    pub(crate) const REFRESH_MS: u32 = 125;
    pub(crate) const OPEN_MS: u32 = 260;
    pub(crate) const CLOSE_MS: u32 = 210;
    pub(crate) const FRAME_MS: u32 = 10;
}
