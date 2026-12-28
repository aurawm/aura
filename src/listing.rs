//! ext-foreign-toplevel-list. Programs that let somebody choose a window, for example to
//! share it in a call, hear here which ones there are.

use std::collections::BTreeMap;

use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::wayland::foreign_toplevel_list::{
    ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
};

use crate::sandbox::is_trusted;
use crate::shell::WindowId;
use crate::state::{App, Aura, names};

#[derive(Debug)]
pub struct Listing {
    protocol: ForeignToplevelListState,
    windows: BTreeMap<WindowId, ForeignToplevelHandle>,
}

impl Listing {
    pub fn new(display: &DisplayHandle) -> Self {
        Self {
            protocol: ForeignToplevelListState::new_with_filter::<Aura>(display, is_trusted),
            windows: BTreeMap::new(),
        }
    }
}

/// The window that a program means, unless it is closed.
pub fn window_behind(entry: &ExtForeignToplevelHandleV1) -> Option<WindowId> {
    let entry = ForeignToplevelHandle::from_resource(entry)?;
    let id = entry.user_data().get::<WindowId>().copied();
    id.filter(|_| !entry.is_closed())
}

impl Aura {
    /// Brings the list up to date. Runs after every batch of events.
    pub fn update_listing(&mut self) {
        let Listing { protocol, windows } = &mut self.listing;
        // One that is closed already and only disappears has no client.
        let is_open = |id: &WindowId| self.apps.get(id).and_then(App::toplevel).is_some();
        windows.retain(|id, entry| {
            let stays = is_open(id);
            if !stays {
                protocol.remove_toplevel(entry);
            }
            stays
        });
        for (id, app) in &self.apps {
            let Some([app_id, title]) = app.toplevel().map(names) else {
                continue;
            };
            let Some(entry) = windows.get(id) else {
                let entry = protocol.new_toplevel::<Self>(title, app_id);
                entry.user_data().insert_if_missing_threadsafe(|| *id);
                windows.insert(*id, entry);
                continue;
            };
            if entry.title() != title || entry.app_id() != app_id {
                entry.send_title(&title);
                entry.send_app_id(&app_id);
                entry.send_done();
            }
        }
    }
}

impl ForeignToplevelListHandler for Aura {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.listing.protocol
    }
}

smithay::delegate_foreign_toplevel_list!(Aura);
