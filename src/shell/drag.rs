//! Picking up a window, carrying it around, and dropping or throwing it.
//!
//! A tile first clings to its slot, and stretches if it is soft. Pulled far enough
//! it tears free. If the user wants a preview, the layout shows live from then on
//! where it would land: the other windows make room under the cursor, or offer to
//! share their slot. Otherwise they close the gap and wait. If the cursor rests over the
//! middle of a tile, that one offers to share its slot in either case. Where it was picked up the
//! spot it was torn out of stays reserved, so changing your mind there never scrambles
//! the layout.

use super::{REACHABLE, Shell, Tabs, Trail, WindowId};
use crate::geom::{Rect, Vec2, vec2};
use crate::layout::Place;
use crate::physics::Impact;

/// How long the cursor has to stay over a spot, in seconds, before windows make
/// room there. Keeps a quick pass over many tiles from stirring them all up.
const DWELL: f64 = 0.06;
/// How long the cursor has to rest over the middle of a tile, in seconds, before that
/// takes in the one in the hand. Dropping it earlier divides the tile.
const REST: f64 = 0.5;
/// How far the cursor may stray meanwhile, in px. Nobody has a perfectly steady hand.
const STRAY: f64 = 30.0;
/// Cursor speed, in px/s, above which it is only passing through.
const PASSING_SPEED: f64 = 1300.0;
/// Speed, in px/s, of the jolt a tile gives its neighbours when it tears free.
const RECOIL: f64 = 700.0;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Target {
    pub workspace: usize,
    pub place: Place<WindowId>,
}

/// The spot a tile was torn out of.
#[derive(Debug)]
struct Hole {
    target: Target,
    /// Where the cursor was when it took hold of the tile.
    grabbed_at: Vec2,
}

/// The cursor stays over the middle of a tile.
#[derive(Debug)]
struct Rest {
    over: WindowId,
    at: Vec2,
    since: f64,
}

#[derive(Debug)]
pub(super) struct Drag {
    pub id: WindowId,
    /// The held point, relative to the window.
    uv: Vec2,
    start: Vec2,
    cursor: Vec2,
    trail: Trail,
    /// False while the window is still stuck to its slot.
    carried: bool,
    hole: Option<Hole>,
    /// Where a carried tile would land right now.
    pub target: Option<Target>,
    /// Where it would land if the cursor stays, and since when it has.
    candidate: Option<(Target, f64)>,
    rest: Option<Rest>,
}

#[cfg(test)]
impl Drag {
    /// Whether it is a tile that was torn out of the layout.
    pub fn is_out(&self) -> bool {
        self.hole.is_some()
    }
}

