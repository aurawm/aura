//! What fingers on a touchpad are bound to: moving a few of them together to one side, or
//! towards each other and apart.
//!
//! As soon as something is bound to a number of fingers, that is what they are for. They
//! carry no windows then, do not go through the workspaces, and no program hears of them.

use crate::config::{Pinch, Trigger};
use crate::geom::Vec2;
use crate::layout::Side;
use crate::state::Aura;

/// How far fingers have to go until they mean something, in what a touchpad calls px.
const FAR: f64 = 50.0;
/// How much closer to each other they have to get for that, or how much further apart.
const CLOSER: f64 = 0.8;

const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];

/// What fingers are doing that something is bound to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sign {
    /// So many fingers have gone so far.
    Swipe(u32, Vec2),
    Pinch(u32),
    /// They have meant something already, and it only happens once.
    Done,
}

impl Sign {
    /// What it means that the fingers have gone on by so much.
    fn swipe(&mut self, by: Vec2) -> Option<Trigger> {
        let Self::Swipe(fingers, way) = self else {
            return None;
        };
        *way += by;
        let way = *way;
        if way.length() < FAR {
            return None;
        }
        let side = match way.x.abs() > way.y.abs() {
            true if way.x < 0.0 => Side::Left,
            true => Side::Right,
            false if way.y < 0.0 => Side::Top,
            false => Side::Bottom,
        };
        let trigger = Trigger::Swipe(*fingers, side);
        *self = Self::Done;
        Some(trigger)
    }

    /// What it means that they are this many times as far from each other as at first.
    fn pinch(&mut self, scale: f64) -> Option<Trigger> {
        let Self::Pinch(fingers) = *self else {
            return None;
        };
        let way = match scale {
            _ if scale < CLOSER => Pinch::In,
            _ if scale > 1.0 / CLOSER => Pinch::Out,
            _ => return None,
        };
        *self = Self::Done;
        Some(Trigger::Pinch(fingers, way))
    }
}

impl Aura {
    /// Fingers have come down. Says whether something is bound to what so many can do.
    pub fn begin_swipe(&mut self, fingers: u32) -> bool {
        let is_ours = |side| (self.action_of_hand(Trigger::Swipe(fingers, side))).is_some();
        self.sign = (SIDES.into_iter().any(is_ours)).then_some(Sign::Swipe(fingers, Vec2::ZERO));
        self.sign.is_some()
    }

    /// The same if they do not all go the same way.
    pub fn begin_pinch(&mut self, fingers: u32) -> bool {
        let is_ours = |way| (self.action_of_hand(Trigger::Pinch(fingers, way))).is_some();
        let is_any = [Pinch::In, Pinch::Out].into_iter().any(is_ours);
        self.sign = is_any.then_some(Sign::Pinch(fingers));
        self.sign.is_some()
    }

    pub fn swipe(&mut self, by: Vec2) {
        let trigger = self.sign.as_mut().and_then(|sign| sign.swipe(by));
        self.obey_sign(trigger);
    }

    pub fn pinch(&mut self, scale: f64) {
        let trigger = self.sign.as_mut().and_then(|sign| sign.pinch(scale));
        self.obey_sign(trigger);
    }

    fn obey_sign(&mut self, trigger: Option<Trigger>) {
        // What somebody holds would be somewhere else afterwards.
        if self.pointer.is_grabbed() {
            return;
        }
        if let Some(action) = trigger.and_then(|trigger| self.action_of_hand(trigger)) {
            self.focus_under_cursor();
            self.use_up_mode();
            self.perform(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vec2;

    #[test]
    fn fingers_mean_something_once_they_have_gone_far_enough() {
        let mut sign = Sign::Swipe(3, Vec2::ZERO);
        assert_eq!(sign.swipe(vec2(-30.0, 10.0)), None);
        assert_eq!(
            sign.swipe(vec2(-30.0, 5.0)),
            Some(Trigger::Swipe(3, Side::Left))
        );
        assert_eq!(sign.swipe(vec2(300.0, 5.0)), None, "only once");
        let up = Sign::Swipe(4, Vec2::ZERO).swipe(vec2(20.0, -60.0));
        assert_eq!(up, Some(Trigger::Swipe(4, Side::Top)));

        let mut sign = Sign::Pinch(2);
        assert_eq!(sign.pinch(0.9), None);
        assert_eq!(sign.pinch(1.1), None);
        assert_eq!(sign.pinch(0.7), Some(Trigger::Pinch(2, Pinch::In)));
        assert_eq!(sign.pinch(2.0), None);
        let out = Sign::Pinch(4).pinch(1.3);
        assert_eq!(out, Some(Trigger::Pinch(4, Pinch::Out)));
    }
}
