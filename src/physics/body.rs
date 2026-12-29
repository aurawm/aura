//! One window as a soft body.
//!
//! A body is 16 particles held together by shape matching: every step finds the
//! rigid pose that best explains where the particles are, and pulls each one
//! towards its place in that pose. Rotation, swing, stretch and wobble all fall
//! out of that single rule, and it has no failure mode where the mesh tangles. How
//! much of them there is depends on the parameters, down to a pane of glass that
//! neither bends nor turns.
//!
//! On top of that a body is in one of four situations: resting in a slot or
//! pulled into it, held by the cursor, falling from the hand into a slot, or
//! gliding free.

use std::f64::consts::TAU;
use std::ops::{Add, Mul, Sub};

use super::HARDEST_JOLT;
use super::params::Params;
use super::surface::{self, NODES, Nodes};
use crate::geom::{Rect, Vec2, vec2};

/// Tilt, in radians, at which the pull back upright has doubled. Keeps a hard
/// flick from spinning a window round.
const TILT_STIFFENING: f64 = 0.4;
/// How much harder a tile clings to its slot than it is pulled into it.
const CLING: f64 = 1.7;
/// How much faster than it goes to its slot a tile leans and levels out again, at least.
/// Otherwise it would still be tilted when it is there already.
const LEVELING: f64 = 1.9;
/// How slowly the pull on a tile that sets off sets in, compared to the spring that does
/// the pulling. At 0 all of it would be there at once, and the tile would start with a jerk.
pub(super) const SOFT_START: f64 = 0.8;
/// How fast a window follows a slot that a hand moves, in Hz, at least. The hand would
/// notice if it took its time.
const BY_HAND: f64 = 6.0;
/// Seconds it takes the pane to notice what the hand does. The position of a mouse
/// comes in uneven portions, and a hand is no vice either.
const SOFT_HAND: f64 = 0.02;
/// Nothing on screen moves faster than this, in px/s.
pub const MAX_SPEED: f64 = 9_000.0;
/// Landings slower than this, in px/s, do not register as an impact.
const MIN_IMPACT_SPEED: f64 = 250.0;
/// Shortest and longest time, in seconds, a window takes to fall into its slot
/// from the hand. A thrown one may be faster.
const MIN_FALL: f64 = 0.13;
const MAX_FALL: f64 = 0.24;
/// How much more than its share of an impact the leading edge takes.
const SQUASH: f64 = 0.8;
/// How much of that comes out again at the sides.
const BULGE: f64 = 0.45;
/// How long it shows that a body was hit, in seconds.
const AFTERGLOW: f64 = 0.13;
/// Nodes that reach the edge of the screen within this many seconds of each other
/// belong to the same hit.
const SAME_HIT: f64 = 0.1;
/// A gliding window slower than this, in px/s, comes to rest.
const MIN_GLIDE_SPEED: f64 = 45.0;
/// Error in px, and speed in px/s, below which motion is invisible.
const REST_DISTANCE: f64 = 0.05;
/// A body whose outline is off by no more than this, in px, covers its slot.
const COVERS: f64 = 4.0;
const REST_SPEED: f64 = 1.5;

/// A damped spring, precomputed from a frequency in Hz and a damping ratio.
#[derive(Debug, Clone, Copy)]
pub(super) struct Spring {
    pub stiffness: f64,
    damping: f64,
}

impl Spring {
    pub fn new(frequency: f64, ratio: f64) -> Self {
        let omega = TAU * frequency;
        Self {
            stiffness: omega * omega,
            damping: 2.0 * ratio * omega,
        }
    }

    /// Fraction of velocity left after `h` seconds. Damping is integrated
    /// exactly so that no amount of it can destabilise a step.
    pub fn decay(self, h: f64) -> f64 {
        (-self.damping * h).exp()
    }
}

/// A value that follows a target like the particles do.
#[derive(Debug, Clone, Copy)]
struct Follower<T> {
    value: T,
    velocity: T,
}

impl<T> Follower<T>
where
    T: Copy + Default + Add<Output = T> + Sub<Output = T> + Mul<f64, Output = T>,
{
    fn at(value: T) -> Self {
        Self {
            value,
            velocity: T::default(),
        }
    }

    fn follow(&mut self, target: T, spring: Spring, h: f64) {
        let pull = (target - self.value) * spring.stiffness;
        self.velocity = (self.velocity + pull * h) * spring.decay(h);
        self.value = self.value + self.velocity * h;
    }
}

/// The best rigid explanation of where the particles are and how they move.
#[derive(Debug, Clone, Copy)]
struct Pose {
    center: Vec2,
    velocity: Vec2,
    angle: f64,
    /// Angular velocity in rad/s.
    spin: f64,
}

impl Pose {
    fn velocity_at(&self, offset: Vec2) -> Vec2 {
        self.velocity + offset.perp() * self.spin
    }
}

