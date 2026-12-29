//! Fingers that take the user to the workspace beside this one, or to the overview and back.
//!
//! As long as they pull, only the view of things follows them, and the next workspace looks
//! in from its side. Once they let go, windows are on their own: they go on as fast as the
//! fingers did, to where they belong then.

use super::view::{FLICK, GIVE, SWIPE, WORKSPACE_GAP};
use super::{CellId, Shell, Trail, WindowId};
use crate::config::WORKSPACES;
use crate::geom::{Vec2, vec2};
use crate::physics::Travel;

/// How far fingers have to go for the whole way to the overview, in what a touchpad calls
/// px. There is less room for them up and down.
pub(super) const RISE: f64 = 250.0;

/// Fingers that pull at a workspace, sideways.
#[derive(Debug)]
pub(super) struct Slide {
    workspace: usize,
    /// What is to the left of it, and to the right.
    beside: [Option<usize>; 2],
    /// How far they have pulled, in workspaces. More than 0 is on the way to the right one.
    at: f64,
    trail: Trail,
}

impl Slide {
    /// How far it has gone. It resists where there is nothing.
    fn seen_at(&self) -> f64 {
        let [left, right] = self
            .beside
            .map(|index| f64::from(u8::from(index.is_some())));
        let inside = self.at.clamp(-left, right);
        inside + GIVE * ((self.at - inside) / (2.0 * GIVE)).tanh()
    }

    fn has(&self, workspace: usize) -> bool {
        self.workspace == workspace || self.beside.contains(&Some(workspace))
    }
}

/// Fingers that pull everything away from the user, or back.
#[derive(Debug)]
pub(super) struct Rise {
    /// As far as [`Shell::far`].
    at: f64,
    trail: Trail,
}

impl Shell {
    /// The next workspace of this screen on a side that has a window. Behind the last one
    /// there is an empty one, to start something new.
    pub(super) fn neighbour(&self, back: bool) -> Option<usize> {
        let here = self.active_workspace();
        let is_used = |index: &usize| {
            let workspace = self.workspace(*index);
            workspace.screen == self.active_screen && !workspace.is_empty
        };
        if back {
            return (0..here).rev().find(is_used);
        }
        let mut after = here + 1..WORKSPACES;
        let is_free = |index: &usize| {
            let workspace = self.workspace(*index);
            let is_mine = self.is_free_for(*index, self.active_screen);
            workspace.is_empty && !workspace.is_shown && is_mine
        };
        (after.clone().find(is_used)).or_else(|| {
            let is_worth_it = !self.workspace(here).is_empty;
            after.find(is_free).filter(|_| is_worth_it)
        })
    }

    /// How far apart workspaces are, in px.
    fn width_of(&self, workspace: usize) -> f64 {
        self.area_around(workspace).w + WORKSPACE_GAP
    }

    /// How far fingers have pulled a workspace from where it is, or the one beside it.
    pub(super) fn slid(&self, workspace: usize) -> Vec2 {
        let slide = self.slide.as_ref().filter(|_| !self.is_overview);
        let slide = slide.filter(|slide| slide.has(workspace));
        slide.map_or(Vec2::ZERO, |slide| {
            vec2(-slide.seen_at() * self.width_of(slide.workspace), 0.0)
        })
    }

    /// Whether a cell looks in from the side, because fingers pull at the one beside it.
    pub(super) fn looks_in(&self, cell: CellId) -> bool {
        let is_beside = |slide: &Slide| {
            let side = usize::from(slide.at > 0.0);
            slide.at != 0.0 && slide.beside[side] == Some(cell.workspace)
        };
        let slide = self.slide.as_ref().filter(|_| !self.is_overview);
        slide.is_some_and(is_beside) && cell == self.view(cell.workspace)
    }

