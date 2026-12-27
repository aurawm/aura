//! The simulation: every window as a soft body, plus the shock waves that
//! travel between them when one lands.
//!
//! This module knows nothing about Wayland, rendering or tiling. It is told
//! where windows belong and where the cursor is, and answers with where the
//! windows are.

use std::collections::BTreeMap;

mod body;
mod params;
pub mod surface;
mod travel;

pub use body::{Body, Event, Impact, MAX_SPEED};
pub use params::Params;
pub use travel::Travel;

use crate::geom::{Rect, Vec2};

/// Longest time step the integrator takes, in seconds.
const MAX_STEP: f64 = 1.0 / 480.0;
/// Longest frame the simulation tries to catch up with, in seconds. After a
/// stall it is better to lose time than to jump.
const MAX_FRAME: f64 = 0.05;

/// How much of a shock wave runs back against the direction of the impact.
const BACKWASH: f64 = 0.35;
/// The jolt no impact exceeds at a strength of 1, in px/s. Otherwise a hard
/// throw would tear up the layout instead of shaking it.
const HARDEST_JOLT: f64 = 900.0;

/// A ring that spreads out from the outline of a window that landed, and pushes
/// each node it passes.
#[derive(Debug)]
struct Shock<Id> {
    source: Id,
    impact: Impact,
    /// How far the ring has travelled.
    front: f64,
}

#[derive(Debug)]
pub struct World<Id> {
    bodies: BTreeMap<Id, Body>,
    shocks: Vec<Shock<Id>>,
    params: Params,
}

impl<Id: Copy + Ord> World<Id> {
    pub fn new(params: Params) -> Self {
        Self {
            bodies: BTreeMap::new(),
            shocks: Vec::new(),
            params: params.sanitized(),
        }
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    pub fn set_params(&mut self, params: Params) {
        self.params = params.sanitized();
    }

    pub fn insert(&mut self, id: Id, body: Body) {
        self.bodies.insert(id, body);
    }

    pub fn remove(&mut self, id: Id) {
        self.bodies.remove(&id);
    }

    pub fn body(&self, id: Id) -> Option<&Body> {
        self.bodies.get(&id)
    }

    /// Where a body can be seen, tilted in depth as it is.
    pub fn seen(&self, id: Id) -> Option<surface::Nodes> {
        Some(self.bodies.get(&id)?.seen(&self.params))
    }

    pub fn body_mut(&mut self, id: Id) -> Option<&mut Body> {
        self.bodies.get_mut(&id)
    }

    /// Whether anything is moving. While this is false there is nothing to
    /// redraw on behalf of the simulation.
    pub fn is_awake(&self) -> bool {
        !self.shocks.is_empty() || self.bodies.values().any(Body::is_awake)
    }

    /// Has one body go on moving exactly as another one does.
    pub fn take_over(&mut self, from: Id, to: Id) {
        if let Some(body) = self.bodies.get(&from) {
            self.bodies.insert(to, body.clone());
        }
    }

    pub fn grab(&mut self, id: Id, uv: Vec2, cursor: Vec2, slot: Option<Rect>, zoom: f64) {
        if let Some(body) = self.bodies.get_mut(&id) {
            body.grab(uv, cursor, slot, zoom, &self.params);
        }
    }

    /// Starts a shock wave.
    pub fn shock(&mut self, source: Id, impact: Impact) {
        if self.params.impact.strength > 0.0 && impact.speed > 0.0 {
            self.shocks.push(Shock {
                source,
                impact,
                front: 0.0,
            });
        }
    }

    /// Advances the simulation by `dt` seconds and reports what happened.
    pub fn advance(&mut self, dt: f64) -> Vec<(Id, Event)> {
        let mut events = Vec::new();
        let dt = dt.min(MAX_FRAME);
        if dt <= 0.0 {
            return events;
        }

        let steps = (dt / MAX_STEP).ceil();
        let h = dt / steps;
        for step in 1..=steps as u32 {
            let progress = f64::from(step) / steps;
            let first_new = events.len();
            for (id, body) in self.bodies.iter_mut().filter(|(_, b)| b.is_awake()) {
                if let Some(event) = body.step(h, progress, &self.params) {
                    events.push((*id, event));
                }
            }
            for (id, event) in &events[first_new..] {
                if let Event::Impact(impact) = event {
                    self.shock(*id, *impact);
                }
            }
            self.propagate_shocks(h);
        }

        for body in self.bodies.values_mut().filter(|b| b.is_awake()) {
            body.end_frame();
        }
        events
    }

    fn propagate_shocks(&mut self, h: f64) {
        let reach = self.params.impact.reach;
        let strength = self.params.impact.strength;
        for shock in &mut self.shocks {
            let Impact {
                slot,
                direction,
                speed,
            } = shock.impact;
            let passed = shock.front;
            shock.front += self.params.impact.speed * h;

            for (id, body) in &mut self.bodies {
                if *id == shock.source || body.is_held() || !body.tangible {
                    continue;
                }
                let extent = body.extent();
                let mass = (extent.x * extent.y).max(1.0);
                let share = (slot.area() / mass).sqrt().clamp(0.5, 1.5);
                body.kick(|node| {
                    let offset = node - slot.nearest(node);
                    let distance = offset.length();
                    if distance < passed || distance >= shock.front || distance >= reach {
                        return Vec2::ZERO;
                    }
                    let away = offset.normalized();
                    let ahead = (1.0 + away.dot(direction)) * 0.5;
                    let aim = BACKWASH + (1.0 - BACKWASH) * ahead;
                    let jolt = HARDEST_JOLT * (speed * share * aim / HARDEST_JOLT).tanh();
                    let fade = 1.0 - distance / reach;
                    (away + direction * 0.5).normalized() * (jolt * strength * fade * fade)
                });
            }
        }
        self.shocks.retain(|shock| shock.front < reach);
    }
}

#[cfg(test)]
mod tests;
