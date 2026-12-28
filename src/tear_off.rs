//! xdg-toplevel-drag. A tab that is pulled out of a browser becomes a window at once, and
//! the user has that in the hand. To the program it is something that is dragged from one
//! window to another, so it notices when the tab is back above others, and takes it in.

use std::sync::Mutex;

use smithay::input::pointer::MotionEvent;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel;
use smithay::reexports::wayland_protocols::xdg::toplevel_drag::v1::server::{
    xdg_toplevel_drag_manager_v1::{self, XdgToplevelDragManagerV1},
    xdg_toplevel_drag_v1::{self, XdgToplevelDragV1},
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::protocol::wl_data_source::{
    EVT_DND_DROP_PERFORMED_SINCE, WlDataSource,
};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use smithay::utils::{Logical, Point};
use smithay::wayland::shell::xdg::ToplevelSurface;

use crate::geom::{Vec2, vec2};
use crate::shell::WindowId;
use crate::state::Aura;

#[derive(Debug, Default)]
pub struct TearOffs {
    all: Vec<XdgToplevelDragV1>,
    /// The one in the hand.
    current: Option<XdgToplevelDragV1>,
    /// The surface it is over, and where that is.
    over: Option<(WlSurface, Point<f64, Logical>)>,
}

#[derive(Debug)]
pub struct TearOff {
    /// What is dragged, as other windows see it.
    source: WlDataSource,
    window: Mutex<Option<Attached>>,
}

/// The window that goes along.
#[derive(Debug)]
struct Attached {
    toplevel: XdgToplevel,
    /// Where the cursor is, from the top left corner of its contents.
    held_at: Vec2,
}

fn data(tear_off: &XdgToplevelDragV1) -> &TearOff {
    tear_off.data().expect("they are all created with it")
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, XdgToplevelDragManagerV1, _>(1, ());
}

impl TearOffs {
    pub fn is_any(&self) -> bool {
        self.current.is_some()
    }

    fn find(&self, source: &WlDataSource) -> Option<&XdgToplevelDragV1> {
        self.all.iter().find(|other| data(other).source == *source)
    }

    /// Has to be called when a program starts to drag something.
    pub fn start(&mut self, source: Option<&WlDataSource>) {
        self.current = source.and_then(|source| self.find(source)).cloned();
        self.over = None;
    }

    /// Where the cursor is to hold a window that is not on screen yet, if that is to open in
    /// the hand.
    pub fn held_at(&self, toplevel: &ToplevelSurface) -> Option<Vec2> {
        let window = data(self.current.as_ref()?).window.lock().unwrap();
        let attached = window.as_ref()?;
        (attached.toplevel == *toplevel.xdg_toplevel()).then_some(attached.held_at)
    }

    /// A window that is taken off the screen is no longer attached, even if it comes back.
    pub fn forget(&self, toplevel: &ToplevelSurface) {
        for tear_off in &self.all {
            let mut window = data(tear_off).window.lock().unwrap();
            window.take_if(|attached| attached.toplevel == *toplevel.xdg_toplevel());
        }
    }
}

impl Aura {
    /// Takes hold of the attached window, if it is on screen.
    pub fn pick_up_attached(&mut self) {
        let is_attached = |id: &WindowId| {
            let toplevel = self.apps[id].toplevel();
            toplevel.is_some_and(|toplevel| self.tear_offs.held_at(toplevel).is_some())
        };
        if let Some(id) = self.apps.keys().copied().find(is_attached) {
            let cursor = self.pointer.current_location().into();
            self.shell.begin_drag(id, cursor, self.now());
            self.introduce_kin(id);
        }
    }

    /// Has to be called when a window has come into the hand like this.
    pub fn introduce_kin(&mut self, id: WindowId) {
        let surface = |id: &WindowId| Some(self.apps.get(id)?.toplevel()?.wl_surface().id());
        let Some(own) = surface(&id).filter(|_| self.shell.is_dragging(id)) else {
            return;
        };
        let is_kin = |other: &&WindowId| {
            **other != id && surface(other).is_some_and(|other| other.same_client_as(&own))
        };
        let kin = self.apps.keys().filter(is_kin).copied().collect();
        self.shell.set_kin(kin);
    }

    /// Has to be called before a program is told that the cursor has moved. Browsers only go
    /// by where it was last. If that was close to an edge, they would believe that it is still
    /// there, and offer something for that place. So the surface that it leaves hears where it
    /// goes.
    pub fn leave_attached(&mut self, next: Option<&WlSurface>, event: &MotionEvent) {
        if self.tear_offs.is_any()
            && let Some(over) = self.tear_offs.over.take()
            && over.0.is_alive()
            && Some(&over.0) != next
        {
            self.pointer.clone().motion(self, Some(over), event);
        }
    }

    /// Has to be called for every movement of the cursor, with what it is over now.
    pub fn carry_attached(
        &mut self,
        over: Option<(WlSurface, Point<f64, Logical>)>,
        to: Point<f64, Logical>,
        time: u32,
    ) {
        if self.tear_offs.is_any() {
            self.tear_offs.over = over;
            self.shell.drag_to(to.into(), self.time_of(time));
            self.needs_redraw = true;
        }
    }

    /// Has to be called before a button comes up. If the window is dropped where no other one
    /// wants what is dragged, its program would hear only that. It has to know that the
    /// window was dropped all the same, or it would take the tab back.
    pub fn announce_drop(&self, button: u32) {
        let Some(tear_off) = &self.tear_offs.current else {
            return;
        };
        let start = self.pointer.grab_start_data();
        let TearOff { source, window } = data(tear_off);
        if start.is_some_and(|start| start.button == button)
            && window.lock().unwrap().is_some()
            && source.version() >= EVT_DND_DROP_PERFORMED_SINCE
        {
            source.dnd_drop_performed();
        }
    }

    /// Has to be called when nothing is dragged any more.
    pub fn end_tear_off(&mut self) {
        if self.tear_offs.current.take().is_some() {
            self.shell.end_drag(self.now());
        }
    }
}

impl GlobalDispatch<XdgToplevelDragManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<XdgToplevelDragManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }
}