/// Where and how firmly the cursor holds a body.
#[derive(Debug, Clone)]
struct Grab {
    /// Weights that locate the held point on the sheet.
    at: [f64; NODES],
    /// Share of the cursor's pull each node feels.
    pull: [f64; NODES],
    /// Cursor position at the start and at the end of the current frame.
    from: Vec2,
    to: Vec2,
    /// Where the hand was at the end of the last step, and how fast it moves.
    hand: Vec2,
    speed: Vec2,
    /// Slot the window has not been torn out of yet.
    slot: Option<Rect>,
    /// Size of the undeformed window in the hand, before `zoom`.
    size: Vec2,
    zoom: f64,
}

/// The way from the hand into a slot: a parabola that ends on it. Unlike a
/// spring, which brakes on arrival, it is fastest at the very end.
#[derive(Debug, Clone, Copy)]
struct Fall {
    /// Seconds until the window arrives.
    left: f64,
    acceleration: Vec2,
    /// Has the window upright by then.
    upright: Spring,
}

impl Fall {
    /// Plans a fall under an acceleration of `pull` px/s², in steps of `h`
    /// seconds.
    fn new(pose: &Pose, target: Vec2, pull: f64, h: f64) -> Self {
        let way = target - pose.center;
        let distance = way.length();
        let approach = pose.velocity.dot(way.normalized());
        let mut time = ((approach * approach + 2.0 * pull * distance).sqrt() - approach) / pull;
        time = time
            .clamp(MIN_FALL, MAX_FALL)
            .max(2.0 * distance / MAX_SPEED);
        if approach > 0.0 {
            // What is already fast enough is not slowed down again.
            time = time.min(distance / approach);
        }
        // Anything but whole steps would carry it past its slot.
        let time = (time / h).ceil().max(1.0) * h;
        Self {
            left: time,
            acceleration: (way - pose.velocity * time) * (2.0 / (time * (time + h))),
            upright: Spring::new(1.0 / time, 1.0),
        }
    }
}

#[expect(clippy::large_enum_variant, reason = "there is one per window")]
#[derive(Debug, Clone)]
enum Mode {
    /// Pulled into a slot.
    Slot(Rect),
    /// Let go, on its way into a slot. The way is planned on the first step.
    Falling(Rect, Option<Fall>),
    Held(Grab),
    /// Flying freely inside the given bounds.
    Glide(Rect),
}

/// What a slot does with its window.
#[derive(Debug, Clone, Copy)]
enum Pace {
    /// It holds the window, which is there already or was dropped into it.
    Holds,
    /// It has the window keep up with a hand, or takes it back from one.
    Follows,
    /// It has the window come by itself. What pulls is this rectangle, which sets off
    /// where the window was and soon is where the slot is.
    Travels(Rect),
}

/// A window hitting its slot, or the edge of the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    /// The outline of the window at that moment.
    pub slot: Rect,
    /// Where the window was going.
    pub direction: Vec2,
    /// Speed handed over to the surroundings, in px/s.
    pub speed: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// A window has arrived in its slot, which shakes the others.
    Impact(Impact),
    /// A gliding window has hit the edge of the screen.
    Bounce(Impact),
    /// A gliding window stopped and now belongs at this rectangle.
    CameToRest(Rect),
}

#[derive(Debug, Clone)]
pub struct Body {
    pos: Nodes,
    vel: Nodes,
    /// Size of the undeformed window before `zoom`.
    extent: Follower<Vec2>,
    zoom: Follower<f64>,
    /// 0 lying in its slot, 1 up in the air.
    lift: Follower<f64>,
    /// How far it is tilted out of the plane of the screen, in radians. It points to
    /// the side that is further away.
    swing: Follower<Vec2>,
    /// Weights that locate the point it was held at last. That one stays where it is
    /// while the rest swings.
    hinge: [f64; NODES],
    /// Whether it was a hand that tilted it. The air alone neither stretches nor bends
    /// a window.
    pulled: bool,
    /// Size it has in its slot, relative to that. Less than 1 if it is going away.
    stature: f64,
    /// How hard the body was hit a moment ago, 0 to 1.
    glow: f64,
    /// For how long, in seconds, touching an edge again is still the same hit, to
    /// the sides and up and down.
    touching: Vec2,
    mode: Mode,
    pace: Pace,
    awake: bool,
    /// Whether shock waves affect this body. Off for windows nobody can see.
    pub tangible: bool,
}

impl Body {
    /// A body that starts out centred on `slot` at `scale` times its size and
    /// is pulled into place from there.
    pub fn new(slot: Rect, scale: f64) -> Self {
        Self {
            pos: surface::flat(Rect::from_center_size(slot.center(), slot.size() * scale)),
            vel: [Vec2::ZERO; NODES],
            extent: Follower::at(slot.size()),
            zoom: Follower::at(scale),
            lift: Follower::at(0.0),
            swing: Follower::at(Vec2::ZERO),
            hinge: middle(),
            pulled: false,
            stature: 1.0,
            glow: 0.0,
            touching: Vec2::ZERO,
            mode: Mode::Slot(slot),
            pace: Pace::Travels(slot),
            awake: true,
            tangible: true,
        }
    }

