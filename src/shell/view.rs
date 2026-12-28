//! Workspaces are larger than the screen: three screens wide and three high. Each of
//! these nine cells is tiled for itself, and the screen looks at one of them.
//!
//! Slots and bodies are where they are while the workspace shows the cell it looks at, so
//! the neighbours of that are beside the screen. When it looks at another cell, all of
//! them are told their new places at once, and clicks and keys go by that. What takes
//! time is the [`Camera`], which turns those places into what can be seen: it travels to
//! the cell, or follows the fingers, and in the overview it steps back until it has all
//! nine in view.

use std::cmp::Ordering;
use std::ops::{Index, IndexMut};

use super::{Cell, LANDING_SPOT, Shell, Trail, Window, WindowId};
use crate::config::WORKSPACES;
use crate::geom::{Rect, Vec2, vec2};
use crate::layout::Side;
use crate::physics::{MAX_SPEED, Travel};

/// The workspace after the last one, which no screen shows. Only its middle cell is used.
pub(super) const SCRATCHPAD: usize = WORKSPACES;

/// How many cells there are in a row of a workspace, and how many rows.
pub const GRID: usize = 3;
/// All cells of a workspace.
pub const CELLS: usize = GRID * GRID;
/// Space between neighbouring cells, and around all of them in the overview, in px of a
/// cell that has the screen to itself.
const CELL_GAP: f64 = 24.0;
/// Space between neighbouring workspaces, in px.
pub(super) const WORKSPACE_GAP: f64 = 80.0;
/// How far the shadow of a window reaches beyond it, in px.
const SHADOW: f64 = 40.0;
/// How far fingers have to scroll for one screen to the side, in what a touchpad calls px.
/// Following them exactly would take the whole touchpad for less than that.
pub(super) const SWIPE: f64 = 400.0;
/// Where a flick ends: this many seconds after the fingers have left, had it gone on.
pub(super) const FLICK: f64 = 0.25;
/// How far one can pull a workspace beyond its last cell, in cells.
pub(super) const GIVE: f64 = 0.12;

/// One of the cells of a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellId {
    pub workspace: usize,
    row: usize,
    column: usize,
}

impl CellId {
    /// The one that a workspace shows first. From there one can go to all sides.
    pub fn middle_of(workspace: usize) -> Self {
        Self {
            workspace,
            row: GRID / 2,
            column: GRID / 2,
        }
    }

    /// The column and the row, counted from 1.
    pub fn position(self) -> [usize; 2] {
        [self.column + 1, self.row + 1]
    }

    /// Those of the scratchpad included.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..=SCRATCHPAD).flat_map(Self::of)
    }

    /// The cells of a workspace, row by row.
    pub fn of(workspace: usize) -> impl Iterator<Item = Self> {
        (0..CELLS).map(move |index| Self {
            workspace,
            row: index / GRID,
            column: index % GRID,
        })
    }

    pub fn beside(self, side: Side) -> Option<Self> {
        let (mut row, mut column) = (Some(self.row), Some(self.column));
        match side {
            Side::Left => column = self.column.checked_sub(1),
            Side::Right => column = Some(self.column + 1),
            Side::Top => row = self.row.checked_sub(1),
            Side::Bottom => row = Some(self.row + 1),
        }
        let is_inside = |index: &usize| *index < GRID;
        Some(Self {
            row: row.filter(is_inside)?,
            column: column.filter(is_inside)?,
            ..self
        })
    }

    /// Where it is in the workspace, in cells.
    pub(super) fn place(self) -> Vec2 {
        vec2(self.column as f64, self.row as f64)
    }

    /// The cell of a workspace that is closest to a place in it.
    fn closest(workspace: usize, place: Vec2) -> Self {
        let index = |place: f64| place.round().clamp(0.0, (GRID - 1) as f64) as usize;
        Self {
            workspace,
            row: index(place.y),
            column: index(place.x),
        }
    }

    fn index(self) -> usize {
        (self.workspace * GRID + self.row) * GRID + self.column
    }
}

/// What is in each cell of all workspaces.
#[derive(Debug)]
pub(super) struct Cells(Vec<Cell>);

impl Cells {
    pub fn new() -> Self {
        Self(CellId::all().map(|_| Cell::default()).collect())
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Cell> {
        self.0.iter_mut()
    }
}

impl Index<CellId> for Cells {
    type Output = Cell;
    fn index(&self, id: CellId) -> &Cell {
        &self.0[id.index()]
    }
}

impl IndexMut<CellId> for Cells {
    fn index_mut(&mut self, id: CellId) -> &mut Cell {
        &mut self.0[id.index()]
    }
}

/// How the places of windows turn into what can be seen of them on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Across and down, which are not quite the same in the overview.
    pub zoom: Vec2,
    shift: Vec2,
}