impl Shell {
    pub fn is_dragging(&self, id: WindowId) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.id == id)
    }

    pub fn begin_drag(&mut self, id: WindowId, cursor: Vec2, now: f64) {
        self.set_fullscreen(id, None);
        if self.drag.is_none() {
            // A tab has to be shown before it can be held.
            self.focus(id);
        }
        let (Some(window), Some(body)) = (self.windows.get(&id), self.world.body(id)) else {
            return;
        };
        if window.closing.is_some() || self.drag.is_some() {
            return;
        }
        let hold = &self.world.params().hold;
        let uv = body.upright_rect().uv_of(cursor);
        let floating = window.is_floating();
        // Only a tile has to make way for the view of where it will land.
        let mut zoom = 1.0;
        let mut slot = None;
        if !floating {
            slot = Some(window.slot);
            zoom = hold.zoom;
            if let Some(screen) = self.screens.get(self.workspaces[window.workspace].screen) {
                let limit = screen.area.size() * hold.max_screen_fraction;
                zoom = zoom
                    .min(limit.x / window.slot.w.max(1.0))
                    .min(limit.y / window.slot.h.max(1.0));
            }
        }
        self.world.grab(id, uv, cursor, slot, zoom);
        let mut trail = Trail::default();
        trail.push(now, cursor);
        self.drag = Some(Drag {
            id,
            uv,
            start: cursor,
            cursor,
            trail,
            carried: floating,
            hole: None,
            target: None,
            candidate: None,
            rest: None,
        });
    }

    pub fn drag_to(&mut self, cursor: Vec2, now: f64) {
        let tear_distance = self.world.params().hold.tear_distance;
        let Some(drag) = &mut self.drag else { return };
        drag.cursor = cursor;
        drag.trail.push(now, cursor);
        let torn = !drag.carried && (cursor - drag.start).length() > tear_distance;
        if let Some(body) = self.world.body_mut(drag.id) {
            body.drag_to(cursor);
        }
        if torn {
            self.tear_out();
        }
    }

    /// Lets go. The window flies on with whatever speed the cursor had.
    pub fn end_drag(&mut self, now: f64) {
        let Some(drag) = self.drag.take() else { return };
        let id = drag.id;
        let throw = self.world.params().throw.clone();
        let velocity = drag.trail.velocity(now);
        let thrown = drag.carried && velocity.length() >= throw.min_speed;
        if thrown && let Some(body) = self.world.body_mut(id) {
            body.set_velocity(velocity);
        }

        if let Some(hole) = drag.hole {
            let landing = match thrown {
                true => drag.cursor + velocity * throw.lead,
                false => drag.cursor,
            };
            // Nobody sees beforehand where a throw ends, or wants to share a slot in
            // passing. So it takes an offer to become a tab, for which the window has
            // to stay there for a moment.
            let offered = drag.target.and_then(|target| target.place.companion());
            let shown = offered.filter(|_| self.drop_preview);
            let tabs = (offered.filter(|_| !thrown)).map(|open| self.tabs(shown, Some(open)));
            let target = (self.target_at(landing, Some(&hole), tabs)).unwrap_or(hole.target);
            self.move_to_workspace(id, target.workspace);
            let tree = &mut self.workspaces[target.workspace].tree;
            tree.insert(id, &target.place);
        } else if let Some(rect) = self.windows[&id].floating {
            let size = rect.size();
            let dropped = Rect::from_min_size(drag.cursor - size.scale(drag.uv), size).round();
            self.put_floating(id, dropped, drag.cursor, thrown);
        }
        self.focus(id);
        // Sends the body to its slot, or back to it if it was never torn out.
        self.arrange();
    }

    fn put_floating(&mut self, id: WindowId, rect: Rect, cursor: Vec2, thrown: bool) {
        let Some(screen) = self.screen_at(cursor).map(|i| &self.screens[i]) else {
            return;
        };
        let (usable, workspace) = (screen.usable, screen.workspace);
        if thrown && let Some(body) = self.world.body_mut(id) {
            body.glide(usable);
        }
        self.move_to_workspace(id, workspace);
        let window = self.windows.get_mut(&id).expect("caller checked");
        window.slot = reachable(rect, usable);
        window.floating = Some(window.slot);
    }

    fn tear_out(&mut self) {
        let Some(drag) = &mut self.drag else { return };
        let window = &self.windows[&drag.id];
        let rect = window.slot;
        let Some(place) = self.workspaces[window.workspace].tree.remove(drag.id) else {
            return;
        };
        let target = Target {
            workspace: window.workspace,
            place,
        };
        let window = self.windows.get_mut(&drag.id).expect("checked above");
        window.tabs.clear();
        drag.carried = true;
        drag.target = Some(target.clone());
        drag.hole = Some(Hole {
            target,
            grabbed_at: drag.start,
        });

        let (id, pull) = (drag.id, drag.cursor - drag.start);
        if let Some(body) = self.world.body_mut(id) {
            body.tear();
        }
        self.world.shock(
            id,
            Impact {
                slot: rect,
                direction: pull.normalized(),
                speed: RECOIL,
            },
        );
        self.arrange();
    }

    fn tabs(&self, offered: Option<WindowId>, open: Option<WindowId>) -> Tabs<WindowId> {
        Tabs {
            height: self.border + self.tab_height,
            offered,
            home: None,
            open,
        }
    }

    /// The window that would share its slot with the one in the hand if that was dropped
    /// now.
    pub fn inviting(&self) -> Option<WindowId> {
        self.drag.as_ref()?.target.as_ref()?.place.companion()
    }

    /// The tile without tabs over whose middle the cursor has been resting for a while.
    fn rested_over(&mut self, now: f64) -> Option<WindowId> {
        let cursor = self.drag.as_ref()?.cursor;
        let screen = self.screen_at(cursor)?;
        let tree = &self.workspaces[self.screens[screen].workspace].tree;
        let area = self.tiling_area(screen);
        let over = tree.alone_at(cursor, area, self.gap, self.tabs(None, None));

        let drag = self.drag.as_mut()?;
        let is_enough = |rest: &Rest| now - rest.since >= REST;
        // Once it has been there for long enough it can move, as long as it stays over
        // the middle.
        let goes_on = drag.rest.as_ref().is_some_and(|rest| {
            Some(rest.over) == over && (is_enough(rest) || (cursor - rest.at).length() <= STRAY)
        });
        if !goes_on {
            drag.rest = over.map(|over| Rest {
                over,
                at: cursor,
                since: now,
            });
        }
        let rest = drag.rest.as_ref().filter(|rest| is_enough(rest));
        rest.map(|rest| rest.over)
    }

    /// Where a carried tile would land, if the layout is to show it.
    pub(super) fn previewed(&self) -> Option<&Target> {
        let drag = self.drag.as_ref().filter(|_| self.drop_preview)?;
        drag.target.as_ref()
    }

    /// The window that shows tabs only because the one in the hand could become
    /// one of them.
    pub(super) fn offered(&self) -> Option<WindowId> {
        self.previewed()?.place.companion()
    }

    /// Where a tile dropped at `point` would go. It divides another one, unless there
    /// are tabs it may join, which takes `tabs`.
    fn target_at(
        &self,
        point: Vec2,
        hole: Option<&Hole>,
        tabs: Option<Tabs<WindowId>>,
    ) -> Option<Target> {
        let screen = self.screen_at(point)?;
        let workspace = self.screens[screen].workspace;
        let hole = hole.filter(|hole| hole.target.workspace == workspace);
        // As close as it was when it still clung to its slot.
        let reach = self.world.params().hold.tear_distance;
        if let Some(hole) = hole.filter(|hole| (point - hole.grabbed_at).length() <= reach) {
            return Some(hole.target.clone());
        }
        let area = self.tiling_area(screen);
        let point = vec2(
            point.x.clamp(area.x, area.max().x),
            point.y.clamp(area.y, area.max().y),
        );
        let tree = &self.workspaces[workspace].tree;
        let target = |place| Some(Target { workspace, place });
        let companion = hole.and_then(|hole| hole.target.place.companion());
        let tabs = tabs.map(|tabs| Tabs {
            home: companion,
            ..tabs
        });
        if let Some(tabs) = tabs
            && let Some(place) = tree.place_among_tabs_at(point, area, self.gap, tabs)
        {
            return target(place);
        }
        let place = tree.place_at(point, area, self.gap, tabs);
        match (hole, companion, place.companion()) {
            // Back among the tabs it comes from it takes its old place.
            (Some(hole), Some(old), Some(new)) if tree.tabs(old).contains(&new) => {
                Some(hole.target.clone())
            }
            _ => target(place),
        }
    }

    /// Updates where a carried tile would land.
    pub(super) fn retarget(&mut self, now: f64) {
        let Some(drag) = &self.drag else { return };
        if !drag.carried || self.windows[&drag.id].is_floating() {
            return;
        }
        let open = self.rested_over(now);
        let tabs = self.tabs(self.offered(), open);
        let drag = self.drag.as_ref().expect("checked above");
        let target = self.target_at(drag.cursor, drag.hole.as_ref(), Some(tabs));
        let drag = self.drag.as_mut().expect("checked above");
        let passing = drag.trail.velocity(now).length() > PASSING_SPEED;
        if passing || target == drag.target {
            drag.candidate = None;
            return;
        }
        match (&drag.candidate, target) {
            (Some((candidate, since)), Some(target)) if *candidate == target => {
                if now - since >= DWELL {
                    drag.candidate = None;
                    drag.target = Some(target);
                    self.arrange();
                }
            }
            (_, target) => drag.candidate = target.map(|target| (target, now)),
        }
    }
}

/// Moves a window so far that enough of it stays on screen to grab it again.
fn reachable(rect: Rect, screen: Rect) -> Rect {
    let keep = vec2(REACHABLE.min(rect.w), REACHABLE.min(rect.h));
    let min = screen.min() - rect.size() + keep;
    let max = screen.max() - keep;
    Rect::from_min_size(
        vec2(
            rect.x.clamp(min.x, max.x.max(min.x)),
            rect.y.clamp(min.y, max.y.max(min.y)),
        ),
        rect.size(),
    )
}
