//! After closing the visitor list, only the same owner's close button
//! may be clicked. Never return to visitor selection or confirmation.
use super::{notice, pace, vision, visit, Action, Instant};
use crate::timing::gather::CLOSE_RETRY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signal {
    Panel,
    Home,
    OwnerUncertain,
    ButtonUncertain,
    ListUncertain,
    Absent,
    Conflict,
    NoFrame,
    Stale,
}

impl Signal {
    pub(super) fn read(p: &[u8]) -> Self {
        let home = visit::multiplayer_icon(p).is_some();
        let owner = vision::owner(p);
        let button = vision::close_button(p);
        if (home && (owner || button)) || vision::confirm(p) || vision::summary_title(p) {
            Self::Conflict
        } else if home {
            Self::Home
        } else if owner && button {
            if notice::full(p) || vision::panel(p).is_some() {
                Self::Panel
            } else {
                Self::ListUncertain
            }
        } else if owner {
            Self::ButtonUncertain
        } else if button {
            Self::OwnerUncertain
        } else {
            Self::Absent
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Panel => "owner_panel",
            Self::Home => "home_icon",
            Self::OwnerUncertain => "owner_uncertain",
            Self::ButtonUncertain => "close_button_uncertain",
            Self::ListUncertain => "visitor_list_uncertain",
            Self::Absent => "panel_absent",
            Self::Conflict => "conflict",
            Self::NoFrame => "empty_frame",
            Self::Stale => "stale",
        }
    }
}

pub(super) struct Check {
    pub(super) deadline: Instant,
    retry_after: Instant,
    previous: Option<(Signal, Instant)>,
    last: Option<Signal>,
    locked: bool,
}

impl Check {
    pub(super) fn new(sent: Instant) -> Self {
        Self {
            deadline: sent + pace::SETTLE + pace::STEP,
            retry_after: sent + CLOSE_RETRY,
            previous: None,
            last: None,
            locked: false,
        }
    }

    pub(super) fn sent(&mut self, sent: Instant) {
        self.retry_after = sent + CLOSE_RETRY;
        self.previous = None;
        self.last = None;
    }

    pub(super) fn observe(
        &mut self,
        signal: Signal,
        at: Instant,
        mut log: impl FnMut(&'static str),
    ) -> Option<Action> {
        if self.last != Some(signal) {
            log(signal.label());
            self.last = Some(signal);
        }
        let pair = self
            .previous
            .take()
            .is_some_and(|(last, t)| last == signal && at > t && at.duration_since(t) <= pace::GAP);
        if at >= self.deadline {
            return None;
        }
        match signal {
            Signal::NoFrame
            | Signal::Stale
            | Signal::OwnerUncertain
            | Signal::ButtonUncertain
            | Signal::ListUncertain => return None,
            Signal::Home | Signal::Conflict => self.locked = true,
            Signal::Absent if pair && !self.locked => {
                // Losing the panel alone is not proof of a return to the HUD.
                // Do not click a panel the player may subsequently reopen.
                self.locked = true;
                log("retry_disarmed");
            }
            Signal::Panel if self.locked || at < self.retry_after => return None,
            _ => {}
        }
        if pair {
            match signal {
                Signal::Home => return Some(Action::Done),
                Signal::Panel => return Some(Action::Close),
                _ => {}
            }
        }
        self.previous = Some((signal, at));
        None
    }

    pub(super) fn timeout(&self) -> &'static str {
        match self.last {
            Some(Signal::Panel) if !self.locked => "timeout_close_visible",
            Some(Signal::OwnerUncertain) if !self.locked => "timeout_close_owner",
            Some(Signal::ButtonUncertain) if !self.locked => "timeout_close_button",
            Some(Signal::ListUncertain) if !self.locked => "timeout_close_list",
            Some(Signal::Absent) if self.locked => "timeout_close_home",
            _ => "timeout_close",
        }
    }
}
