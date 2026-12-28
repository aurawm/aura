//! Windows that stay where they are on the screen, whatever that shows: a small video, for
//! example.
//!
//! Such a window is an ordinary one that floats. It belongs to the cell that its screen
//! shows, and moves on to the next one as soon as that changes, so that everything else
//! about it is as usual. Only one that is fullscreen stays behind, because it is what the
//! user looks at in that cell.

use super::view::SCRATCHPAD;
use super::{Camera, CellId, Shell, Window, WindowId};

impl Shell {
    /// Whether a window goes along with the user.
    pub fn is_sticky(&self, id: WindowId) -> bool {
        (self.windows.get(&id)).is_some_and(|window| window.sticky)
    }

    /// Has a window stay in view, or not any more. A tile floats from then on.
    pub fn toggle_sticky(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id).filter(|w| w.closing.is_none()) else {
            return;
        };
        if window.sticky {
            // It belongs to what the user looks at now.
            let before = self.camera_of(id);
            self.known(id).sticky = false;
            return self.keep_in_place(id, before);
        }
        if window.cell.workspace == SCRATCHPAD || self.is_dragging(id) || self.screens.is_empty() {
            return;
        }
        if !window.is_floating() {
            self.toggle_floating(id);
        }
        self.make_sticky(id);
        self.arrange();
    }

    /// The same for a window that has just opened, and floats.
    pub fn make_sticky(&mut self, id: WindowId) {
        let before = self.camera_of(id);
        let window = self.known(id);
        window.sticky = window.is_floating();
        // It is no longer one that comes and goes.
        (window.from_scratchpad, window.has_own_key) = (false, false);
        self.keep_in_place(id, before);
    }

    /// Where a sticky window should be by now, if it is not there.
    fn next_cell(&self, id: WindowId, window: &Window) -> Option<CellId> {
        let is_free = window.sticky && window.closing.is_none();
        if !is_free || self.is_dragging(id) || self.is_fullscreen(id) {
            return None;
        }
        let screen = self
            .screens
            .get(self.workspaces[window.cell.workspace].screen)?;
        Some(self.view(screen.workspace)).filter(|cell| *cell != window.cell)
    }

    /// Takes them along to what their screens show. The focus stays with what is there, if
    /// there is anything.
    pub(super) fn take_along(&mut self) {
        let next = |(id, window): (&WindowId, &Window)| Some((*id, self.next_cell(*id, window)?));
        let astray: Vec<_> = self.windows.iter().filter_map(next).collect();
        for (id, cell) in astray {
            let before = self.camera_of(id);
            self.detach(id);
            self.known(id).cell = cell;
            self.cells[cell].focus.insert(0, id);
            self.keep_in_place(id, before);
        }
    }

    /// How a sticky window can be seen. It does not travel with the cells and workspaces,
    /// but gets smaller with them in the overview.
    pub(super) fn sticky_camera(&self, workspace: usize) -> Camera {
        let place = self.view(workspace).place();
        self.camera_at(workspace, place, self.zoom.value())
    }
}
