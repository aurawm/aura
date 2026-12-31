//! Locking the screen.
//!
//! A program like swaylock asks for it, and then shows what it likes, usually a
//! place to type a password. From that moment on nothing else is drawn and
//! nothing else gets any input, until the same program says that the session is
//! open again. If it ends without having said so, probably because it crashed,
//! everything stays hidden until another one has taken its place.

use smithay::desktop::{PopupKind, PopupManager, layer_map_for_output};
use smithay::input::pointer::CursorImageStatus;
use smithay::output::Output;
use smithay::reexports::wayland_protocols::ext::session_lock::v1::server::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
    ext_session_lock_v1::{Error, ExtSessionLockV1, Request},
};
use smithay::reexports::wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, Resource, delegate_dispatch,
    delegate_global_dispatch,
};
use smithay::utils::{Logical, SERIAL_COUNTER, Size};
use smithay::wayland::session_lock::{
    ExtLockSurfaceUserData, LockSurface, SessionLockHandler, SessionLockManagerGlobalData,
    SessionLockManagerState, SessionLockState, SessionLocker,
};
use smithay::wayland::virtual_keyboard::{
    VirtualKeyboardManagerGlobalData, VirtualKeyboardManagerState, VirtualKeyboardUserData,
};
use tracing::{info, warn};

use crate::geom::Rect;
use crate::handlers::announce_output_to;
use crate::state::{App, Aura, Under, area};

/// Exists for as long as the session is hidden.
pub struct Lock {
    /// Stands for the program that hid it, the only one that may show it again.
    owner: ExtSessionLockV1,
    /// What the owner is waiting for while some screen may still show the session.
    confirmation: Option<SessionLocker>,
    surfaces: Vec<(Output, LockSurface)>,
    abandoned: bool,
}

impl Lock {
    /// What the owner shows on a screen.
    pub fn surface_on(&self, output: &Output) -> Option<&WlSurface> {
        self.on(output).map(LockSurface::wl_surface)
    }

    fn on(&self, output: &Output) -> Option<&LockSurface> {
        let (_, surface) = self.surfaces.iter().find(|(on, _)| on == output)?;
        Some(surface)
    }

    /// Whether this is what the owner shows on one of the screens.
    pub fn shows(&self, surface: &WlSurface) -> bool {
        (self.surfaces.iter()).any(|(_, shown)| shown.wl_surface() == surface)
    }

    /// The surface to type into.
    pub fn keyboard_focus(&self, active: Option<&Output>) -> Option<&WlSurface> {
        let any = || Some(self.surfaces.first()?.1.wl_surface());
        active
            .and_then(|output| self.surface_on(output))
            .or_else(any)
    }

    /// Whether nobody is left who could show the session again.
    pub fn is_abandoned(&self) -> bool {
        self.abandoned
    }

    /// Has to be called when a screen changes its size.
    pub fn arrange(&self, output: &Output, area: Rect) {
        if let Some(surface) = self.on(output) {
            resize(surface, area);
            surface.send_configure();
        }
    }

    pub fn remove_output(&mut self, output: &Output) {
        self.surfaces.retain(|(on, _)| on != output);
    }
}

fn resize(surface: &LockSurface, area: Rect) {
    let size: Size<i32, Logical> = area.size().into();
    let size = Size::from((size.w as u32, size.h as u32));
    surface.with_pending_state(|state| state.size = Some(size));
}

impl Aura {
    /// Follows what became of the program that locked the session, and tells it
    /// when nothing can be seen any more.
    pub fn check_lock(&mut self) {
        let Some(lock) = &mut self.lock else { return };
        if !lock.abandoned && !lock.owner.is_alive() {
            warn!(
                "the program that locked the screen is gone. Everything stays locked until \
                 another one takes over, which the key for \"lock\" starts"
            );
            lock.abandoned = true;
            lock.confirmation = None;
            self.needs_redraw = true;
        }
        let before = lock.surfaces.len();
        lock.surfaces.retain(|(_, surface)| surface.alive());
        self.needs_redraw |= lock.surfaces.len() != before;

        if !self.backend.shows_session()
            && let Some(confirmation) = lock.confirmation.take()
        {
            info!("the screen is locked");
            confirmation.lock();
        }
    }