    /// Where the window is, as if it was not tilted in depth.
    #[cfg(test)]
    pub fn nodes(&self) -> &Nodes {
        &self.pos
    }

    /// How far it is tilted in depth, in radians, towards the side further away.
    pub fn swung(&self) -> Vec2 {
        self.swing.value
    }

    /// Where the window can be seen: the side that is tilted away from the eye is
    /// smaller, and the near one is larger. The load that tilts it also stretches it
    /// along the way it is pulled, and bends it a little into a wide and shallow bowl,
    /// which shows as curved edges.
    pub(super) fn seen(&self, params: &Params) -> Nodes {
        let angle = self.swing.value.length();
        if angle == 0.0 {
            return self.pos;
        }
        let away = self.swing.value / angle;
        let (sin, cos) = angle.sin_cos();
        let size = self.extent.value * self.zoom.value;
        let length = size.x.max(size.y).max(1.0);
        let load = match self.pulled {
            true => (angle / params.swing.max_angle.to_radians()).min(1.0),
            false => 0.0,
        };
        let stretch = 1.0 + params.swing.stretch * load;
        let bend = params.swing.bend * load * length;
        let eye = length * params.swing.distance;
        let center = self.center();
        let mut seen = self.pos;
        for (i, pos) in seen.iter_mut().enumerate() {
            let offset = *pos - center;
            let flat = offset.dot(away);
            let along = flat * stretch;
            // From -0.5 in the middle, which comes closer, to 0.5 at the corners, so
            // that bending alone makes the window neither larger nor smaller.
            let outside = (surface::rest_uv(i) - vec2(0.5, 0.5)).length_sq() * 2.0 - 0.5;
            let depth = along * sin + bend * outside;
            // The limit only matters to a window that is bent out of all proportion.
            let shrink = (1.0 + depth / eye).max(0.2);
            *pos = center + (offset + away * (along * cos - flat)) / shrink;
        }
        let moved = surface::blend(&self.pos, &self.hinge) - surface::blend(&seen, &self.hinge);
        for node in &mut seen {
            *node += moved;
        }
        seen
    }

    /// Size of the undeformed window at normal zoom. This is the space window
    /// contents, borders and corners are laid out in.
    pub fn extent(&self) -> Vec2 {
        self.extent.value
    }

    pub fn lift(&self) -> f64 {
        self.lift.value.clamp(0.0, 1.0)
    }

    /// As if it had been hit, but without moving.
    pub fn light_up(&mut self) {
        self.glow = 1.0;
        self.awake = true;
    }

    /// How hard the body was hit, from 0 to 1. Fades within a moment.
    pub fn glow(&self) -> f64 {
        self.glow
    }

    pub fn is_awake(&self) -> bool {
        self.awake
    }

    pub fn is_held(&self) -> bool {
        matches!(self.mode, Mode::Held(_))
    }

    pub fn is_gliding(&self) -> bool {
        matches!(self.mode, Mode::Glide(_))
    }

    /// Whether it arrived in its slot, even if it still wobbles a little.
    pub fn covers_slot(&self) -> bool {
        let Mode::Slot(slot) = &self.mode else {
            return false;
        };
        let home = surface::flat(*slot);
        (self.pos.iter().zip(&home)).all(|(pos, home)| (*pos - *home).length() < COVERS)
    }

    pub fn center(&self) -> Vec2 {
        mean(&self.pos)
    }

    pub fn velocity(&self) -> Vec2 {
        mean(&self.vel)
    }

    /// Where the window would be if it were neither tilted, bent nor zoomed.
    pub fn upright_rect(&self) -> Rect {
        Rect::from_center_size(self.center(), self.extent.value)
    }

    /// Sends the body to `slot`. Whatever momentum it has, it keeps: coming from
    /// the hand it slams into the slot, otherwise it is drawn there smoothly.
    pub fn send_to(&mut self, slot: Rect) {
        let (mode, pace) = match &self.mode {
            Mode::Slot(current) | Mode::Falling(current, _) if *current == slot => return,
            Mode::Slot(_) => {
                let from = match self.pace {
                    Pace::Travels(from) => from,
                    Pace::Holds | Pace::Follows => self.upright_rect(),
                };
                (Mode::Slot(slot), Pace::Travels(from))
            }
            Mode::Held(Grab { slot: Some(_), .. }) => (Mode::Slot(slot), Pace::Follows),
            Mode::Falling(..) | Mode::Held(_) | Mode::Glide(_) => {
                (Mode::Falling(slot, None), Pace::Holds)
            }
        };
        self.mode = mode;
        self.pace = pace;
        self.awake = true;
    }