impl Camera {
    /// Everything can be seen where it is.
    pub const PLAIN: Self = Self {
        zoom: vec2(1.0, 1.0),
        shift: Vec2::ZERO,
    };

    /// Shows everything smaller, or larger, around a point that stays where it is.
    fn around(point: Vec2, zoom: Vec2) -> Self {
        Self {
            zoom,
            shift: point - point.scale(zoom),
        }
    }

    pub fn is_plain(&self) -> bool {
        *self == Self::PLAIN
    }

    /// Whether everything is as large as it is, wherever that can be seen.
    pub fn is_life_size(&self) -> bool {
        self.zoom == Self::PLAIN.zoom
    }

    /// Where a point can be seen.
    pub fn show(&self, point: Vec2) -> Vec2 {
        point.scale(self.zoom) + self.shift
    }

    /// What can be seen at a point.
    pub fn find(&self, point: Vec2) -> Vec2 {
        (point - self.shift).unscale(self.zoom)
    }

    pub fn show_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_size(self.show(rect.min()), rect.size().scale(self.zoom))
    }

    fn find_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_size(self.find(rect.min()), rect.size().unscale(self.zoom))
    }
}

/// Fingers that have hold of a workspace.
#[derive(Debug)]
pub(super) struct Scroll {
    workspace: usize,
    /// Where they have pulled it to, in cells.
    at: Vec2,
    trail: Trail,
}

/// Where a workspace is that fingers have pulled to `at`: it resists beyond its last cell.
fn resisted(at: Vec2) -> Vec2 {
    let resist = |at: f64| {
        let inside = at.clamp(0.0, (GRID - 1) as f64);
        inside + GIVE * ((at - inside) / (2.0 * GIVE)).tanh()
    };
    vec2(resist(at.x), resist(at.y))
}

impl Shell {
    // --- what is where -----------------------------------------------------

    /// The cell that a workspace shows, or will when it is on screen.
    pub fn view(&self, workspace: usize) -> CellId {
        self.workspaces[workspace].view
    }

    /// The cell the user is looking at, on the screen they are using.
    pub fn active_cell(&self) -> CellId {
        self.view(self.active_workspace())
    }

    pub(super) fn is_shown(&self, workspace: usize) -> bool {
        self.screens.iter().any(|s| s.workspace == workspace)
    }

    /// Whether one can point at what is in a cell.
    pub(super) fn is_in_reach(&self, cell: CellId) -> bool {
        self.is_shown(cell.workspace) && (self.is_overview || cell == self.view(cell.workspace))
    }

    /// Whether some of a cell may be seen right now, even if it is only passing by.
    pub(super) fn is_in_sight(&self, cell: CellId) -> bool {
        let way = cell.place() - self.looks_at(cell.workspace);
        let is_near = way.x.abs() < 1.0 && way.y.abs() < 1.0;
        let is_shown = self.is_shown(cell.workspace) && (self.zoom.value() > 0.0 || is_near);
        is_shown || self.looks_in(cell)
    }

    /// Whether some of a window may be seen right now, if it is not a tab behind another
    /// one. That includes one that has just left.
    pub fn is_around(&self, id: WindowId) -> bool {
        let is_near = |window: &Window| {
            window.leaving
                || window.sticky && self.is_shown(window.cell.workspace)
                || self.is_in_sight(window.cell)
        };
        self.windows.get(&id).is_some_and(is_near)
    }

    /// Where a window belongs, border included, once its cell is shown.
    pub fn place_in_cell(&self, id: WindowId) -> Rect {
        let window = &self.windows[&id];
        window.slot.translated(-self.offset(window.cell))
    }

