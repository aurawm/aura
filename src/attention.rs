//! Windows that want to be looked at.
//!
//! A program can ask for its window to be shown. If nobody has just done something with it,
//! that would take the user away from what they are doing. So aura only marks the window and
//! its workspace, until the user goes there.

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::xdg_system_bell::XdgSystemBellHandler;

use crate::geom::Vec2;
use crate::handlers::root_of;
use crate::shell::WindowId;
use crate::sound::Knock;
use crate::state::Aura;

/// How long a ring lasts, in s. Another one meanwhile would only be noise.
const RING_TIME: f64 = 0.2;

/// It sounds like something small out of the same glass as the windows.
const BELL: Knock = Knock {
    speed: 700.0,
    size: Vec2 { x: 0.08, y: 0.12 },
    aspect: 1.6,
    place: 0.5,
};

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

    /// Somebody rings. Whoever is looking at the window sees it light up, and for others it is
    /// marked.
    fn ring_for(&mut self, id: Option<WindowId>) {
        let now = self.now();
        if now - self.last_ring < RING_TIME || self.lock.is_some() {
            return;
        }
        self.last_ring = now;
        if let Some(id) = id {
            match self.shell.focused() == Some(id) {
                true => self.shell.light_up(id),
                false => self.call_for(id),
            }
        }
        if self.config.sound.bell {
            self.sound.play(BELL, &self.config.sound);
        }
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

impl XdgSystemBellHandler for Aura {
    fn ring(&mut self, surface: Option<WlSurface>) {
        self.ring_for(surface.and_then(|surface| self.window_of(&root_of(&surface))));
    }
}

smithay::delegate_xdg_system_bell!(Aura);
