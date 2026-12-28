//! What aura itself has to say to the user, who does not read the log.

use std::time::Duration;

use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use tracing::warn;

use crate::render::Slip;
use crate::state::Aura;

/// How long something is shown that went wrong once.
const REMARK_TIME: Duration = Duration::from_secs(6);

/// The first line of each text is its title.
#[derive(Default)]
pub struct Notices {
    /// What is wrong with the configuration, for as long as it is.
    mistake: Option<String>,
    /// What went wrong last, for a while.
    remark: Option<String>,
    expiry: Option<RegistrationToken>,
    /// What to say as soon as the screen is not locked any more.
    late: Option<String>,
    slip: Slip,
}

impl Notices {
    /// What to show, and the picture that is there for it.
    pub fn as_slip(&mut self) -> (Option<&str>, &mut Slip) {
        let text = self.remark.as_deref().or(self.mistake.as_deref());
        (text, &mut self.slip)
    }

    /// Lets it come and go by `dt` seconds and returns whether it still does.
    pub fn animate(&mut self, dt: f64) -> bool {
        let (text, slip) = self.as_slip();
        slip.animate(text.is_some(), dt)
    }
}

impl Aura {
    /// Shows that something went wrong. The next thing takes its place.
    pub fn remark(&mut self, text: String) {
        warn!("{}", text.replace('\n', " "));
        self.mention(text);
    }

    /// Says that something went wrong once there is somebody who can read it. The next thing
    /// takes its place.
    pub fn remark_once_unlocked(&mut self, text: String) {
        self.notices.late = Some(text);
    }

    /// Has to be called when the screen has been unlocked.
    pub fn make_late_remark(&mut self) {
        if let Some(text) = self.notices.late.take() {
            self.remark(text);
        }
    }

    /// Shows something that is good to know for a while, in the same place.
    pub fn mention(&mut self, text: String) {
        if let Some(expiry) = self.notices.expiry.take() {
            self.event_loop.remove(expiry);
        }
        let timer = Timer::from_duration(REMARK_TIME);
        let expiry = self.event_loop.insert_source(timer, |_, _, state| {
            state.notices.remark = None;
            state.notices.expiry = None;
            state.needs_redraw = true;
            TimeoutAction::Drop
        });
        // It would never go away again.
        if let Ok(expiry) = expiry {
            self.notices.expiry = Some(expiry);
            self.notices.remark = Some(text);
        }
        self.needs_redraw = true;
    }

    /// Shows what is wrong with the configuration until it is put right.
    pub fn show_mistake(&mut self, mistake: Option<String>) {
        self.notices.mistake = mistake;
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_went_wrong_last_comes_before_an_old_mistake() {
        let mut notices = Notices::default();
        assert_eq!(notices.as_slip().0, None);
        assert!(!notices.animate(0.1), "there is nothing to show");
        notices.mistake = Some("a mistake".into());
        notices.remark = Some("no such program".into());
        assert_eq!(notices.as_slip().0, Some("no such program"));
        notices.remark = None;
        assert_eq!(notices.as_slip().0, Some("a mistake"));
        assert!(notices.animate(0.01), "it comes up");
        for _ in 0..100 {
            notices.animate(0.01);
        }
        assert!(!notices.animate(0.01), "it is there");
    }
}