    /// The same for a slot that a hand moves right now, so the body keeps up with it.
    pub fn follow(&mut self, slot: Rect) {
        self.send_to(slot);
        if let Pace::Travels(_) = self.pace {
            self.pace = Pace::Follows;
        }
    }

    /// Moves the body and its slot together, without any visible motion
    /// relative to each other.
    pub fn teleport(&mut self, slot: Rect) {
        self.pos = surface::flat(slot);
        self.vel = [Vec2::ZERO; NODES];
        self.extent = Follower::at(slot.size());
        self.zoom = Follower::at(1.0);
        self.lift = Follower::at(0.0);
        self.swing = Follower::at(Vec2::ZERO);
        self.hinge = middle();
        self.pulled = false;
        self.stature = 1.0;
        self.glow = 0.0;
        self.mode = Mode::Slot(slot);
        self.pace = Pace::Holds;
        self.awake = false;
    }

    /// Moves the body together with everything it goes by, as if the space around it had
    /// moved the other way. Whatever it was doing, it goes on with.
    pub fn shift(&mut self, by: Vec2) {
        if let Mode::Slot(slot) = self.mode
            && !self.awake
        {
            // One that lies still covers its slot exactly, there as well as here.
            return self.teleport(slot.translated(by));
        }
        for pos in &mut self.pos {
            *pos += by;
        }
        match &mut self.mode {
            Mode::Slot(rect) | Mode::Falling(rect, _) | Mode::Glide(rect) => {
                *rect = rect.translated(by);
            }
            Mode::Held(grab) => {
                for point in [&mut grab.from, &mut grab.to, &mut grab.hand] {
                    *point += by;
                }
                grab.slot = grab.slot.map(|slot| slot.translated(by));
            }
        }
        if let Pace::Travels(from) = &mut self.pace {
            *from = from.translated(by);
        }
    }

    /// Gives the body another slot as if that had been its slot all along: it has the new
    /// size at once, and is still as far away as before.
    pub fn refit(&mut self, slot: Rect) {
        let Mode::Slot(old) = self.mode else {
            return self.teleport(slot);
        };
        let center = slot.center() + (self.center() - old.center());
        let size = slot.size() * self.zoom.value;
        self.pos = surface::flat(Rect::from_center_size(center, size));
        self.extent = Follower::at(slot.size());
        if let Pace::Travels(from) = &mut self.pace {
            let center = slot.center() + (from.center() - old.center());
            *from = Rect::from_center_size(center, slot.size());
        }
        self.mode = Mode::Slot(slot);
    }

    /// Has the body shrink to `scale` times the size of its slot, as if it went away from
    /// the eye. It never comes to rest like that, so somebody has to take it away.
    pub fn recede(&mut self, scale: f64) {
        self.stature = scale;
        self.awake = true;
    }

    /// Takes hold of the body at `cursor`. If `slot` is given the body keeps
    /// clinging to it until [`Body::tear`] is called.
    pub fn grab(&mut self, uv: Vec2, cursor: Vec2, slot: Option<Rect>, zoom: f64, params: &Params) {
        let at = surface::weights(uv);
        let norm: f64 = at.iter().map(|w| w * w).sum();
        let grip = params.hold.grip;
        let size = match &self.mode {
            Mode::Slot(slot) | Mode::Falling(slot, _) => slot.size(),
            Mode::Held(grab) => grab.size,
            Mode::Glide(_) => self.extent.value,
        };
        let from = surface::blend(&self.pos, &at);
        self.hinge = at;
        self.pulled = true;
        self.mode = Mode::Held(Grab {
            at,
            pull: at.map(|w| (1.0 - grip) * w / norm + grip),
            from,
            to: cursor,
            hand: from,
            speed: Vec2::ZERO,
            slot,
            size,
            zoom,
        });
        self.pace = Pace::Holds;
        self.awake = true;
    }

    pub fn drag_to(&mut self, cursor: Vec2) {
        if let Mode::Held(grab) = &mut self.mode {
            grab.to = cursor;
        }
    }

    /// Lets go of the slot the body was still clinging to.
    pub fn tear(&mut self) {
        if let Mode::Held(grab) = &mut self.mode {
            grab.slot = None;
        }
    }

    /// Lets the body fly until friction stops it.
    pub fn glide(&mut self, bounds: Rect) {
        self.mode = Mode::Glide(bounds);
        self.pace = Pace::Holds;
        self.awake = true;
    }

    /// Changes the velocity of the whole body to `velocity`, preserving wobble.
    pub fn set_velocity(&mut self, velocity: Vec2) {
        let change = velocity.clamp_length(MAX_SPEED) - self.velocity();
        for v in &mut self.vel {
            *v += change;
        }
        self.awake = true;
    }

