//! Workers report domain events only. This module owns priority, labels and lifetimes.
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Task {
    Cooking,
    Visit,
    Gather,
    Shop,
    Backpack,
    Reel,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Assist {
    Feed,
    Catch,
    Vault,
    Dialogue,
    Skip,
    Shell,
    Unlock,
}
impl Assist {
    fn name(self) -> &'static str {
        match self {
            Self::Feed => "喂食",
            Self::Catch => "捕抓",
            Self::Vault => "越障",
            Self::Dialogue => "对话",
            Self::Skip => "跳过",
            Self::Shell => "赶海",
            Self::Unlock => "自动录入",
        }
    }
    pub(crate) fn report(self, action: &'static str) {
        // Never stall input delivery on painting or another producer.
        if let Ok(mut feed) = FEED.try_lock() {
            feed.event = Some((Instant::now(), self, action));
        }
    }
}
#[derive(Default)]
struct Feed {
    active: Option<(Task, String, String)>,
    event: Option<(Instant, Assist, &'static str)>,
}
static FEED: Mutex<Feed> = Mutex::new(Feed {
    active: None,
    event: None,
});
#[must_use]
pub(crate) struct Session(Task);
impl Drop for Session {
    fn drop(&mut self) {
        let mut feed = FEED.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(feed.active,Some((task,..)) if task==self.0) {
            feed.active = None;
            feed.event = None;
        }
    }
}
impl Task {
    pub(crate) fn begin(self) -> Session {
        FEED.lock().unwrap_or_else(|e| e.into_inner()).active =
            Some((self, "准备中".into(), String::new()));
        Session(self)
    }
    pub(crate) fn update(self, progress: String, detail: String) {
        let mut feed = if self == Self::Reel {
            // Never delay the input owner's release check for a cosmetic update.
            let Ok(feed) = FEED.try_lock() else { return };
            feed
        } else {
            FEED.lock().unwrap_or_else(|e| e.into_inner())
        };
        if matches!(feed.active,Some((task,..)) if task==self) {
            feed.active = Some((self, progress, detail));
        }
    }
}
#[derive(Default, Debug, PartialEq, Clone)]
pub(super) struct Status {
    pub name: &'static str,
    pub summary: String,
    pub detail: String,
    pub source: Option<usize>,
}
impl Feed {
    fn view(&self, now: Instant) -> Status {
        if let Some((task, step, detail)) = &self.active {
            let (name, source) = match task {
                Task::Cooking => ("烹饪", 1),
                Task::Shop => ("购买", 2),
                Task::Gather => ("自动同意采集", 5),
                Task::Visit => ("星空码拜访", 5),
                Task::Backpack => ("一键丢东西", 5),
                Task::Reel => ("收杆", 3),
            };
            return Status {
                name,
                summary: step.clone(),
                detail: detail.clone(),
                source: Some(source),
            };
        }
        if let Some((_, kind, action)) = self
            .event
            .filter(|(at, ..)| now.duration_since(*at) < Duration::from_millis(1800))
        {
            return Status {
                name: kind.name(),
                summary: action.into(),
                detail: String::new(),
                source: Some(if matches!(kind, Assist::Unlock) { 4 } else { 5 }),
            };
        }
        Status::default()
    }
}
pub(super) fn current() -> (Status, bool) {
    let feed = FEED.lock().unwrap_or_else(|e| e.into_inner());
    (feed.view(Instant::now()), feed.active.is_some())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tasks_win_and_short_actions_expire() {
        let t = Instant::now();
        let mut feed = Feed {
            active: Some((Task::Cooking, "2/5 轮".into(), "换料停".into())),
            event: Some((t, Assist::Skip, "展示页")),
        };
        assert_eq!(feed.view(t).detail, "换料停");
        feed.active = None;
        assert_eq!(feed.view(t).name, "跳过");
        assert_eq!(feed.view(t).summary, "展示页");
        assert_eq!(feed.view(t + Duration::from_secs(2)), Status::default());
    }
}
