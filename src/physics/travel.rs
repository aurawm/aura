//! What is not a window but goes to its place like one, such as the part of a workspace
//! that a screen shows.

use std::f64::consts::TAU;

use super::body::{SOFT_START, Spring};
use super::{MAX_FRAME, MAX_STEP, Params};

/// Distance, and speed in 1/s, below which motion is invisible. What travels is counted in
/// screens, so this is a small part of a px.
const REST_DISTANCE: f64 = 3e-5;
const REST_SPEED: f64 = 1e-3;

/// A number on its way to another one. It sets off as gently as a tile that goes to its
/// slot by itself, and takes as long.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Travel {
    value: f64,
    velocity: f64,
    to: f64,
    /// What pulls it: sets off where the value was, and soon is where it is going.
    pull: f64,
}

impl Travel {
    pub fn at(value: f64) -> Self {
        Self {
            value,
            velocity: 0.0,
            to: value,
            pull: value,
        }
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn is_moving(&self) -> bool {
        self.value != self.to || self.velocity != 0.0
    }

    /// Has it go on to `to` from where it is, with whatever speed it has.
    pub fn send_to(&mut self, to: f64) {
        self.to = to;
    }

    /// Lets go of it at `value` while it moves at `velocity`.
    pub fn release(&mut self, value: f64, velocity: f64) {
        *self = Self {
            velocity,
            ..Self::at(value)
        };
    }

    /// Advances it by `dt` seconds, at no more than `limit` in 1/s.
    pub fn advance(&mut self, dt: f64, limit: f64, params: &Params) {
        let dt = dt.min(MAX_FRAME);
        if !self.is_moving() || dt <= 0.0 {
            return;
        }
        let spring = Spring::new(params.tile.travel, params.tile.damping);
        let steps = (dt / MAX_STEP).ceil();
        let h = dt / steps;
        for _ in 0..steps as u32 {
            let share = 1.0 - (-h * TAU * params.tile.travel / SOFT_START).exp();
            self.pull += (self.to - self.pull) * share;
            let pulled = self.velocity + (self.pull - self.value) * spring.stiffness * h;
            let velocity = pulled * spring.decay(h);
            self.value += velocity * h;
            self.velocity = velocity.clamp(-limit, limit);
        }
        let is_there = (self.to - self.value).abs() < REST_DISTANCE;
        if is_there && self.velocity.abs() < REST_SPEED {
            *self = Self::at(self.to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::physics::{Body, MAX_SPEED, World};

    const FRAME: f64 = 1.0 / 60.0;

    #[test]
    fn it_keeps_pace_with_a_tile() {
        let params = Params::default();
        let slot = |x| Rect::new(x, 0.0, 400.0, 300.0);
        // Even over so many px that neither may go as fast as it would.
        for way in [600.0, 1680.0, 3920.0] {
            let mut world = World::new(params.clone());
            let mut body = Body::new(slot(0.0), 1.0);
            body.teleport(slot(0.0));
            body.send_to(slot(way));
            world.insert(1, body);
            let mut travel = Travel::at(0.0);
            travel.send_to(1.0);
            for frame in 0..80 {
                world.advance(FRAME);
                travel.advance(FRAME, MAX_SPEED / way, &params);
                let tile = world.body(1).unwrap().upright_rect().x;
                let off = (travel.value() * way - tile).abs();
                assert!(off < 1.0, "off by {off} px in frame {frame}");
            }
            assert!(!travel.is_moving());
            assert_eq!(travel.value(), 1.0);
        }
    }

    #[test]
    fn it_goes_on_with_the_speed_it_was_let_go_with() {
        let mut travel = Travel::at(0.0);
        travel.release(0.4, 3.0);
        travel.send_to(1.0);
        travel.advance(FRAME, 5.0, &Params::default());
        assert!(travel.value() > 0.43, "{travel:?}");
        for _ in 0..60 {
            travel.advance(FRAME, 5.0, &Params::default());
            assert!(travel.value() < 1.02, "{travel:?}");
        }
        assert_eq!(travel.value(), 1.0);
    }
}