    /// Adds velocity to each node as given by `kick(node position)`.
    pub(super) fn kick(&mut self, mut kick: impl FnMut(Vec2) -> Vec2) {
        for (pos, vel) in self.pos.iter().zip(&mut self.vel) {
            let change = kick(*pos);
            if change != Vec2::ZERO {
                *vel += change;
                self.glow = self.glow.max(glow_after(change.length()));
                self.awake = true;
            }
        }
    }

    /// Advances by `h` seconds, ending `progress` (0..=1) through the frame.
    pub(super) fn step(&mut self, h: f64, progress: f64, params: &Params) -> Option<Event> {
        let jelly = Spring::new(params.jelly.frequency, params.jelly.damping);
        let eagerness = self.eagerness(params);
        let tile = Spring::new(eagerness, params.tile.damping);
        let hanging = Spring::new(params.hold.upright, params.hold.upright_damping);

        let size = self.extent.value * self.zoom.value;
        let growth =
            self.extent.velocity * self.zoom.value + self.extent.value * self.zoom.velocity;
        let pose = self.pose(size, params.hold.rotate);
        let (sin, cos) = pose.angle.sin_cos();
        if let (Mode::Slot(slot), Pace::Travels(from)) = (&self.mode, &mut self.pace) {
            *from = from.lerp(*slot, 1.0 - (-h * TAU * eagerness / SOFT_START).exp());
        }
        let pulling = self.pulling();

        // What acts on the body as a whole.
        let mut slot = None;
        let mut pull = Vec2::ZERO;
        let mut drag = 0.0;
        let mut upright = None;
        match &mut self.mode {
            Mode::Slot(rect) => {
                let rect = pulling.unwrap_or(*rect);
                let place = Rect::from_center_size(rect.center(), rect.size() * self.stature);
                slot = Some((surface::flat(place), tile));
            }
            Mode::Falling(rect, fall) => {
                let fall = fall
                    .get_or_insert_with(|| Fall::new(&pose, rect.center(), params.impact.pull, h));
                pull = fall.acceleration;
                upright = Some(fall.upright);
            }
            Mode::Held(Grab {
                slot: Some(rect), ..
            }) => {
                let cling = Spring::new(params.tile.frequency * CLING, params.tile.damping);
                slot = Some((surface::flat(*rect), cling));
            }
            Mode::Held(_) => {
                pull = vec2(0.0, params.hold.gravity);
                drag = params.hold.air_drag;
                upright = Some(hanging);
            }
            Mode::Glide(_) => {
                drag = params.throw.friction;
                upright = Some(hanging);
            }
        }
        let spin_change = upright.map_or(0.0, |spring| {
            let stiffening = 1.0 + (pose.angle / TILT_STIFFENING).powi(2);
            let torque = -pose.angle * spring.stiffness * stiffening;
            (pose.spin + torque * h) * spring.decay(h) - pose.spin
        });

        // The slot and the air only brake the window as a whole. How long it
        // keeps wobbling is up to the jelly.
        let wobble_left = jelly.decay(h);
        let speed_left = (-drag * h).exp() * slot.as_ref().map_or(1.0, |(_, s)| s.decay(h));

        let before = self.pos;
        for i in 0..NODES {
            let offset = self.pos[i] - pose.center;
            let goal = pose.center + rotated(rest_offset(i, size), sin, cos);

            // Moving, turning and changing size is not wobbling.
            let rigid = pose.velocity_at(offset) + rotated(rest_offset(i, growth), sin, cos);
            let wobble = self.vel[i] - rigid + (goal - self.pos[i]) * (jelly.stiffness * h);
            let mut vel = rigid + offset.perp() * spin_change + pull * h;
            if let Some((home, spring)) = &slot {
                vel += (home[i] - self.pos[i]) * (spring.stiffness * h);
            }
            self.vel[i] = vel * speed_left + wobble * wobble_left;
            self.pos[i] += self.vel[i] * h;
        }

        self.resize(tile, h);
        self.swing(progress, params, h);
        self.glow *= (-h / AFTERGLOW).exp();
        let size = self.extent.value * self.zoom.value;

        if let Mode::Held(grab) = &self.mode {
            let error = grab.from.lerp(grab.to, progress) - surface::blend(&self.pos, &grab.at);
            for (pos, pull) in self.pos.iter_mut().zip(&grab.pull) {
                *pos += error * *pull;
            }
        }
        self.limit_stretch(size, params);
        if let Mode::Held(grab) = &self.mode {
            // Whatever the limit undid comes back as motion of the whole
            // window: the held point is under the cursor, always.
            let error = grab.from.lerp(grab.to, progress) - surface::blend(&self.pos, &grab.at);
            for pos in &mut self.pos {
                *pos += error;
            }
        }
        for i in 0..NODES {
            self.vel[i] = ((self.pos[i] - before[i]) / h).clamp_length(MAX_SPEED);
        }

        match &mut self.mode {
            Mode::Falling(slot, Some(fall)) => {
                let slot = *slot;
                fall.left -= h;
                if fall.left > h * 0.5 {
                    return None;
                }
                self.mode = Mode::Slot(slot);
                // It is level by now, and the hand is long gone.
                self.pulled = false;
                self.hit(slot, params.impact.transfer).map(Event::Impact)
            }
            Mode::Glide(bounds) => {
                let bounds = *bounds;
                // What stops at the edge has hit it first.
                self.bounce(bounds, params, h)
                    .map(Event::Bounce)
                    .or_else(|| self.come_to_rest(bounds, pose.spin))
            }
            Mode::Slot(_) | Mode::Falling(_, None) | Mode::Held(_) => None,
        }
    }

