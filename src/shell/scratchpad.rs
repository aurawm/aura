//! The scratchpad: windows that wait out of sight until somebody wants them for a moment.
//!
//! It is one more workspace, above the screen, that no screen ever shows. A window from it
//! comes down in front of whatever the user looks at, and is an ordinary window that floats
//! there until it goes back.

use super::view::SCRATCHPAD;
use super::{Shell, Window, WindowId};
use crate::geom::{Rect, vec2};

/// How much of the screen a former tile takes up, across and down.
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
    fn scratchpad(&self) -> Vec<WindowId> {
        let is_free = |id: &WindowId| !self.is_dragging(*id) && belongs(&self.windows[id]);
        self.stack.iter().copied().filter(is_free).collect()
    }

    /// Brings all windows of the scratchpad, or puts them away if they are there already.
    pub fn toggle_scratchpad(&mut self) {
        if self.screens.is_empty() {
            return;
        }
        let here = self.active_cell();
        let mut out = self.scratchpad();
        out.retain(|id| self.windows[id].cell == here && !self.is_behind_fullscreen(*id));
        if out.is_empty() {
            return self.fetch();
        }
        for id in out {
            self.shelve(id);
        }
        self.arrange();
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
        self.attach(id, self.view(SCRATCHPAD), None);
    }

    /// Around the middle of a screen, but not exactly in front of another window from the
    /// scratchpad.
    fn place_in_front(&self, screen: usize) -> Rect {
        let area = self.tiling_area(screen);
        let mut place = Rect::from_center_size(area.center(), area.size() * SHARE).round();
        let others: Vec<_> = (self.scratchpad().iter())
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
        let here = self.active_cell();
        for id in self.scratchpad() {
            self.known(id).from_scratchpad = true;
            self.detach(id);
            self.attach(id, here, None);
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