    /// Fingers pull so far towards the next workspace, or to the previous one if it is less
    /// than 0. Says whether the user is somewhere else now.
    pub fn slide(&mut self, by: f64, now: f64) -> bool {
        let index = self.active_workspace();
        if self.screens.is_empty() {
            return false;
        }
        if self.slide.as_ref().is_none_or(|s| s.workspace != index) {
            if self.slide.is_some() {
                self.stop_slide(0.0);
                self.arrange();
            }
            self.end_scroll(now);
            let mut trail = Trail::default();
            trail.push(now, Vec2::ZERO);
            self.slide = Some(Slide {
                workspace: index,
                beside: [self.neighbour(true), self.neighbour(false)],
                at: 0.0,
                trail,
            });
        }
        let is_overview = self.is_overview;
        let Some(slide) = &mut self.slide else {
            return false;
        };
        // One at a time. Whoever pulls much too far still finds the way back at once.
        let limit = 1.0 + 3.0 * GIVE;
        slide.at = (slide.at + by / SWIPE).clamp(-limit, limit);
        slide.trail.push(now, vec2(slide.at, 0.0));
        if !is_overview {
            return false;
        }
        // All cells are in view there, so what is beside them is too far away to look in.
        let side = usize::from(slide.at > 0.0);
        let to = slide.beside[side].filter(|_| slide.at.abs() >= 0.5);
        slide.at = if to.is_some() { 0.0 } else { slide.at };
        to.is_some_and(|to| {
            self.slide = None;
            self.switch_to(to);
            true
        })
    }

    /// The fingers let go. The user is where they were on their way to. Says whether that is
    /// another workspace.
    pub fn end_slide(&mut self, now: f64) -> bool {
        let Some(slide) = &self.slide else {
            return false;
        };
        let velocity = slide.trail.velocity(now).x;
        let end = slide.at + velocity * FLICK;
        // In the overview it went there at once.
        let is_enough = end.abs() >= 0.5 && !self.is_overview;
        let to = slide.beside[usize::from(end > 0.0)].filter(|_| is_enough);
        self.stop_slide(velocity);
        if let Some(to) = to {
            self.switch_to(to);
        }
        // It may be on another screen by now, or nowhere else.
        self.arrange();
        to.is_some()
    }

    /// Lets go of whatever fingers pull at, at so many workspaces per second. It is still
    /// seen where it was, but has to go on by itself. Somebody has to arrange it afterwards.
    pub(super) fn stop_slide(&mut self, velocity: f64) {
        let Some(slide) = &self.slide else { return };
        let workspace = slide.workspace;
        let (by, speed) = (self.slid(workspace), -velocity * self.width_of(workspace));
        let is_seen = |(id, window): (&WindowId, &super::Window)| {
            let is_there = !window.covered && self.is_in_sight(window.cell);
            (is_there && !self.is_dragging(*id)).then_some(*id)
        };
        let seen: Vec<_> = self.windows.iter().filter_map(is_seen).collect();
        self.slide = None;
        if by == Vec2::ZERO || self.is_overview {
            return;
        }
        for id in seen {
            let window = self.known(id);
            // Or it would not have to leave.
            window.visible = true;
            let slot = window.slot;
            if let Some(body) = self.world.body_mut(id) {
                body.shift(by);
                body.send_to(slot);
                body.set_velocity(vec2(speed, 0.0));
            }
        }
    }

    /// Fingers pull so far on the way to the overview, or back if it is less than 0.
    pub fn rise(&mut self, by: f64, now: f64) {
        if self.rise.is_none() {
            // There is nothing in front of a cell that has the screen to itself.
            if by <= 0.0 && !self.is_overview {
                return;
            }
            let at = self.far();
            if !self.is_overview {
                self.toggle_overview();
            }
            let mut trail = Trail::default();
            trail.push(now, vec2(0.0, at));
            self.rise = Some(Rise { at, trail });
        }
        if let Some(rise) = &mut self.rise {
            rise.at = (rise.at + by / RISE).clamp(0.0, 1.0);
            rise.trail.push(now, vec2(0.0, rise.at));
            self.zoom = Travel::at(rise.at);
        }
    }

    /// The fingers let go. It goes on to where it was on its way to.
    pub fn end_rise(&mut self, now: f64) {
        let Some(rise) = self.rise.take() else {
            return;
        };
        let velocity = rise.trail.velocity(now).y;
        self.zoom.release(rise.at, velocity);
        match rise.at + velocity * FLICK >= 0.5 {
            true => self.zoom.send_to(1.0),
            false => self.toggle_overview(),
        }
    }
}