    /// How far a cell is from the screen that its workspace is on or was on last.
    pub(super) fn offset(&self, cell: CellId) -> Vec2 {
        let workspace = &self.workspaces[cell.workspace];
        if cell.workspace == SCRATCHPAD {
            // In the overview it has to be above all cells.
            let rows = if self.is_overview { GRID as f64 } else { 1.0 };
            let height = self.area_around(cell.workspace).h + WORKSPACE_GAP;
            return vec2(0.0, -rows * height);
        }
        let mut way = cell.place() - workspace.view.place();
        // Hidden workspaces wait next to the screen, in order.
        let shown = self.screens.get(workspace.screen).map(|s| s.workspace);
        let side = shown.map_or(Ordering::Equal, |shown| cell.workspace.cmp(&shown));
        let beside = self.area_around(cell.workspace).w + WORKSPACE_GAP;
        // In the overview they have a longer way to go, or some would still be seen.
        let all = GRID as f64;
        let (cells, further) = match (side, self.is_overview) {
            (Ordering::Equal, _) => (way.x, 0.0),
            (Ordering::Less, true) => (way.x - all, -beside),
            (Ordering::Greater, true) => (way.x + all, beside),
            // One that was only passing by must not go to where the screen is.
            (Ordering::Less, false) => (way.x.min(0.0), -beside),
            (Ordering::Greater, false) => (way.x.max(0.0), beside),
        };
        way.x = cells;
        way.scale(self.pitch(cell.workspace)) + vec2(further, 0.0)
    }

    /// From one cell of a workspace to the next. What a bar takes up counts as space between
    /// them, which is the same across and down.
    pub(super) fn pitch(&self, workspace: usize) -> Vec2 {
        let screen = self.screens.get(self.workspaces[workspace].screen);
        let (area, usable) = screen.map_or((self.dark, self.dark), |s| (s.area, s.usable));
        let taken = area.size() - usable.size();
        let gap = CELL_GAP.max(taken.x).max(taken.y);
        usable.size() + vec2(gap, gap)
    }

    /// The area that a window covers if it has the whole screen to itself.
    pub fn whole_screen(&self, id: WindowId) -> Option<Rect> {
        let cell = self.windows.get(&id)?.cell;
        let area = self.area_around(cell.workspace);
        // One that leaves gets its border back on the way.
        let offset = match self.is_shown(cell.workspace) {
            true => self.offset(cell),
            false => Vec2::ZERO,
        };
        Some(area.translated(offset))
    }

    /// The screen at `point`, or the closest one, the cell that is shown there, and which
    /// point that is if the cell has the screen to itself.
    pub(super) fn locate(&self, point: Vec2) -> Option<(usize, CellId, Vec2)> {
        let screen = self.screen_at(point)?;
        let (area, workspace) = (self.screens[screen].area, self.screens[screen].workspace);
        let mut cell = self.view(workspace);
        let found = self.lies_at(workspace).find(point);
        if self.is_overview {
            let (way, pitch) = (found - area.center(), self.pitch(workspace));
            let place = cell.place() + way.unscale(pitch);
            cell = CellId::closest(workspace, place);
        }
        Some((screen, cell, found - self.offset(cell)))
    }

    // --- the camera --------------------------------------------------------

    /// What a workspace looks at right now, in cells.
    fn looks_at(&self, workspace: usize) -> Vec2 {
        let [x, y] = self.workspaces[workspace].look.map(|look| look.value());
        vec2(x, y)
    }

    /// How a workspace can be seen right now.
    pub fn camera(&self, workspace: usize) -> Camera {
        let camera = self.camera_at(workspace, self.looks_at(workspace), self.zoom.value());
        Camera {
            shift: camera.shift + self.slid(workspace),
            ..camera
        }
    }

    /// How a workspace will be seen when everything has come to rest. That is what the
    /// pointer goes by.
    pub(super) fn lies_at(&self, workspace: usize) -> Camera {
        let place = self.view(workspace).place();
        self.camera_at(workspace, place, f64::from(u8::from(self.is_overview)))
    }

    /// `far` is 0 for a single cell and 1 for all of them.
    pub(super) fn camera_at(&self, workspace: usize, looks_at: Vec2, far: f64) -> Camera {
        let Some(screen) = self.screens.get(self.workspaces[workspace].screen) else {
            return Camera::PLAIN;
        };
        let pitch = self.pitch(workspace);
        // From here on everything is relative to the first cell, in px.
        let view = self.view(workspace).place().scale(pitch);
        let looks_at = looks_at.scale(pitch);
        if far == 0.0 {
            return Camera {
                zoom: Camera::PLAIN.zoom,
                shift: view - looks_at,
            };
        }
        let (corner, usable) = (screen.area.min(), screen.usable.size());
        // There is as much space around the cells as between them. They would have to have
        // another shape than the screen to fill it then, so they get a little wider, or
        // higher, which is less than anybody can see.
        let all = pitch * GRID as f64 + (pitch - usable);
        let fits = usable.unscale(all);
        let least = vec2(fits.x.max(0.01), fits.y.max(0.01));
        let middle = screen.usable.center() - corner;
        let middle_of_all = middle + pitch * ((GRID - 1) as f64 * 0.5);
        // One point can be seen in the same place all the way, so the cell grows out of
        // where it is in the overview.
        let still =
            (middle + looks_at - middle_of_all.scale(least)).unscale(Camera::PLAIN.zoom - least);
        let zoom = vec2(least.x.powf(far), least.y.powf(far));
        Camera {
            zoom,
            shift: corner + still - looks_at - (corner + still - view).scale(zoom),
        }
    }