    /// Takes keyboard, pointer, fingers and pens away from everybody, including those who
    /// hold on to them: open menus, somebody who drags something, input methods.
    fn release_input(&mut self) {
        let windows = (self.apps.values())
            .filter_map(App::surface)
            .map(|surface| surface.into_owned());
        let mut roots: Vec<_> = windows.collect();
        for output in &self.outputs {
            let panels = layer_map_for_output(output);
            roots.extend(panels.layers().map(|panel| panel.wl_surface().clone()));
        }
        for root in roots {
            let popups: Vec<_> = PopupManager::popups_for_surface(&root).collect();
            for (popup, _) in popups {
                if matches!(popup, PopupKind::Xdg(_)) {
                    // Fails only if the root is already gone, and the popup with it.
                    let _ = PopupManager::dismiss_popup(&root, &popup);
                }
            }
        }

        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());
        let serial = SERIAL_COUNTER.next_serial();
        let time = self.milliseconds();
        // First to nowhere, so that what is being dragged is not dropped on
        // whatever happens to be there.
        self.point_at(pointer.current_location(), &Under::default(), time);
        pointer.unset_grab(self, serial, time);
        pointer.frame(self);
        // What touches the screen or a tablet goes on doing so, but nobody hears of it.
        self.lift_all(time);
        self.put_pen_away(time);
        self.menu = None;
        self.cursor.image = CursorImageStatus::default_named();
        keyboard.unset_grab(self);
        keyboard.set_focus(self, None, serial);
    }
}

impl SessionLockHandler for Aura {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.protocols.session_lock
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        if (self.lock.as_ref()).is_some_and(|lock| lock.owner.is_alive()) {
            // Not keeping the confirmation is what tells the program.
            return info!("another program wants to lock the screen, but it is locked");
        }
        self.last_locked = Some(self.now());
        self.close_guide();
        self.change_mode(None);
        self.lock = Some(Lock {
            owner: confirmation.ext_session_lock().clone(),
            confirmation: Some(confirmation),
            surfaces: Vec::new(),
            abandoned: false,
        });
        self.release_input();
        self.needs_redraw = true;
    }

    fn unlock(&mut self) {
        info!("the screen is unlocked");
        self.lock = None;
        // It does not take a key or the mouse, but somebody has shown a finger, for example.
        self.on_touch();
        self.needs_redraw = true;
        self.make_late_remark();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let output = self.output_behind(&output);
        let (Some(lock), Some(output)) = (&mut self.lock, output) else {
            return;
        };
        let root = surface.wl_surface();
        // Those who were turned down may still try to show something.
        if !root.id().same_client_as(&lock.owner.id()) {
            return;
        }
        announce_output_to(root, &output);
        // Smithay sends this as soon as we are done here.
        resize(&surface, area(&output));
        lock.remove_output(&output);
        lock.surfaces.push((output, surface));
    }
}

/// Smithay would unlock the session for everybody who asks, even if they do not
/// have it locked. It only tells them afterwards that they were not allowed to.
impl Dispatch<ExtSessionLockV1, SessionLockState> for Aura {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ExtSessionLockV1,
        request: Request,
        data: &SessionLockState,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if matches!(request, Request::UnlockAndDestroy) {
            let may_unlock = |lock: &Lock| lock.owner == *resource && lock.confirmation.is_none();
            if !state.lock.as_ref().is_some_and(may_unlock) {
                warn!("a program that has not locked the screen tried to unlock it");
                return resource.post_error(Error::InvalidUnlock, "the session is not yours");
            }
        }
        <SessionLockManagerState as Dispatch<_, _, Self>>::request(
            state, client, resource, request, data, display, data_init,
        );
    }
}

delegate_global_dispatch!(Aura: [ExtSessionLockManagerV1: SessionLockManagerGlobalData] => SessionLockManagerState);
delegate_dispatch!(Aura: [ExtSessionLockManagerV1: ()] => SessionLockManagerState);
delegate_dispatch!(Aura: [ExtSessionLockSurfaceV1: ExtLockSurfaceUserData] => SessionLockManagerState);

/// Programs cannot type while the session is locked. They could guess passwords,
/// and an input method that is late would hold down keys nobody holds any more.
impl Dispatch<ZwpVirtualKeyboardV1, VirtualKeyboardUserData<Self>> for Aura {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        data: &VirtualKeyboardUserData<Self>,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwp_virtual_keyboard_v1::Request;
        let types = matches!(request, Request::Key { .. } | Request::Modifiers { .. });
        if types && state.lock.is_some() {
            return;
        }
        <VirtualKeyboardManagerState as Dispatch<_, _, Self>>::request(
            state, client, resource, request, data, display, data_init,
        );
    }
}

delegate_global_dispatch!(Aura: [ZwpVirtualKeyboardManagerV1: VirtualKeyboardManagerGlobalData] => VirtualKeyboardManagerState);
delegate_dispatch!(Aura: [ZwpVirtualKeyboardManagerV1: ()] => VirtualKeyboardManagerState);
