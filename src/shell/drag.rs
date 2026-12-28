//! Picking up a window, carrying it around, and dropping or throwing it.
//!
//! A tile first clings to its slot, and stretches if it is soft. Pulled far enough
//! it tears free. If the user wants a preview, the layout shows live from then on
//! where it would land: the other windows make room under the cursor, or offer to
//! share their slot. Otherwise they close the gap and wait. If the cursor rests over the
//! middle of a tile, that one offers to share its slot in either case. Where it was picked up the
//! spot it was torn out of stays reserved, so changing your mind there never scrambles
//! the layout.

use super::{Body, Camera, CellId, Shell, Tabs, Trail, WindowId};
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
    pub cell: CellId,
    pub place: Place<WindowId>,
}

/// The spot a tile was torn out of.
#[derive(Debug)]
struct Hole {
    target: Target,
    /// Where in its cell the cursor was when it took hold of the tile. A window that opened
    /// in the hand never had a place that it could go back to.
    grabbed_at: Option<Vec2>,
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
    /// The same in the cell it was picked up in.
    grabbed_at: Vec2,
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
    /// Other windows of the program that has put it into the hand. It may want to go back
    /// among the tabs that one of them draws.
    kin: Vec<WindowId>,
    /// Where the cursor has stayed, more or less, and since when.
    still: (Vec2, f64),
}

impl Drag {
    pub fn cursor(&self) -> Vec2 {
        self.cursor
    }

    /// Whether it is a tile that was torn out of the layout.
    #[cfg(test)]
    pub fn is_out(&self) -> bool {
        self.hole.is_some()
    }
}