    /// Called once all steps of a frame are done.
    pub(super) fn end_frame(&mut self) {
        match &mut self.mode {
            Mode::Held(grab) => grab.from = grab.to,
            Mode::Slot(slot) => {
                let slot = *slot;
                if self.is_settled(slot) {
                    self.teleport(slot);
                }
            }
            Mode::Falling(..) | Mode::Glide(_) => {}
        }
        debug_assert!(self.pos.iter().all(|p| p.is_finite()));
    }

    /// Advances the undeformed size. It obeys the same spring as the particles,
    /// so a window that merely changes size is never under tension.
    fn resize(&mut self, tile: Spring, h: f64) {
        let (extent, zoom, lift) = match &self.mode {
            Mode::Slot(slot) | Mode::Falling(slot, _) => {
                let slot = self.pulling().unwrap_or(*slot);
                (slot.size(), self.stature, 0.0)
            }
            Mode::Held(grab) if grab.slot.is_some() => (grab.size, 1.0, 0.35),
            Mode::Held(grab) => (grab.size, grab.zoom, 1.0),
            Mode::Glide(_) => (self.extent.value, 1.0, 1.0),
        };
        self.extent.follow(extent, tile, h);
        self.zoom.follow(zoom, tile, h);
        self.lift.follow(lift, Spring::new(3.2, 1.0), h);
    }

    /// How fast the slot pulls it in, in Hz.
    fn eagerness(&self, params: &Params) -> f64 {
        match self.pace {
            Pace::Holds => params.tile.frequency,
            Pace::Follows => params.tile.travel.max(BY_HAND),
            Pace::Travels(_) => params.tile.travel,
        }
    }

    /// What it is pulled to instead of its slot while it travels.
    fn pulling(&self) -> Option<Rect> {
        match self.pace {
            Pace::Travels(from) => Some(from),
            Pace::Holds | Pace::Follows => None,
        }
    }

    /// Tilts the window in depth. In the hand it hangs from that and is slow to follow,
    /// and the air holds it back. On the way to another slot it is only the air, which
    /// does less. In free flight nothing pulls at one side of it, so it levels out.
    fn swing(&mut self, progress: f64, params: &Params, h: f64) {
        let swing = &params.swing;
        let most = swing.max_angle.to_radians();
        let mut spring = Spring::new(swing.frequency, swing.damping);
        // It resists more and more, so it nears the limit but never hits it.
        let resisted = |load: Vec2| match most > 0.0 {
            true => load.normalized() * (most * (load.length() / most).tanh()),
            false => Vec2::ZERO,
        };
        let travel = self.travel();
        // Where the window would hang if all of this went on.
        let mut balance = Vec2::ZERO;
        match &mut self.mode {
            Mode::Held(grab) => {
                let hand = grab.from.lerp(grab.to, progress);
                let speed = ((hand - grab.hand) / h).clamp_length(MAX_SPEED);
                let faster = (speed - grab.speed) * (1.0 - (-h / SOFT_HAND).exp());
                grab.hand = hand;
                grab.speed += faster;
                balance = resisted((faster / h + grab.speed * swing.air_drag) / swing.weight);
            }
            Mode::Slot(_) => {
                let frequency = swing.frequency.max(self.eagerness(params) * LEVELING);
                spring = Spring::new(frequency, swing.damping);
                balance = resisted(travel * (swing.air_drag / swing.weight)) * swing.tiles;
            }
            // It lands flat.
            Mode::Falling(_, Some(fall)) => spring = fall.upright,
            Mode::Falling(_, None) | Mode::Glide(_) => {}
        }
        self.swing.follow(balance, spring, h);

        // Only a window that swings freely, or a new limit, gets it here.
        let Follower { value, velocity } = &mut self.swing;
        if value.length() > most {
            let away = value.normalized();
            *value = away * most;
            *velocity -= away * velocity.dot(away).max(0.0);
        }
    }

