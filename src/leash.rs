//! Programs that keep the cursor on a leash: a game locks it in place and goes by how the mouse
//! moves, and others keep it inside of their window.
//!
//! They may do that for as long as their window has both the cursor and the keyboard. So
//! every key that leads somewhere else takes the cursor out of there, too.

use smithay::input::pointer::{PointerHandle, RelativeMotionEvent};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point};
use smithay::wayland::compositor::{RegionAttributes, get_parent};
use smithay::wayland::pointer_constraints::{
    PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
};

use crate::state::Aura;

/// How close a cursor that is kept inside gets to the edge, in px.
const PRECISION: f64 = 0.25;

/// What a program does with the cursor at the moment.
enum Leash {
    Locked,
    /// To a part of its surface, or to all of it.
    Confined(Option<RegionAttributes>),
}

fn is_inside(region: Option<&RegionAttributes>, point: Point<f64, Logical>) -> bool {
    region.is_none_or(|region| region.contains(point.to_i32_floor()))
}

/// Where the cursor gets to if it can only be in some places: up to the edge, and along it.
/// If it is out of there already, nothing keeps it.
fn confined(
    at: Point<f64, Logical>,
    to: Point<f64, Logical>,
    may_be_at: impl Fn(Point<f64, Logical>) -> bool,
) -> Point<f64, Logical> {
    if may_be_at(to) || !may_be_at(at) {
        return to;
    }
    let reach = |from: Point<f64, Logical>, to: Point<f64, Logical>| {
        if may_be_at(to) {
            return to;
        }
        let (mut inside, mut outside) = (from, to);
        while (outside.x - inside.x)
            .abs()
            .max((outside.y - inside.y).abs())
            > PRECISION
        {
            let middle = (inside + outside).downscale(2.0);
            match may_be_at(middle) {
                true => inside = middle,
                false => outside = middle,
            }
        }
        inside
    };
    let across = reach(at, (to.x, at.y).into());
    reach(across, (across.x, to.y).into())
}

impl Aura {
    /// The surface that has the cursor, where that is, and what it does with it.
    fn leash(&self) -> Option<(&WlSurface, Point<f64, Logical>, Leash)> {
        let (surface, origin) = self.pointer_focus.as_ref()?;
        let leash = with_pointer_constraint(surface, &self.pointer, |constraint| {
            let constraint = constraint.filter(|constraint| constraint.is_active())?;
            Some(match &*constraint {
                PointerConstraint::Locked(_) => Leash::Locked,
                PointerConstraint::Confined(it) => Leash::Confined(it.region().cloned()),
            })
        })?;
        Some((surface, *origin, leash))
    }

    pub fn is_cursor_leashed(&self) -> bool {
        self.leash().is_some()
    }

    /// The mouse has moved. Programs hear by how much, even if the cursor stays.
    pub fn on_mouse(&mut self, by: &RelativeMotionEvent, time: u32) {
        let pointer = self.pointer.clone();
        let at = pointer.current_location();
        let to = match self.leash() {
            None => Some(at + by.delta),
            Some((_, _, Leash::Locked)) => None,
            Some((surface, origin, Leash::Confined(region))) => {
                let may_be_at = |to: Point<f64, Logical>| {
                    let under = self.under(to).surface;
                    under.is_some_and(|(under, _)| under == *surface)
                        && is_inside(region.as_ref(), to - origin)
                };
                Some(confined(at, at + by.delta, may_be_at))
            }
        };
        pointer.relative_motion(self, self.pointer_focus.clone(), by);
        match to {
            Some(to) => self.on_motion(to, time),
            None => pointer.frame(self),
        }
    }

    /// Gives the cursor to a program that has asked for it, or takes it away.
    pub fn check_leash(&mut self) {
        let Some((surface, origin)) = &self.pointer_focus else {
            return;
        };
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        // In a window of another desktop nobody tells us how the mouse moves.
        let is_allowed = !self.backend.is_nested()
            && self.keyboard.current_focus() == Some(root)
            && self.pointer.current_focus().as_ref() == Some(surface);
        let at = self.pointer.current_location() - *origin;
        with_pointer_constraint(surface, &self.pointer, |constraint| {
            let Some(constraint) = constraint else { return };
            match constraint.is_active() {
                false if is_allowed && is_inside(constraint.region(), at) => constraint.activate(),
                true if !is_allowed => constraint.deactivate(),
                _ => {}
            }
        });
    }
}

impl PointerConstraintsHandler for Aura {
    /// It is looked at together with everything else that has happened.
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {}

    /// A game draws a cursor of its own, and ours goes on from there.
    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        let Some((_, origin, Leash::Locked)) = self.leash().filter(|(it, ..)| *it == surface)
        else {
            return;
        };
        let to = origin + location;
        let under = self.under(to).surface;
        if under.is_some_and(|(under, _)| under == *surface) {
            pointer.set_location(to);
            self.shell.pointer_moved(to.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confined_cursor_gets_to_the_edge_and_goes_along_it() {
        let may_be_at =
            |at: Point<f64, Logical>| (0.0..200.0).contains(&at.x) && (0.0..100.0).contains(&at.y);
        let go = |from: (f64, f64), to: (f64, f64)| confined(from.into(), to.into(), may_be_at);
        assert_eq!(go((10.0, 10.0), (50.0, 60.0)), (50.0, 60.0).into());
        let edge = go((180.0, 10.0), (900.0, 40.0));
        assert!(
            edge.x >= 199.5 && edge.x < 200.0 && edge.y == 40.0,
            "{edge:?}"
        );
        let corner = go((180.0, 10.0), (900.0, 700.0));
        assert!(corner.x >= 199.5 && corner.y >= 99.5 && may_be_at(corner));
        // The window may have moved away from under it.
        assert_eq!(go((300.0, 10.0), (310.0, 10.0)), (310.0, 10.0).into());
    }
}