    /// How a window can be seen. One in the hand stays there, whatever happens to its
    /// workspace, and only gets smaller with it.
    pub fn camera_of(&self, id: WindowId) -> Camera {
        if let Some(drag) = self.drag.as_ref().filter(|drag| drag.id == id) {
            return self.camera_in_hand(drag.cursor());
        }
        if let Some(window) = self.windows.get(&id).filter(|window| window.sticky)
            && !self.is_fullscreen(id)
        {
            return self.sticky_camera(window.cell.workspace);
        }
        let cell = match id {
            LANDING_SPOT => self.previewed().map(|target| target.cell),
            _ => self.windows.get(&id).map(|window| window.cell),
        };
        cell.map_or(Camera::PLAIN, |cell| self.camera(cell.workspace))
    }

    pub(super) fn camera_in_hand(&self, cursor: Vec2) -> Camera {
        let screen = self.screen_at(cursor).map(|index| &self.screens[index]);
        let camera = screen.map_or(Camera::PLAIN, |screen| self.camera(screen.workspace));
        Camera::around(cursor, camera.zoom)
    }

    /// Has a window go on from where it was seen through another camera.
    pub(super) fn keep_in_place(&mut self, id: WindowId, before: Camera) {
        let now = self.camera_of(id);
        if let Some(body) = self.world.body_mut(id).filter(|_| now != before) {
            let center = body.center();
            body.shift(now.find(before.show(center)) - center);
        }
    }

    /// The part of the space around a workspace that can be seen, with a little around it
    /// for shadows.
    pub(super) fn in_view(&self, workspace: usize) -> Rect {
        let area = self.area_around(workspace);
        self.camera(workspace).find_rect(area).inset(-SHADOW)
    }

    /// How far away everything is, from 0 for a single cell to 1 in the overview.
    pub fn far(&self) -> f64 {
        self.zoom.value().clamp(0.0, 1.0)
    }

    /// Where the cells of a screen can be seen in the overview, and whether to mark it: a
    /// window in the hand would go there, or the user, and no window in it says so.
    pub fn cells_seen(&self, screen: usize) -> Option<[(Rect, bool); CELLS]> {
        let screen = self.screens.get(screen).filter(|_| self.far() > 0.0)?;
        let camera = self.camera(screen.workspace);
        let carried = self.drag.as_ref().filter(|_| self.is_overview);
        let chosen = match carried.and_then(|drag| self.locate(drag.cursor())) {
            Some((_, cell, _)) => cell,
            None => self.view(screen.workspace),
        };
        let is_marked = carried.is_some() || self.cells[chosen].focus.is_empty();
        let mut cells = [(Rect::default(), false); CELLS];
        for (seen, cell) in cells.iter_mut().zip(CellId::of(screen.workspace)) {
            let place = screen.usable.translated(self.offset(cell));
            *seen = (camera.show_rect(place), is_marked && cell == chosen);
        }
        Some(cells)
    }

    // --- looking around ----------------------------------------------------

    /// Shows another cell of a workspace.
    pub fn look_at(&mut self, cell: CellId) {
        let index = cell.workspace;
        self.scroll.take_if(|scroll| scroll.workspace == index);
        self.turn_to(cell);
        let is_shown = self.is_shown(index);
        let place = cell.place();
        for (look, to) in (self.workspaces[index].look.iter_mut()).zip([place.x, place.y]) {
            // Nobody sees it move, so it is there already when they do.
            match is_shown && self.zoom.value() < 1.0 {
                true => look.send_to(to),
                false => *look = Travel::at(to),
            }
        }
    }