impl Dispatch<XdgToplevelDragManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        manager: &XdgToplevelDragManagerV1,
        request: xdg_toplevel_drag_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use xdg_toplevel_drag_manager_v1::{Error, Request as Asked};
        let Asked::GetXdgToplevelDrag { id, data_source } = request else {
            return;
        };
        let is_taken = state.tear_offs.find(&data_source).is_some();
        let tear_off = data_init.init(
            id,
            TearOff {
                source: data_source,
                window: Mutex::default(),
            },
        );
        if is_taken {
            let what = "a window goes with this data source already";
            return manager.post_error(Error::InvalidSource, what);
        }
        state.tear_offs.all.push(tear_off);
    }
}

impl Dispatch<XdgToplevelDragV1, TearOff> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        tear_off: &XdgToplevelDragV1,
        request: xdg_toplevel_drag_v1::Request,
        data: &TearOff,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use xdg_toplevel_drag_v1::{Error, Request as Asked};
        let is_current = state.tear_offs.current.as_ref() == Some(tear_off);
        match request {
            Asked::Attach {
                toplevel,
                x_offset,
                y_offset,
            } => {
                let mut window = data.window.lock().unwrap();
                if (window.as_ref()).is_some_and(|attached| attached.toplevel.is_alive()) {
                    let what = "there is a window attached already";
                    return tear_off.post_error(Error::ToplevelAttached, what);
                }
                *window = Some(Attached {
                    toplevel,
                    held_at: vec2(x_offset.into(), y_offset.into()),
                });
                drop(window);
                if is_current {
                    state.pick_up_attached();
                }
            }
            Asked::Destroy if is_current => {
                tear_off.post_error(Error::OngoingDrag, "it is still in the hand");
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        tear_off: &XdgToplevelDragV1,
        _data: &TearOff,
    ) {
        state.tear_offs.all.retain(|other| other != tear_off);
        if state.tear_offs.current.as_ref() == Some(tear_off) {
            state.end_tear_off();
        }
    }
}