    /// How fast the window goes somewhere, which is not the same as getting larger: what
    /// counts for each direction is the edge that moves less.
    fn travel(&self) -> Vec2 {
        let (first, last) = (self.vel[0], self.vel[NODES - 1]);
        let common = |a: f64, b: f64| match a * b > 0.0 {
            true => a.abs().min(b.abs()) * a.signum(),
            false => 0.0,
        };
        vec2(common(first.x, last.x), common(first.y, last.y))
    }

    /// If the body does not rotate its pose is always upright. Whatever would turn
    /// it then counts as a deformation, which the jelly undoes.
    fn pose(&self, size: Vec2, rotates: bool) -> Pose {
        let center = mean(&self.pos);
        let velocity = mean(&self.vel);
        let (mut angle, mut spin) = (0.0, 0.0);
        if rotates {
            let (mut inertia, mut momentum) = (0.0, 0.0);
            for (pos, vel) in self.pos.iter().zip(&self.vel) {
                let offset = *pos - center;
                inertia += offset.length_sq();
                momentum += offset.cross(*vel - velocity);
            }
            angle = self.angle(center, size);
            spin = momentum / inertia.max(1.0);
        }
        Pose {
            center,
            velocity,
            angle,
            spin,
        }
    }

    /// The tilt that explains best where the particles are.
    fn angle(&self, center: Vec2, size: Vec2) -> f64 {
        let (mut along, mut across) = (0.0, 0.0);
        for (i, pos) in self.pos.iter().enumerate() {
            let rest = rest_offset(i, size);
            along += rest.dot(*pos - center);
            across += rest.cross(*pos - center);
        }
        across.atan2(along)
    }

    /// Keeps every node within reach of its place in the rigid pose.
    fn limit_stretch(&mut self, size: Vec2, params: &Params) {
        let limit = size.x.min(size.y) * params.jelly.max_stretch;
        let center = mean(&self.pos);
        let angle = match params.hold.rotate {
            true => self.angle(center, size),
            false => 0.0,
        };
        let (sin, cos) = angle.sin_cos();
        for (i, pos) in self.pos.iter_mut().enumerate() {
            let goal = center + rotated(rest_offset(i, size), sin, cos);
            *pos = goal + (*pos - goal).clamp_length(limit);
        }
    }

    /// Hands part of the momentum over to the surroundings as the body arrives
    /// in its slot. The leading edge hits first, so it loses more than the
    /// trailing one: the window squashes, and bulges at the sides.
    fn hit(&mut self, slot: Rect, transfer: f64) -> Option<Impact> {
        let velocity = self.velocity();
        let speed = velocity.length();
        if speed < MIN_IMPACT_SPEED {
            return None;
        }
        let (direction, side) = (velocity / speed, (velocity / speed).perp());
        let reach = |axis: Vec2| (slot.w * axis.x.abs() + slot.h * axis.y.abs()).max(1.0) * 0.5;
        let (depth, breadth) = (reach(direction), reach(side));
        let lost = speed * transfer;
        for (i, vel) in self.vel.iter_mut().enumerate() {
            let place = rest_offset(i, slot.size());
            let lead = place.dot(direction) / depth;
            let aside = place.dot(side) / breadth;
            *vel -= direction * (lost * (1.0 + SQUASH * lead));
            *vel += side * (lost * SQUASH * BULGE * aside);
        }
        self.glow = self.glow.max(glow_after(lost));
        Some(Impact {
            slot,
            direction,
            speed: lost,
        })
    }

    /// Bounces off the bounds. A soft window does so node by node: it flattens
    /// against a screen edge before it comes back, and the first of them counts as
    /// the hit. One that cannot bend hits the edge as a whole.
    fn bounce(&mut self, bounds: Rect, params: &Params, h: f64) -> Option<Impact> {
        let restitution = params.throw.bounce;
        let mut hit = match params.jelly.max_stretch > 0.0 {
            true => self.bounce_nodes(bounds, restitution),
            false => self.bounce_whole(bounds, params, h),
        };
        for (hit, touching) in [
            (&mut hit.x, &mut self.touching.x),
            (&mut hit.y, &mut self.touching.y),
        ] {
            *touching -= h;
            if *hit != 0.0 {
                let is_new = *touching <= 0.0;
                *touching = SAME_HIT;
                *hit = if is_new { *hit } else { 0.0 };
            }
        }
        let speed = hit.length();
        (speed >= MIN_IMPACT_SPEED).then(|| Impact {
            slot: self.upright_rect(),
            direction: hit / speed,
            speed: speed * (1.0 - restitution),
        })
    }

