//! Windows that want to be looked at.
//!
//! A program can ask for its window to be shown. If nobody has just done something with it,
//! that would take the user away from what they are doing. So aura only marks the window and
//! its workspace, until the user goes there.

use crate::shell::WindowId;
use crate::state::Aura;

impl Aura {
    /// Marks a window, unless the user is looking at it already.
    pub fn call_for(&mut self, id: WindowId) {
        let now = self.now();
        if let Some(app) = self.apps.get_mut(&id) {
            app.called_at = Some(now);
        }
        self.notice_calls();
        self.needs_redraw = true;
    }

    /// Runs after every batch of events. What has the focus has been noticed, but not behind
    /// a lock.
    pub fn notice_calls(&mut self) {
        let focused = self.shell.focused().filter(|_| self.lock.is_none());
        if let Some(app) = focused.and_then(|id| self.apps.get_mut(&id)) {
            app.called_at = None;
        }
    }

    /// Whether a window on that workspace wants attention.
    pub fn calls_from(&self, workspace: usize) -> bool {
        let is_there =
            |id| (self.shell.window(id)).is_some_and(|it| it.cell().workspace == workspace);
        (self.apps.iter()).any(|(id, app)| app.is_urgent() && is_there(*id))
    }

    /// Goes to the window that has called last.
    pub fn show_urgent(&mut self) {
        let calls = (self.apps.iter()).filter_map(|(id, app)| Some((app.called_at?, *id)));
        if let Some((_, id)) = calls.max_by(|(a, _), (b, _)| a.total_cmp(b)) {
            self.pick(id);
        }
    }
}
