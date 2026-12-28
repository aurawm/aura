//! Fingers on a touchpad that go through the workspaces: sideways to the next one, up to the
//! overview, and down from there.

use smithay::utils::{Logical, Point};

use crate::geom::Vec2;
use crate::state::Aura;

/// How far fingers have to go before it is clear in which direction they do, in what a
/// touchpad calls px.
const HINT: f64 = 12.0;

/// What fingers are doing that came down together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Browse {
    /// They have only gone so far.
    Undecided(Vec2),
    Sideways,
    Upwards,
}

impl Browse {
    fn goes_on(self, by: Vec2) -> (Self, Vec2) {
        let Self::Undecided(before) = self else {
            return (self, by);
        };
        let all = before + by;
        // Nothing of the way they have gone meanwhile gets lost.
        match all {
            _ if all.length() < HINT => (Self::Undecided(all), Vec2::ZERO),
            _ if all.x.abs() > all.y.abs() => (Self::Sideways, all),
            _ => (Self::Upwards, all),
        }
    }
}

impl Aura {
    /// Fingers have come down. That means nothing while something else needs an answer.
    pub fn begin_browsing(&mut self) {
        let is_free = self.lock.is_none() && !self.switcher.is_open();
        self.browses = is_free.then_some(Browse::Undecided(Vec2::ZERO));
    }

    pub fn browse(&mut self, by: Point<f64, Logical>, time: u32) {
        let Some(browse) = self.browses.filter(|_| self.lock.is_none()) else {
            return;
        };
        let (browse, by) = browse.goes_on(by.into());
        self.browses = Some(browse);
        let now = self.time_of(time);
        match browse {
            Browse::Undecided(_) => return,
            // What is on the screen goes where the fingers do.
            Browse::Sideways => {
                if self.shell.slide(-by.x, now) {
                    self.arrive();
                }
            }
            Browse::Upwards => {
                self.close_menu();
                self.shell.rise(-by.y, now);
            }
        }
        self.needs_redraw = true;
    }

    pub fn end_browsing(&mut self, time: u32) {
        let now = self.time_of(time);
        match self.browses.take() {
            Some(Browse::Sideways) if self.shell.end_slide(now) => self.arrive(),
            Some(Browse::Upwards) => self.shell.end_rise(now),
            _ => {}
        }
        self.needs_redraw = true;
    }

    /// The user is on another workspace now.
    fn arrive(&mut self) {
        self.close_menu();
        self.focused_layer = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vec2;

    #[test]
    fn fingers_have_to_make_up_their_mind_first() {
        let start = Browse::Undecided(Vec2::ZERO);
        let (still, none) = start.goes_on(vec2(-5.0, 3.0));
        assert_eq!(
            (still, none),
            (Browse::Undecided(vec2(-5.0, 3.0)), Vec2::ZERO)
        );
        // From then on it is that, whatever they do.
        let (sideways, all) = still.goes_on(vec2(-10.0, 2.0));
        assert_eq!((sideways, all), (Browse::Sideways, vec2(-15.0, 5.0)));
        assert_eq!(
            sideways.goes_on(vec2(1.0, 90.0)),
            (Browse::Sideways, vec2(1.0, 90.0))
        );
        assert_eq!(start.goes_on(vec2(3.0, -20.0)).0, Browse::Upwards);
    }
}