impl Shell {
    pub fn is_dragging(&self, id: WindowId) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.id == id)
    }

    pub fn begin_drag(&mut self, id: WindowId, cursor: Vec2, now: f64) {
        if self.drag.is_some() || !self.is_at_hand(id) {
            return;
        }
        self.set_fullscreen(id, None);
        // A tab has to be shown before it can be held.
        self.focus(id);
        let Some(before) = self.windows.get(&id).map(|_| self.camera_of(id)) else {
            return;
        };
        let grabbed_at = self.locate(cursor).map_or(cursor, |(_, _, point)| point);
        // From now on it is where the hand is, and not where that is in the workspace.
        let to_hand = cursor - before.find(cursor);
        if let Some(body) = self.world.body_mut(id).filter(|_| to_hand != Vec2::ZERO) {
            body.shift(to_hand);
        }
        let (Some(window), Some(body)) = (self.windows.get(&id), self.world.body(id)) else {
            return;
        };
        let hold = &self.world.params().hold;
        let uv = body.upright_rect().uv_of(cursor);
        let floating = window.is_floating();
        // Only a tile has to make way for the view of where it will land.
        let mut zoom = 1.0;
        let mut slot = None;
        if !floating {
            slot = Some(window.slot.translated(to_hand));
            zoom = hold.zoom;
            let screen = self.workspaces[window.cell.workspace].screen;
            if let Some(screen) = self.screens.get(screen) {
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
            grabbed_at,
            cursor,
            trail,
            carried: floating,
            hole: None,
            target: None,
            candidate: None,
            rest: None,
            kin: Vec::new(),
            still: (cursor, now),
        });
    }

    /// Opens a window in the hand, as if it had just been torn out of a slot. `size` includes
    /// the border, and the cursor is at `held_at` from its top left corner.
    pub fn open_in_hand(
        &mut self,
        cell: CellId,
        size: Vec2,
        floats: bool,
        held_at: Vec2,
        cursor: Vec2,
        now: f64,
    ) -> WindowId {
        let slot = Rect::from_min_size(cursor - held_at, size);
        let floating = floats.then(|| slot.translated(-self.offset(cell)).round());
        let id = self.add(cell, floating, slot);
        let mut body = Body::new(slot, 1.0);
        body.teleport(slot);
        self.world.insert(id, body);
        self.begin_drag(id, cursor, now);
        // If the hand is full, or somewhere else, it opens like any other window.
        let is_in_hand = self.is_dragging(id);
        let screen = self.workspaces[cell.workspace].screen;
        let usable = self.screens.get(screen).map_or(self.dark, |s| s.usable);
        if let Some(rect) = floating {
            if !is_in_hand {
                self.known(id).floating = Some(rect.moved_inside(usable));
                self.arrange();
            }
            return id;
        }
        let place = self.place_for_new(cell, usable.inset(self.margin));
        let Some(drag) = self.drag.as_mut().filter(|_| is_in_hand) else {
            let cell = &mut self.cells[cell];
            cell.tree.insert(id, &place);
            cell.fullscreen = None;
            self.arrange();
            return id;
        };
        drag.carried = true;
        drag.hole = Some(Hole {
            target: Target { cell, place },
            grabbed_at: None,
        });
        if let Some(body) = self.world.body_mut(id) {
            body.tear();
        }
        id
    }

    /// Says which windows may take in the one in the hand themselves.
    pub fn set_kin(&mut self, kin: Vec<WindowId>) {
        if let Some(drag) = &mut self.drag {
            drag.kin = kin;
        }
    }

    pub fn drag_to(&mut self, cursor: Vec2, now: f64) {
        let tear_distance = self.world.params().hold.tear_distance;
        let Some(drag) = &mut self.drag else { return };
        drag.cursor = cursor;
        drag.trail.push(now, cursor);
        // In the overview, whoever wants to show a window clicks it.
        let is_enough = (cursor - drag.start).length() > tear_distance || self.is_overview;
        let torn = !drag.carried && is_enough;
        if let Some(body) = self.world.body_mut(drag.id) {
            body.drag_to(cursor);
        }
        if torn {
            self.tear_out();
        }
    }

    /// Lets go. The window flies on with whatever speed the cursor had.
    pub fn end_drag(&mut self, now: f64) {
        let Some(id) = self.carried() else { return };
        let in_hand = self.camera_of(id);
        let Some(drag) = self.drag.take() else { return };
        let throw = self.world.params().throw.clone();
        let velocity = drag.trail.velocity(now);
        let thrown = drag.carried && velocity.length() >= throw.min_speed;
        if let Some(body) = self.world.body_mut(id) {
            if thrown {
                body.set_velocity(velocity.unscale(in_hand.zoom));
            } else if !in_hand.is_life_size() {
                // The same speed is a longer way where everything is smaller.
                body.set_velocity(body.velocity().unscale(in_hand.zoom));
            }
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
            self.move_to_cell(id, target.cell);
            self.cells[target.cell].tree.insert(id, &target.place);
            self.keep_in_place(id, in_hand);
        } else if let Some(rect) = self.windows[&id].floating {
            self.put_floating(id, rect.size(), &drag, in_hand, thrown);
        } else {
            self.keep_in_place(id, in_hand);
        }
        self.focus(id);
        // Sends the body to its slot, or back to it if it was never torn out.
        self.arrange();
    }

    fn put_floating(&mut self, id: WindowId, size: Vec2, drag: &Drag, hand: Camera, thrown: bool) {
        let Some((screen, cell, point)) = self.locate(drag.cursor) else {
            return;
        };
        let rect = Rect::from_min_size(point - size.scale(drag.uv), size).round();
        let offset = self.offset(cell);
        let usable = self.screens[screen].usable.translated(offset);
        self.move_to_cell(id, cell);
        self.keep_in_place(id, hand);
        if thrown && let Some(body) = self.world.body_mut(id) {
            body.glide(usable);
        }
        self.known(id).slot = self.float(id, rect).translated(offset);
    }

    /// Tears out the window in the hand if it still clings to a slot in this workspace.
    pub(super) fn pull_out(&mut self, workspace: usize) {
        let clings =
            |drag: &Drag| !drag.carried && self.windows[&drag.id].cell.workspace == workspace;
        if self.drag.as_ref().is_some_and(clings) {
            self.tear_out();
        }
    }

    fn tear_out(&mut self) {
        let Some(drag) = &mut self.drag else { return };
        let Some(window) = self.windows.get_mut(&drag.id) else {
            return;
        };
        let Some(place) = self.cells[window.cell].tree.remove(drag.id) else {
            return;
        };
        window.tabs.clear();
        let slot = window.slot;
        let target = Target {
            cell: window.cell,
            place,
        };
        drag.carried = true;
        drag.target = Some(target.clone());
        drag.hole = Some(Hole {
            target,
            grabbed_at: Some(drag.grabbed_at),
        });

        let (id, pull) = (drag.id, drag.cursor - drag.start);
        if let Some(body) = self.world.body_mut(id) {
            body.tear();
        }
        self.world.shock(
            id,
            Impact {
                slot,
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
        let (screen, cell, point) = self.locate(cursor)?;
        let (tree, area) = (&self.cells[cell].tree, self.tiling_area(screen));
        let over = tree.alone_at(point, area, self.gap, self.tabs(None, None));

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
        let (screen, cell, point) = self.locate(point)?;
        let hole = hole.filter(|hole| hole.target.cell == cell);
        // As close as it was when it still clung to its slot.
        let reach = self.world.params().hold.tear_distance;
        let is_near = |at: Vec2| (point - at).length() <= reach;
        if let Some(hole) = hole.filter(|hole| hole.grabbed_at.is_some_and(is_near)) {
            return Some(hole.target.clone());
        }
        let area = self.tiling_area(screen);
        let point = vec2(
            point.x.clamp(area.x, area.max().x),
            point.y.clamp(area.y, area.max().y),
        );
        let tree = &self.cells[cell].tree;
        let target = |place| Some(Target { cell, place });
        let old = hole.filter(|hole| hole.grabbed_at.is_some());
        let companion = old.and_then(|hole| hole.target.place.companion());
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
        let over = self.window_at(drag.cursor);
        let drag = self.drag.as_mut().expect("checked above");
        let passing = drag.trail.velocity(now).length() > PASSING_SPEED;
        if (drag.cursor - drag.still.0).length() > STRAY {
            drag.still = (drag.cursor, now);
        }
        // The tabs of a program must not move away from somebody who wants to put one back.
        let is_home = over.is_some_and(|id| drag.kin.contains(&id));
        let waits = is_home && now - drag.still.1 < REST;
        if passing || waits || target == drag.target {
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