    /// Returns the speed at which it went over the edge, to the sides and up and
    /// down.
    fn bounce_nodes(&mut self, bounds: Rect, restitution: f64) -> Vec2 {
        let size = self.extent.value;
        let (min, max) = (bounds.min(), bounds.max());
        let fits = (size.x < bounds.w, size.y < bounds.h);
        let mut hit = Vec2::ZERO;
        let harder = |a: f64, b: f64| if a.abs() > b.abs() { a } else { b };
        for (pos, vel) in self.pos.iter_mut().zip(&mut self.vel) {
            if fits.0 {
                let speed = bounce_axis(&mut pos.x, &mut vel.x, min.x, max.x, restitution);
                hit.x = harder(speed, hit.x);
            }
            if fits.1 {
                let speed = bounce_axis(&mut pos.y, &mut vel.y, min.y, max.y, restitution);
                hit.y = harder(speed, hit.y);
            }
        }
        hit
    }

    /// The same for a window that cannot bend. One that was let go beyond the edge
    /// is pulled back instead of jumping.
    fn bounce_whole(&mut self, bounds: Rect, params: &Params, h: f64) -> Vec2 {
        let (center, velocity) = (self.center(), self.velocity());
        let (mut low, mut high) = (center, center);
        for pos in &self.pos {
            low = vec2(low.x.min(pos.x), low.y.min(pos.y));
            high = vec2(high.x.max(pos.x), high.y.max(pos.y));
        }
        let pulled = 1.0 - (-TAU * params.tile.frequency * h).exp();
        // Returns the speed of the hit, the new speed, and the way back.
        let axis = |low: f64, high: f64, min: f64, max: f64, speed: f64| {
            let over = (high - max).max(0.0) + (low - min).min(0.0);
            if over == 0.0 || high - low >= max - min {
                return (0.0, speed, 0.0);
            }
            let hit = if speed * over > 0.0 { speed } else { 0.0 };
            let after = if hit == 0.0 {
                speed
            } else {
                -speed * params.throw.bounce
            };
            let just_now = over.abs() <= hit.abs() * h * 1.01 + REST_DISTANCE;
            (hit, after, if just_now { -over } else { -over * pulled })
        };
        let (min, max) = (bounds.min(), bounds.max());
        let x = axis(low.x, high.x, min.x, max.x, velocity.x);
        let y = axis(low.y, high.y, min.y, max.y, velocity.y);
        let (faster, back) = (vec2(x.1, y.1) - velocity, vec2(x.2, y.2));
        for (pos, vel) in self.pos.iter_mut().zip(&mut self.vel) {
            *pos += back;
            *vel += faster;
        }
        vec2(x.0, y.0)
    }

    fn come_to_rest(&mut self, bounds: Rect, spin: f64) -> Option<Event> {
        if self.velocity().length() > MIN_GLIDE_SPEED || spin.abs() > 0.3 {
            return None;
        }
        let slot = self.upright_rect().round().moved_inside(bounds);
        self.mode = Mode::Slot(slot);
        Some(Event::CameToRest(slot))
    }

    fn is_settled(&self, slot: Rect) -> bool {
        if self.stature != 1.0 {
            return false;
        }
        let home = surface::flat(slot);
        let still = |distance: f64, speed: f64| distance < REST_DISTANCE && speed < REST_SPEED;
        self.pos
            .iter()
            .zip(&home)
            .zip(&self.vel)
            .all(|((pos, home), vel)| still((*pos - *home).length(), vel.length()))
            && still(
                (self.extent.value - slot.size()).length(),
                self.extent.velocity.length(),
            )
            && still(
                (self.zoom.value - 1.0).abs() * slot.w.max(slot.h),
                self.zoom.velocity.abs() * slot.w.max(slot.h),
            )
            && still(
                self.swing.value.length() * slot.w.max(slot.h),
                self.swing.velocity.length() * slot.w.max(slot.h),
            )
            && self.lift.value.abs() < 0.004
            && self.glow < 0.01
    }
}

/// How bright a sudden change of speed makes a body glow.
fn glow_after(change: f64) -> f64 {
    (change / HARDEST_JOLT).tanh()
}

/// Returns the speed at which it went over the edge.
fn bounce_axis(pos: &mut f64, vel: &mut f64, min: f64, max: f64, restitution: f64) -> f64 {
    let speed = *vel;
    if *pos < min {
        *pos = min;
        *vel = speed.abs() * restitution;
        speed.min(0.0)
    } else if *pos > max {
        *pos = max;
        *vel = -speed.abs() * restitution;
        speed.max(0.0)
    } else {
        0.0
    }
}

/// Weights that locate the middle of a sheet.
fn middle() -> [f64; NODES] {
    surface::weights(vec2(0.5, 0.5))
}

fn rest_offset(i: usize, size: Vec2) -> Vec2 {
    (surface::rest_uv(i) - vec2(0.5, 0.5)).scale(size)
}

fn rotated(v: Vec2, sin: f64, cos: f64) -> Vec2 {
    vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

fn mean(nodes: &Nodes) -> Vec2 {
    let mut sum = Vec2::ZERO;
    for node in nodes {
        sum += *node;
    }
    sum / NODES as f64
}
