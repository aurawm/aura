//! The scratchpad: windows that wait out of sight until somebody wants them for a moment.
//!
//! It is one more workspace, above the screen, that no screen ever shows. A window from it
//! comes down in front of whatever the user looks at, and is an ordinary window that floats
//! there until it goes back.
//!
//! They come and go together, except for those that have a key of their own.

use super::view::SCRATCHPAD;
use super::{Shell, Window, WindowId};
use crate::geom::{Rect, Vec2, vec2};

/// How much of the screen a window takes up that has no size of its own, across and down.
const SHARE: f64 = 0.8;
/// How far it is from another one that has the same place, in px.
const STEP: f64 = 32.0;

/// Whether a window comes and goes with the scratchpad.
fn belongs(window: &Window) -> bool {
    window.closing.is_none() && (window.from_scratchpad || window.cell.workspace == SCRATCHPAD)
}

impl Shell {
    /// Whether a window waits in the scratchpad.
    pub fn is_stowed(&self, id: WindowId) -> bool {
        (self.windows.get(&id)).is_some_and(|window| window.cell.workspace == SCRATCHPAD)
    }

    /// Everything that belongs to the scratchpad and is not in the hand, back to front.
    fn scratchpad(&self) -> impl Iterator<Item = WindowId> {
        let is_free = |id: &WindowId| !self.is_dragging(*id) && belongs(&self.windows[id]);
        self.stack.iter().copied().filter(is_free)
    }

    /// The part of it that comes and goes together.
    fn shared_scratchpad(&self) -> Vec<WindowId> {
        let is_shared = |id: &WindowId| !self.windows[id].has_own_key;
        self.scratchpad().filter(is_shared).collect()
    }

    /// Whether a window from the scratchpad is in front of the user.
    fn is_out(&self, id: WindowId) -> bool {
        let window = &self.windows[&id];
        let is_here = window.cell == self.active_cell() && window.is_floating();
        is_here && !self.is_behind_fullscreen(id)
    }

    /// Brings all windows of the scratchpad, or puts them away if they are there already.
    pub fn toggle_scratchpad(&mut self) {
        if self.screens.is_empty() {
            return;
        }
        let mut out = self.shared_scratchpad();
        out.retain(|id| self.is_out(*id));
        if out.is_empty() {
            return self.fetch();
        }
        for id in out {
            self.shelve(id);
        }
        self.arrange();
    }

    /// Brings a window that has a key of its own, wherever it is, or puts it away if it is
    /// there already.
    pub fn toggle_own(&mut self, id: WindowId) {
        let is_there = (self.windows.get(&id)).is_some_and(|window| window.closing.is_none());
        if !is_there || self.is_dragging(id) || self.screens.is_empty() {
            return;
        }
        let was_out = self.is_out(id);
        // From there it also comes from another workspace, and a tile floats.
        if !self.is_stowed(id) {
            self.shelve(id);
        }
        self.known(id).has_own_key = true;
        if !was_out {
            self.hang_above(self.active_screen);
            self.take_out(id);
        }
        self.arrange();
    }

    /// Whether a window comes and goes by itself.
    pub fn has_own_key(&self, id: WindowId) -> bool {
        (self.windows.get(&id)).is_some_and(|window| window.has_own_key)
    }

    /// A window that has just opened belongs to the scratchpad, and has a key of its own.
    pub fn give_own_key(&mut self, id: WindowId) {
        let window = self.known(id);
        (window.from_scratchpad, window.has_own_key) = (true, true);
    }

    /// The size of a window for the scratchpad that has none of its own, without its border.
    pub fn size_in_front(&self, workspace: usize) -> Option<Vec2> {
        let area = self.area_of(workspace)?;
        let size = Rect::from_min_size(area.min(), area.size() * SHARE).inset(self.border);
        Some(size.round().size())
    }

    /// Puts a window into the scratchpad. A tile floats from then on.
    pub fn stow(&mut self, id: WindowId) {
        let is_there = (self.windows.get(&id)).is_some_and(|window| window.closing.is_none());
        let is_free = is_there && !self.is_dragging(id) && !self.is_stowed(id);
        if !is_free || self.screens.is_empty() {
            return;
        }
        let floating = self.windows[&id].floating;
        let was_focused = self.focused() == Some(id);
        self.shelve(id);
        self.arrange();
        // The next one is what was behind it.
        let behind = floating.filter(|_| was_focused);
        if let Some(next) = behind.and_then(|rect| self.window_at(rect.center())) {
            self.hover(next);
        }
    }

    fn shelve(&mut self, id: WindowId) {
        let window = &self.windows[&id];
        let screen = self.workspaces[window.cell.workspace].screen;
        let floating = match (window.floating, window.floated) {
            (None, None) => Some(self.place_in_front(screen)),
            (None, Some(_)) => self.place_to_float(id),
            (floating, _) => floating,
        };
        self.hang_above(screen);
        self.leave(id);
        let window = self.known(id);
        window.floating = floating;
        window.from_scratchpad = true;
        window.has_own_key = false;
        window.sticky = false;
        self.attach(id, self.view(SCRATCHPAD), None);
    }

    /// Puts one of its windows in front of what the user looks at.
    fn take_out(&mut self, id: WindowId) {
        self.known(id).from_scratchpad = true;
        self.detach(id);
        self.attach(id, self.active_cell(), None);
    }

    /// Around the middle of a screen, but not exactly in front of another window from the
    /// scratchpad.
    fn place_in_front(&self, screen: usize) -> Rect {
        let area = self.tiling_area(screen);
        let mut place = Rect::from_center_size(area.center(), area.size() * SHARE).round();
        let others: Vec<_> = (self.shared_scratchpad().iter())
            .filter_map(|id| self.windows[id].floating)
            .collect();
        while others.iter().any(|other| other.min() == place.min()) {
            place = place.translated(vec2(STEP, STEP));
        }
        place.moved_inside(area)
    }

    /// Brings all windows of the scratchpad in front of what the user looks at.
    pub(super) fn fetch(&mut self) {
        self.hang_above(self.active_screen);
        for id in self.shared_scratchpad() {
            self.take_out(id);
        }
        self.arrange();
    }

    /// Windows come and go by the upper edge of the screen that somebody uses.
    fn hang_above(&mut self, screen: usize) {
        if self.workspaces[SCRATCHPAD].screen == screen {
            return;
        }
        let from = self.area_around(SCRATCHPAD);
        self.workspaces[SCRATCHPAD].screen = screen;
        self.take_over_floating(SCRATCHPAD, from);
        self.arrange();
    }
}