    /// Has everything in a workspace belong where it is when that shows another cell. What
    /// can be seen stays the same for now.
    fn turn_to(&mut self, cell: CellId) {
        let index = cell.workspace;
        let last = self.workspaces[index].view;
        if last == cell {
            return;
        }
        let is_shown = self.is_shown(index);
        if is_shown {
            // A window that is held on to comes along.
            self.pull_out(index);
        }
        self.workspaces[index].view = cell;
        if is_shown {
            let way = (last.place() - cell.place()).scale(self.pitch(index));
            let ids = |(id, window): (&WindowId, &Window)| {
                (window.cell.workspace == index && !window.sticky).then_some(*id)
            };
            let mut ids: Vec<_> = self.windows.iter().filter_map(ids).collect();
            for id in &ids {
                let window = self.known(*id);
                window.slot = window.slot.translated(way);
            }
            if (self.previewed()).is_some_and(|target| target.cell.workspace == index) {
                ids.push(LANDING_SPOT);
            }
            for id in ids {
                let is_held = self.is_dragging(id);
                if let Some(body) = self.world.body_mut(id).filter(|_| !is_held) {
                    body.shift(way);
                }
            }
        }
        self.arrange();
    }

    /// Lets `dt` seconds pass for whatever is on its way to a cell or to the overview.
    pub(super) fn look_on(&mut self, dt: f64) {
        let params = self.world.params();
        for index in 0..WORKSPACES {
            let pitch = self.pitch(index);
            let [x, y] = &mut self.workspaces[index].look;
            x.advance(dt, MAX_SPEED / pitch.x, params);
            y.advance(dt, MAX_SPEED / pitch.y, params);
        }
        self.zoom.advance(dt, f64::INFINITY, params);
    }

    /// Shows the next cell on a side. Says whether there is one.
    pub fn look_side(&mut self, side: Side) -> bool {
        let next = self.active_cell().beside(side);
        if let Some(next) = next {
            self.look_at(next);
        }
        next.is_some()
    }

    /// Fingers that scroll by so much pull at the workspace the user is looking at. It
    /// belongs to whatever cell is closest, but stays in between.
    pub fn scroll(&mut self, by: Vec2, now: f64) {
        let index = self.active_workspace();
        if self.screens.is_empty() {
            return;
        }
        if self.scroll.as_ref().is_none_or(|s| s.workspace != index) {
            self.end_scroll(now);
            let mut trail = Trail::default();
            let at = self.looks_at(index);
            trail.push(now, at);
            self.scroll = Some(Scroll {
                workspace: index,
                at,
                trail,
            });
        }
        let pitch = self.pitch(index);
        let Some(scroll) = &mut self.scroll else {
            return;
        };
        // Whoever pulls much too far still finds the way back at once.
        let limit = |at: f64| at.clamp(-3.0 * GIVE, (GRID - 1) as f64 + 3.0 * GIVE);
        // The same for both directions, so that it goes where they go.
        let by = by * (pitch.x / SWIPE);
        let at = scroll.at + vec2(by.x / pitch.x, by.y / pitch.y);
        scroll.at = vec2(limit(at.x), limit(at.y));
        scroll.trail.push(now, scroll.at);
        let at = scroll.at;
        self.turn_to(CellId::closest(index, at));
        let seen = resisted(at);
        for (look, at) in (self.workspaces[index].look.iter_mut()).zip([seen.x, seen.y]) {
            *look = Travel::at(at);
        }
    }

    /// The fingers let go. The workspace goes on to the cell that is closest, or to the next
    /// one if it was on its way there.
    pub fn end_scroll(&mut self, now: f64) {
        let Some(scroll) = self.scroll.take() else {
            return;
        };
        let index = scroll.workspace;
        let velocity = scroll.trail.velocity(now);
        let closest = self.view(index).place();
        let one_on = |to: f64, from: f64| to.clamp(from - 1.0, from + 1.0);
        let end = scroll.at + velocity * FLICK;
        let end = vec2(one_on(end.x, closest.x), one_on(end.y, closest.y));
        let seen = self.looks_at(index);
        let look = &mut self.workspaces[index].look;
        look[0].release(seen.x, velocity.x);
        look[1].release(seen.y, velocity.y);
        self.look_at(CellId::closest(index, end));
    }

    pub fn is_overview(&self) -> bool {
        self.is_overview
    }

    /// Steps back until all cells can be seen, or goes back to one of them.
    pub fn toggle_overview(&mut self) {
        self.scroll = None;
        self.rise = None;
        self.stop_slide(0.0);
        self.end_resize();
        self.is_overview = !self.is_overview;
        self.zoom.send_to(f64::from(u8::from(self.is_overview)));
        // Fingers may have left them anywhere.
        for index in 0..WORKSPACES {
            self.look_at(self.view(index));
        }
        self.arrange();
    }

    /// Somebody points at something in the overview. What is there will have the screen to
    /// itself.
    pub fn point_out(&mut self, point: Vec2) {
        if let Some((_, cell, _)) = self.locate(point).filter(|_| self.is_overview) {
            self.look_at(cell);
        }
    }
}
