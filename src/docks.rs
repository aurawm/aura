//! wlr-foreign-toplevel-management. Docks and bars show the windows there are, and bring
//! one to the front, put it away or close it.
//!
//! What such a program calls minimized is in the scratchpad, and what it calls maximized
//! fills the screen but leaves room for bars.

use std::collections::BTreeMap;

use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::foreign_toplevel::v1::server::{
    zwlr_foreign_toplevel_handle_v1::{self, State, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};
use smithay::reexports::wayland_server::backend::{ClientId, InvalidId};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::config::FullscreenKind;
use crate::sandbox::is_trusted;
use crate::shell::WindowId;
use crate::state::{App, Aura, names};

/// A program that wants to know about the windows.
#[derive(Debug)]
pub struct Dock {
    manager: ZwlrForeignToplevelManagerV1,
    windows: BTreeMap<WindowId, Entry>,
}

#[derive(Debug)]
struct Entry {
    object: ZwlrForeignToplevelHandleV1,
    /// What the program was told last. `None` if nothing was said about it yet.
    told: Option<Facts>,
}

#[derive(Debug, Clone, PartialEq)]
struct Facts {
    app_id: String,
    title: String,
    output: Option<Output>,
    /// In the order of the protocol.
    states: Vec<State>,
    /// The window it belongs to.
    parent: Option<WindowId>,
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ZwlrForeignToplevelManagerV1, _>(3, ());
}

/// The way in which the protocol writes down a list of states.
fn packed(states: &[State]) -> Vec<u8> {
    let number = |state: &State| u32::from(*state).to_ne_bytes();
    states.iter().flat_map(number).collect()
}

impl Entry {
    /// Says what is different from the last time.
    fn update(&mut self, client: &Client, now: &Facts, parent: Option<&Self>) {
        let told = self.told.as_ref();
        if told == Some(now) {
            return;
        }
        let object = &self.object;
        if told.is_none_or(|told| told.app_id != now.app_id) {
            object.app_id(now.app_id.clone());
        }
        if told.is_none_or(|told| told.title != now.title) {
            object.title(now.title.clone());
        }
        let last = told.and_then(|told| told.output.as_ref());
        if last != now.output.as_ref() {
            for bound in last.iter().flat_map(|output| output.client_outputs(client)) {
                object.output_leave(&bound);
            }
            for bound in (now.output.iter()).flat_map(|output| output.client_outputs(client)) {
                object.output_enter(&bound);
            }
        }
        if told.is_none_or(|told| told.states != now.states) {
            object.state(packed(&now.states));
        }
        let had_parent = told.and_then(|told| told.parent);
        if had_parent != now.parent && object.version() >= 3 {
            object.parent(parent.map(|parent| &parent.object));
        }
        object.done();
        self.told = Some(now.clone());
    }
}

impl Dock {
    fn update(
        &mut self,
        display: &DisplayHandle,
        windows: &BTreeMap<WindowId, Facts>,
    ) -> Result<(), InvalidId> {
        let client = display.get_client(self.manager.id())?;
        self.windows.retain(|id, entry| {
            let is_there = windows.contains_key(id);
            if !is_there {
                entry.object.closed();
            }
            is_there
        });
        // All of them first, because one may belong to another.
        for id in windows.keys() {
            if !self.windows.contains_key(id) {
                let object = client.create_resource::<ZwlrForeignToplevelHandleV1, _, Aura>(
                    display,
                    self.manager.version(),
                    *id,
                )?;
                self.manager.toplevel(&object);
                self.windows.insert(*id, Entry { object, told: None });
            }
        }
        for (id, now) in windows {
            let Some(mut entry) = self.windows.remove(id) else {
                continue;
            };
            let parent = now.parent.and_then(|parent| self.windows.get(&parent));
            entry.update(&client, now, parent);
            self.windows.insert(*id, entry);
        }
        Ok(())
    }
}

impl Aura {
    /// Tells docks what has changed about the windows.
    pub fn update_docks(&mut self) {
        if self.docks.is_empty() {
            return;
        }
        let facts = |(id, app): (&WindowId, &App)| Some((*id, self.facts_about(*id, app)?));
        let windows: BTreeMap<_, _> = self.apps.iter().filter_map(facts).collect();
        // One that cannot be reached is about to be removed.
        for dock in &mut self.docks {
            let _ = dock.update(&self.display, &windows);
        }
    }

    /// Nothing if it is closed already and only disappears.
    fn facts_about(&self, id: WindowId, app: &App) -> Option<Facts> {
        let toplevel = app.toplevel()?;
        let [app_id, title] = names(toplevel);
        let states = [
            (State::Maximized, self.is_maximized(id)),
            (State::Minimized, self.shell.is_stowed(id)),
            (State::Activated, self.shell.focused() == Some(id)),
            (State::Fullscreen, self.shell.covers_screen(id)),
        ];
        Some(Facts {
            app_id,
            title,
            output: self.output_of(id).cloned(),
            states: (states.into_iter())
                .filter_map(|(state, is_so)| is_so.then_some(state))
                .collect(),
            parent: (toplevel.parent()).and_then(|parent| self.window_of(&parent)),
        })
    }

    fn is_maximized(&self, id: WindowId) -> bool {
        self.shell.fullscreen_kind(id) == Some(FullscreenKind::Pseudo)
    }

    /// Has to be called when a program learns about an output, since it may have heard of
    /// the windows on it before.
    pub fn introduce_output_to_docks(&mut self, output: &Output, bound: &WlOutput) {
        for dock in &self.docks {
            if !dock.manager.id().same_client_as(&bound.id()) {
                continue;
            }
            for entry in dock.windows.values() {
                let told = entry.told.as_ref();
                if told.and_then(|told| told.output.as_ref()) == Some(output) {
                    entry.object.output_enter(bound);
                    entry.object.done();
                }
            }
        }
    }

    /// Takes the user to a window that they have picked in a dock.
    pub fn pick(&mut self, id: WindowId) {
        let before = self.shell.focused();
        self.shell.show(id);
        self.focused_layer = None;
        if before != Some(id) {
            self.bring_cursor_from_dock();
        }
    }

    /// Takes the cursor to the focused window, but it stays in a dock if that is where
    /// somebody has clicked. A launcher goes away, and then it would be over something else.
    fn bring_cursor_from_dock(&mut self) {
        let under = self.under(self.pointer.current_location());
        let is_in_dock = under.layer.is_some() && self.demanding_panel().is_none();
        if !is_in_dock {
            self.bring_cursor();
        }
    }
}

impl GlobalDispatch<ZwlrForeignToplevelManagerV1, ()> for Aura {
    fn bind(
        state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrForeignToplevelManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        state.docks.push(Dock {
            manager: data_init.init(manager, ()),
            windows: BTreeMap::new(),
        });
        // Not later, because some programs only wait for the answer to this.
        state.update_docks();
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        manager: &ZwlrForeignToplevelManagerV1,
        request: zwlr_foreign_toplevel_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Request::Stop = request {
            state.docks.retain(|dock| dock.manager != *manager);
            manager.finished();
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        manager: &ZwlrForeignToplevelManagerV1,
        _data: &(),
    ) {
        state.docks.retain(|dock| dock.manager != *manager);
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, WindowId> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        _window: &ZwlrForeignToplevelHandleV1,
        request: zwlr_foreign_toplevel_handle_v1::Request,
        id: &WindowId,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Request as Asked;
        let id = *id;
        let Some(toplevel) = state.apps.get(&id).and_then(App::toplevel) else {
            return;
        };
        // While the screen is locked, nobody can have asked for that.
        if state.lock.is_some() {
            return;
        }
        let is_real = state.shell.covers_screen(id);
        match request {
            Asked::Activate { .. } => state.pick(id),
            Asked::Close => toplevel.send_close(),
            Asked::SetMinimized => state.shell.stow(id),
            Asked::UnsetMinimized if state.shell.is_stowed(id) => state.pick(id),
            Asked::SetMaximized => (state.shell).set_fullscreen(id, Some(FullscreenKind::Pseudo)),
            Asked::UnsetMaximized if state.is_maximized(id) => state.shell.set_fullscreen(id, None),
            Asked::SetFullscreen { output } => {
                let output = output.and_then(|output| state.output_behind(&output));
                let screen = output.and_then(|output| state.screen_on(&output));
                let is_elsewhere = screen.is_some_and(|to| state.shell.move_to_screen(id, to));
                (state.shell).set_fullscreen(id, Some(FullscreenKind::Real));
                if is_elsewhere {
                    state.bring_cursor_from_dock();
                }
            }
            Asked::UnsetFullscreen if is_real => state.shell.set_fullscreen(id, None),
            _ => return,
        }
        state.needs_redraw = true;
    }
}
