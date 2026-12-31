//! What clients ask for, protocol by protocol.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::input::TabletToolDescriptor;
use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::utils::{on_commit_buffer_handler, with_renderer_surface_state};
use smithay::desktop::{
    LayerSurface, PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab,
    PopupUngrabStrategy, Window, WindowSurfaceType, find_popup_root_surface,
    get_popup_toplevel_coords, layer_map_for_output,
    utils::{bbox_from_surface_tree, with_surfaces_surface_tree},
};
use smithay::input::pointer::{CursorImageStatus, CursorImageSurfaceData, Focus};
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::output::Output;
use smithay::reexports::calloop::Interest;
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::{
    ResizeEdge, State, WmCapabilities,
};
use smithay::reexports::wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration_manager::Mode as KdeMode;
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, DisplayHandle, Resource};
use smithay::utils::{ClockSource, Logical, Monotonic, Point, Rectangle, Serial, Size};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
    SurfaceAttributes, SurfaceData, TraversalAction, add_blocker, add_pre_commit_hook, get_parent, is_sync_subsurface,
    send_surface_state, with_states, with_surface_tree_downward,
};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::{
    DmabufFeedback, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier,
    SurfaceDmabufFeedbackState, get_dmabuf,
};
use smithay::wayland::fractional_scale::{
    FractionalScaleHandler, FractionalScaleManagerState, with_fractional_scale,
};
use smithay::wayland::input_method::{
    InputMethodHandler, InputMethodManagerState, PopupSurface as InputMethodPopup,
};
use smithay::wayland::output::{OutputHandler, OutputManagerState};
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::pointer_constraints::PointerConstraintsState;
use smithay::wayland::pointer_gestures::PointerGesturesState;
use smithay::wayland::presentation::PresentationState;
use smithay::wayland::selection::SelectionHandler;
use smithay::wayland::selection::data_device::{
    ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
    set_data_device_focus,
};
use smithay::wayland::selection::ext_data_control;
use smithay::wayland::selection::primary_selection::{
    PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
};
use smithay::wayland::selection::wlr_data_control;
use smithay::wayland::relative_pointer::RelativePointerManagerState;
use smithay::wayland::security_context::{SecurityContext, SecurityContextState};
use smithay::wayland::session_lock::SessionLockManagerState;
use smithay::wayland::shell::wlr_layer::{
    Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData, WlrLayerShellHandler,
    WlrLayerShellState,
};
use smithay::wayland::shell::kde::decoration::{KdeDecorationHandler, KdeDecorationState};
use smithay::wayland::shell::xdg::decoration::{XdgDecorationHandler, XdgDecorationState};
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, SurfaceCachedState, ToplevelSurface, XdgShellHandler,
    XdgShellState,
};
use smithay::wayland::shm::{ShmHandler, ShmState};
use smithay::wayland::single_pixel_buffer::SinglePixelBufferState;
use smithay::wayland::tablet_manager::{TabletManagerState, TabletSeatHandler};
use smithay::wayland::text_input::TextInputManagerState;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::virtual_keyboard::VirtualKeyboardManagerState;
use smithay::wayland::shell::xdg::dialog::XdgDialogState;
use smithay::wayland::xdg_system_bell::XdgSystemBellState;
use smithay::wayland::fifo::FifoManagerState;
use smithay::wayland::commit_timing::CommitTimingManagerState;
use smithay::wayland::xdg_activation::{
    XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
};
use smithay::wayland::xdg_foreign::{XdgForeignHandler, XdgForeignState};
use tracing::{info, warn};

use crate::backend::Backend;
use crate::bars;
use crate::config::{Config, FullscreenKind};
use crate::docks;
use crate::gamma;
use crate::geom::{Rect, vec2};
use crate::grabs::Purpose;
use crate::layout::Side;
use crate::linger::Linger;
use crate::monitors;
use crate::mouse;
use crate::power;
use crate::rules::Rule;
use crate::sandbox::is_trusted;
use crate::shell::{CellId, Edges, Spot, WindowId};
use crate::state::{App, Aura, Description, DragIcon, Menu, Newcomer, names};
use crate::tear_off;

/// How long a request to focus a window stays valid, in seconds.
const ACTIVATION_LIFETIME: u64 = 10;

/// How long after a click or a key a program can still mean that, in seconds.
const USED: f64 = 1.0;

/// For objects that only say something, and of which there is nothing to ask.
macro_rules! answer_nothing {
    ($object:ty, $data:ty) => {
        impl ::smithay::reexports::wayland_server::Dispatch<$object, $data>
            for $crate::state::Aura
        {
            fn request(
                _state: &mut Self,
                _client: &::smithay::reexports::wayland_server::Client,
                _object: &$object,
                _request: <$object as ::smithay::reexports::wayland_server::Resource>::Request,
                _data: &$data,
                _display: &::smithay::reexports::wayland_server::DisplayHandle,
                _data_init: &mut ::smithay::reexports::wayland_server::DataInit<'_, Self>,
            ) {
            }
        }
    };
}
pub(crate) use answer_nothing;

/// Bookkeeping of the protocol implementations.
pub struct Protocols {
    /// Which buffers programs should use in general.
    buffers: Option<DmabufFeedback>,
    compositor: CompositorState,
    shm: ShmState,
    dmabuf: DmabufState,
    xdg_shell: XdgShellState,
    layer_shell: WlrLayerShellState,
    seat: SeatState<Aura>,
    data_device: DataDeviceState,
    primary_selection: PrimarySelectionState,
    /// Whether programs that start hear of it.
    pub pastes_with_middle: Arc<AtomicBool>,
    wlr_data_control: wlr_data_control::DataControlState,
    ext_data_control: ext_data_control::DataControlState,
    activation: XdgActivationState,
    foreign: XdgForeignState,
    kde_decoration: KdeDecorationState,
    pub session_lock: SessionLockManagerState,
}

impl Protocols {
    /// Announces everything clients can use besides the seat.
    pub fn new(display: &DisplayHandle, backend: &mut Backend, seat: SeatState<Aura>) -> Self {
        // These need no bookkeeping. Their globals live as long as the display.
        XdgDecorationState::new::<Aura>(display);
        OutputManagerState::new_with_xdg_output::<Aura>(display);
        ViewporterState::new::<Aura>(display);
        FractionalScaleManagerState::new::<Aura>(display);
        SinglePixelBufferState::new::<Aura>(display);
        CursorShapeManagerState::new::<Aura>(display);
        TabletManagerState::new::<Aura>(display);
        PointerGesturesState::new::<Aura>(display);
        XdgDialogState::new::<Aura>(display);
        XdgSystemBellState::new::<Aura>(display);
        FifoManagerState::new::<Aura>(display);
        CommitTimingManagerState::new::<Aura>(display);
        PointerConstraintsState::new::<Aura>(display);
        RelativePointerManagerState::new::<Aura>(display);
        TextInputManagerState::new::<Aura>(display);
        InputMethodManagerState::new::<Aura, _>(display, is_trusted);
        VirtualKeyboardManagerState::new::<Aura, _>(display, is_trusted);
        // Nobody gets out of a sandbox by opening another one.
        SecurityContextState::new::<Aura, _>(display, is_trusted);
        PresentationState::new::<Aura>(display, Monotonic::ID as u32);
        bars::announce(display);
        docks::announce(display);
        gamma::announce(display);
        mouse::announce(display);
        power::announce(display);
        if !backend.is_nested() {
            monitors::announce(display);
        }
        tear_off::announce(display);

        let mut dmabuf = DmabufState::new();
        let buffers = backend.announce_dmabuf(&mut dmabuf, display);
        let pastes_with_middle = Arc::new(AtomicBool::new(true));
        let pastes = pastes_with_middle.clone();
        let primary_selection =
            PrimarySelectionState::new_with_filter::<Aura, _>(display, move |_| {
                pastes.load(Ordering::Relaxed)
            });
        Self {
            compositor: CompositorState::new_v6::<Aura>(display),
            buffers,
            shm: ShmState::new::<Aura>(display, []),
            dmabuf,
            xdg_shell: XdgShellState::new_with_capabilities::<Aura>(
                display,
                [WmCapabilities::Fullscreen, WmCapabilities::Maximize],
            ),
            layer_shell: WlrLayerShellState::new_with_filter::<Aura, _>(display, is_trusted),
            seat,
            data_device: DataDeviceState::new::<Aura>(display),
            wlr_data_control: wlr_data_control::DataControlState::new::<Aura, _>(
                display,
                Some(&primary_selection),
                is_trusted,
            ),
            ext_data_control: ext_data_control::DataControlState::new::<Aura, _>(
                display,
                Some(&primary_selection),
                is_trusted,
            ),
            primary_selection,
            pastes_with_middle,
            activation: XdgActivationState::new::<Aura>(display),
            foreign: XdgForeignState::new::<Aura>(display),
            kde_decoration: KdeDecorationState::new::<Aura>(display, KdeMode::Server),
            session_lock: SessionLockManagerState::new::<Aura, _>(display, is_trusted),
        }
    }
}

#[derive(Default)]
pub struct ClientState {
    compositor: CompositorClientState,
    /// Where it comes from, if that is a sandbox.
    pub sandbox: Option<SecurityContext>,
}

impl ClientState {
    pub fn from_sandbox(sandbox: SecurityContext) -> Self {
        Self {
            sandbox: Some(sandbox),
            ..Self::default()
        }
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}

/// The surface that all of these belong to in the end: that of a window, a panel or a menu.
pub fn root_of(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

/// Whether a surface has anything to show.
pub fn is_mapped(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}

// --- surfaces ---------------------------------------------------------------

impl CompositorHandler for Aura {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.protocols.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client
            .get_data::<ClientState>()
            .expect("every client is inserted with this data")
            .compositor
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        // A client may commit a buffer its GPU work has not finished yet.
        // Holding back the commit until it has is what keeps a slow client from
        // stalling everybody else's animation.
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| {
            state.note_pace(surface);
            let dmabuf = with_states(surface, |states| {
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                match &attributes.pending().buffer {
                    Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).cloned().ok(),
                    _ => None,
                }
            });
            let Some((blocker, source)) =
                dmabuf.and_then(|dmabuf| dmabuf.generate_blocker(Interest::READ).ok())
            else {
                return;
            };
            let Some(client) = surface.client() else {
                return;
            };
            let watch = state.event_loop.insert_source(source, move |_, _, state| {
                let display = state.display.clone();
                state
                    .client_compositor_state(&client)
                    .blocker_cleared(state, &display);
                Ok(())
            });
            if watch.is_ok() {
                add_blocker(surface, blocker);
            }
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        let was_mapped = is_mapped(surface);
        on_commit_buffer_handler::<Self>(surface);
        if is_sync_subsurface(surface) {
            return;
        }
        let root = root_of(surface);
        self.popups.commit(surface);
        self.panels.invalidate(&root);

        if let Some(index) = self.unmapped_index(&root) {
            self.commit_unmapped(index);
        } else if let Some(id) = self.window_of(&root) {
            self.commit_window(id, &root);
        } else if let Some((output, panel)) = self.panel_of(&root) {
            if *surface == root && was_mapped && !is_mapped(surface) {
                self.hide_panel(output, panel);
            } else {
                self.commit_panel(&output, &panel);
            }
        } else if let Some((output, panel)) = self.take_hidden_panel(surface) {
            if let Err(err) = layer_map_for_output(&output).map_layer(&panel) {
                warn!("cannot show a panel again: {err}");
            }
            self.commit_panel(&output, &panel);
        } else if let Some(popup) = self.popups.find_popup(&root) {
            self.commit_popup(&popup);
        } else if self.lock.as_ref().is_some_and(|lock| lock.shows(&root)) {
            self.needs_redraw = true;
        } else {
            self.commit_loose(surface);
        }
    }
}

/// How a new window opens.
pub struct Plan {
    pub cell: CellId,
    /// The one whose slot it opens in, as a tab in front of it.
    pub over: Option<WindowId>,
    pub floats: bool,
    pub fullscreen: bool,
    /// Whether the program itself wants it to be, whatever the rules say.
    pub asks_for_fullscreen: bool,
    /// The size its contents have to have while it floats, if it is not free to
    /// choose.
    pub size: Option<Size<i32, Logical>>,
    pub spot: Spot,
    /// How opaque it is, if not like the others.
    pub opacity: Option<f64>,
    /// Whether it stays in view, whatever its screen shows.
    pub sticky: bool,
    /// Whether somebody has pressed its key in the scratchpad.
    pub is_summoned: bool,
}

impl Config {
    /// What the configuration says about a window.
    pub fn rule_for(&self, toplevel: &ToplevelSurface) -> Rule {
        match toplevel.parent() {
            // It belongs to another window, wherever that is by now.
            Some(_) => Rule::default(),
            None => {
                let [app_id, title] = names(toplevel);
                Rule::combined(&self.rule, &app_id, &title)
            }
        }
    }
}

impl Aura {
    fn unmapped_index(&self, root: &WlSurface) -> Option<usize> {
        let is_root = |window: &Window| window.wl_surface().is_some_and(|s| *s == *root);
        (self.unmapped.iter()).position(|newcomer| is_root(&newcomer.window))
    }

    fn plan_for(&self, toplevel: &ToplevelSurface, wanted_on: Option<&Output>) -> Plan {
        let rule = self.config.rule_for(toplevel);
        let parent = (toplevel.parent()).and_then(|parent| self.window_of(&parent));
        let is_summoned = (self.awaited.as_ref()).is_some_and(|awaited| {
            awaited.is_summoned && parent.is_none() && awaited.app_id == names(toplevel)[0]
        });
        let over = (rule.in_place == Some(true) && !is_summoned)
            .then(|| self.origin_of(toplevel))
            .flatten();
        let workspace = rule.workspace.filter(|_| !is_summoned);
        let screen = (rule.output.as_ref()).and_then(|name| self.shell.screen_named(name));
        let shown = screen.map(|screen| self.shell.screens()[screen].workspace);
        let workspace = workspace.or(shown.filter(|_| !is_summoned));
        let asks_for_fullscreen =
            toplevel.with_pending_state(|state| state.states.contains(State::Fullscreen));
        let fullscreen = rule.fullscreen.unwrap_or(asks_for_fullscreen);
        let wanted = wanted_on.filter(|_| fullscreen && workspace.is_none());
        let wanted = wanted.and_then(|output| self.screen_on(output));
        let cell = (wanted.map(|screen| self.shell.view(self.shell.screens()[screen].workspace)))
            .or((parent.or(over).and_then(|other| self.shell.window(other)))
                .map(|parent| parent.cell()))
            .or(workspace.map(|workspace| self.shell.view(workspace)))
            .unwrap_or_else(|| self.shell.active_cell());
        let room = self.shell.room_on(cell.workspace).map(|room| room.size());
        Plan {
            cell,
            over,
            floats: is_summoned || rule.floating.unwrap_or_else(|| wants_to_float(toplevel)),
            fullscreen,
            asks_for_fullscreen,
            size: match rule.size {
                Some(size) => {
                    let [w, h] = size.map(|length| f64::from(length.get()));
                    let room = room.unwrap_or(vec2(w, h));
                    Some(vec2(w.min(room.x), h.min(room.y)).into())
                }
                None if is_summoned => {
                    let size = self.shell.size_in_front(cell.workspace);
                    size.map(|size| size.into())
                }
                None => None,
            },
            spot: match (parent, rule.position) {
                (Some(parent), _) => Spot::Over(parent),
                (None, Some([x, y])) => Spot::Share(vec2(x, y)),
                (None, None) => Spot::MIDDLE,
            },
            opacity: rule.opacity,
            sticky: rule.sticky == Some(true) && !is_summoned,
            is_summoned,
        }
    }

    /// A window that is not on screen yet asks how large it should be, and
    /// shows up once it has drawn that.
    fn commit_unmapped(&mut self, index: usize) {
        let newcomer = &self.unmapped[index];
        let Some(toplevel) = newcomer.window.toplevel() else {
            return;
        };
        let plan = self.plan_for(toplevel, newcomer.wanted_on.as_ref());
        let floats = plan.floats;
        if !toplevel.is_initial_configure_sent() {
            let screen = self.shell.workspace(plan.cell.workspace).screen;
            let kind = plan.fullscreen.then_some(self.config.layout.fullscreen);
            let fills = kind == Some(FullscreenKind::Pseudo);
            let covers = kind == Some(FullscreenKind::Real);
            let is_in_hand = self.tear_offs.held_at(toplevel).is_some();
            let size = match (kind, floats || is_in_hand) {
                (None, true) => plan.size,
                _ => (self
                    .shell
                    .contents_for_new(plan.cell, plan.over, floats, kind))
                .map(|contents| contents.size().into()),
            };
            if let Some(output) = self.output_on(screen) {
                announce_scale(toplevel.wl_surface(), output);
            }
            let description = Description {
                size,
                is_fullscreen: covers || (fills && plan.asks_for_fullscreen),
                is_maximized: fills && !plan.asks_for_fullscreen,
                is_tile: !floats || fills,
                ..Description::default()
            };
            description.prepare(toplevel);
            let room = self.shell.room_on(plan.cell.workspace);
            toplevel.with_pending_state(|state| {
                state.bounds = room.map(|room| room.size().into());
            });
            toplevel.send_configure();
        } else if is_mapped(toplevel.wl_surface()) {
            let newcomer = self.unmapped.swap_remove(index);
            newcomer.window.on_commit();
            self.open(newcomer, &plan);
        }
    }

    fn commit_window(&mut self, id: WindowId, root: &WlSurface) {
        if !is_mapped(root) {
            // Taking away the buffer is how clients hide a window. It may come
            // back later, starting from the beginning.
            let window = self.close(id);
            if let Some(toplevel) = window.as_ref().and_then(|window| window.toplevel()) {
                // Or it would look as if it asked to be fullscreen because it was.
                Description::default().prepare(toplevel);
                // Smithay notices only with the next commit, and until then whatever
                // the client asks for would be answered too early.
                toplevel.reset_initial_configure_sent();
            }
            self.unmapped.extend(window.map(Newcomer::from));
            return;
        }
        let Some(app) = self.apps.get_mut(&id) else {
            return;
        };
        app.picture.invalidate();
        let Some(window) = app.window.clone() else {
            return;
        };
        window.on_commit();
        if let Some(output) = self.output_of(id) {
            announce_output(&window, output, &self.outputs);
        }
        self.needs_redraw |= self.is_watched(id);
        self.catch_up(id);

        // Floating windows may insist on a size of their own. That only counts
        // once the client knows which size we asked for.
        let floats = self.shell.window(id).is_some_and(|w| w.is_floating());
        if floats && !self.shell.is_resizing(id) && !self.shell.is_fullscreen(id) {
            let asked = (self.shell.contents(id)).map(|rect| rect.size().into());
            let agreed = window.toplevel().and_then(|t| t.current_state().size);
            let size = window.geometry().size;
            if agreed == asked && Some(size) != asked {
                let size = self.shell.with_border(size.into());
                self.shell.resize_floating(id, size);
            }
        }
    }

    /// The panel with this surface, and the output it is on.
    fn panel_of(&self, root: &WlSurface) -> Option<(Output, LayerSurface)> {
        self.outputs.iter().find_map(|output| {
            let panels = layer_map_for_output(output);
            let panel = panels.layer_for_surface(root, WindowSurfaceType::TOPLEVEL)?;
            Some((output.clone(), panel.clone()))
        })
    }

    fn commit_panel(&mut self, output: &Output, panel: &LayerSurface) {
        // This also works out the size, which the client is waiting for.
        self.arrange_panels(output);
        let surface = panel.wl_surface();
        let configured = with_states(surface, |states| {
            states
                .data_map
                .get::<LayerSurfaceData>()
                .is_some_and(|data| data.lock().unwrap().initial_configure_sent)
        });
        announce_output_to(surface, output);
        if !configured {
            panel.layer_surface().send_configure();
        }
    }

    /// Taking away the buffer hides a panel, as it does a window. It takes no room any more,
    /// and may come back later, starting from the beginning.
    fn hide_panel(&mut self, output: Output, panel: LayerSurface) {
        layer_map_for_output(&output).unmap_layer(&panel);
        // Smithay does not notice, and the program would wait forever to hear its size.
        with_states(panel.wl_surface(), |states| {
            if let Some(data) = states.data_map.get::<LayerSurfaceData>() {
                data.lock().unwrap().initial_configure_sent = false;
            }
        });
        self.arrange_panels(&output);
        self.hidden_panels.push((output, panel));
    }

    fn take_hidden_panel(&mut self, surface: &WlSurface) -> Option<(Output, LayerSurface)> {
        let is_it = |(_, panel): &(Output, LayerSurface)| panel.wl_surface() == surface;
        let index = self.hidden_panels.iter().position(is_it)?;
        Some(self.hidden_panels.swap_remove(index))
    }

    /// Surfaces that hang from the pointer.
    fn commit_loose(&mut self, surface: &WlSurface) {
        if self.cursor.surface() == Some(surface) {
            let moved = take_shift(surface);
            with_states(surface, |states| {
                if let Some(data) = states.data_map.get::<CursorImageSurfaceData>() {
                    data.lock().unwrap().hotspot -= moved;
                }
            });
            self.needs_redraw = true;
        }
        if let Some(icon) = (self.drag_icon.as_mut()).filter(|icon| icon.surface == *surface) {
            icon.offset += take_shift(surface);
            self.needs_redraw = true;
        }
    }

    fn commit_popup(&mut self, popup: &PopupKind) {
        // The window or the panel below may not draw for as long as the menu is open.
        if let Some(output) = self.output_with(popup.wl_surface()) {
            announce_output_to(popup.wl_surface(), &output);
        }
        match popup {
            PopupKind::Xdg(popup) => {
                if !popup.is_initial_configure_sent()
                    && let Err(err) = popup.send_configure()
                {
                    warn!("cannot configure a popup: {err}");
                }
            }
            // Its size depends on what there is to choose from.
            PopupKind::InputMethod(popup) => self.place_beside_text(popup),
        }
        self.needs_redraw = true;
    }

    /// The surface of the window or panel that something belongs to in the end, even if that is
    /// a menu.
    pub fn host_of(&self, surface: &WlSurface) -> WlSurface {
        let root = root_of(surface);
        let popup = self.popups.find_popup(&root);
        (popup.and_then(|popup| find_popup_root_surface(&popup).ok())).unwrap_or(root)
    }

    /// The output that a surface is on with the window or panel that it belongs to.
    fn output_with(&self, surface: &WlSurface) -> Option<Output> {
        let host = self.host_of(surface);
        match self.window_of(&host) {
            Some(id) => self.output_of(id).cloned(),
            None => self.panel_of(&host).map(|(output, _)| output),
        }
    }

    /// The screen a popup can use, relative to the geometry of its parent.
    fn room_for(&self, popup: &PopupKind) -> Option<Rect> {
        let root = find_popup_root_surface(popup).ok()?;
        let (origin, area) = if let Some(id) = self.window_of(&root) {
            let screen = self.shell.screens().get(self.shell.screen_of(id)?)?;
            (self.shell.contents(id)?.min(), screen.area)
        } else {
            let (output, panel) = self.panel_of(&root)?;
            let area = self.shell.screens()[self.screen_on(&output)?].area;
            let place = layer_map_for_output(&output).layer_geometry(&panel)?;
            (area.min() + place.loc.into(), area)
        };
        let parent = origin + get_popup_toplevel_coords(popup).into();
        Some(area.translated(-parent))
    }

    /// Keeps a menu on the screen its parent is on.
    fn unconstrain(&self, popup: &PopupSurface) {
        if let Some(room) = self.room_for(&PopupKind::Xdg(popup.clone())) {
            popup.with_pending_state(|state| {
                state.geometry = state.positioner.get_unconstrained_geometry(room.into());
            });
        }
    }

    /// Puts what an input method has to say next to the text being typed.
    fn place_beside_text(&self, popup: &InputMethodPopup) {
        let kind = PopupKind::from(popup.clone());
        let Some(room) = self.room_for(&kind) else {
            return;
        };
        // Relative to the surface, unlike the positions of other popups.
        let room = room.translated(kind.geometry().loc.into());
        let text = Rect::from(popup.text_input_rectangle());
        let size = bbox_from_surface_tree(popup.wl_surface(), (0, 0)).size;
        let place = text.note(size.into(), room).min();
        popup.set_location(Point::<f64, Logical>::from(place).to_i32_round());
    }
}

fn wants_to_float(toplevel: &ToplevelSurface) -> bool {
    let fixed_size = with_states(toplevel.wl_surface(), |states| {
        let mut state = states.cached_state.get::<SurfaceCachedState>();
        let (min, max) = (state.current().min_size, state.current().max_size);
        min == max && min.w > 0 && min.h > 0
    });
    toplevel.parent().is_some() || fixed_size
}

/// Tells a window which output it is on, and so at which scale to draw.
pub fn announce_output(window: &Window, output: &Output, outputs: &[Output]) {
    window.with_surfaces(|surface, states| {
        for other in outputs.iter().filter(|other| *other != output) {
            other.leave(surface);
        }
        output.enter(surface);
        announce_scale_to(surface, states, output);
    });
}

/// The same for a single surface and everything on it.
pub fn announce_output_to(root: &WlSurface, output: &Output) {
    with_surfaces_surface_tree(root, |surface, states| {
        output.enter(surface);
        announce_scale_to(surface, states, output);
    });
}

/// How far a program has moved what a surface shows since the last time somebody asked.
fn take_shift(surface: &WlSurface) -> Point<i32, Logical> {
    with_states(surface, |states| {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        attributes.current().buffer_delta.take().unwrap_or_default()
    })
}

pub fn announce_scale(surface: &WlSurface, output: &Output) {
    with_states(surface, |states| announce_scale_to(surface, states, output));
}

fn announce_scale_to(surface: &WlSurface, states: &SurfaceData, output: &Output) {
    let scale = output.current_scale();
    let transform = output.current_transform();
    send_surface_state(surface, states, scale.integer_scale(), transform);
    with_fractional_scale(states, |fractional| {
        fractional.set_preferred_scale(scale.fractional_scale());
    });
}

impl BufferHandler for Aura {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for Aura {
    fn shm_state(&self) -> &ShmState {
        &self.protocols.shm
    }
}

impl Aura {
    /// Like `recommend_buffers`, for a program that has just begun to ask.
    fn recommend_buffers_to(&mut self, surface: &WlSurface) {
        if let Some(id) = self.window_of(&root_of(surface))
            && self.backend.feedback_for(id).is_some()
        {
            self.recommend_buffers(id);
        }
    }

    /// Tells a program which buffers suit its window now. Has to be called when the window
    /// begins or stops to cover a screen.
    pub fn recommend_buffers(&mut self, id: WindowId) {
        let feedback = self.backend.feedback_for(id);
        let Some(feedback) = feedback.or_else(|| self.protocols.buffers.clone()) else {
            return;
        };
        let Some(root) = self.apps.get(&id).and_then(App::surface) else {
            return;
        };
        with_surface_tree_downward(
            &root,
            (),
            |_, _, ()| TraversalAction::DoChildren(()),
            |_, states, ()| {
                if let Some(surface) = SurfaceDmabufFeedbackState::from_states(states) {
                    surface.set_feedback(&feedback);
                }
            },
            |_, _, ()| true,
        );
    }
}

impl DmabufHandler for Aura {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.protocols.dmabuf
    }

    fn new_surface_feedback(
        &mut self,
        surface: &WlSurface,
        _global: &DmabufGlobal,
    ) -> Option<DmabufFeedback> {
        // Smithay holds on to the surface until this returns. Whoever looks at it here waits
        // for ever, so the program first hears what suits every window.
        let surface = surface.clone();
        (self.event_loop).insert_idle(move |state| state.recommend_buffers_to(&surface));
        None
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        match self.backend.renderer().import_dmabuf(&dmabuf, None) {
            Ok(_) => {
                // Only what is known to come from this GPU goes to a screen without a copy.
                dmabuf.set_node(self.backend.gpu());
                // Fails only if the client is already gone.
                drop(notifier.successful::<Self>());
            }
            Err(_) => notifier.failed(),
        }
    }
}

impl FractionalScaleHandler for Aura {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let output = self.output_with(&surface);
        if let Some(output) = output.as_ref().or(self.active_output()) {
            announce_scale(&surface, output);
        }
    }
}

impl OutputHandler for Aura {
    fn output_bound(&mut self, output: Output, bound: WlOutput) {
        self.introduce_output(&output, &bound);
        self.introduce_output_to_docks(&output, &bound);
    }
}

// --- windows ----------------------------------------------------------------

impl XdgShellHandler for Aura {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.protocols.xdg_shell
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let window = Window::new_wayland_window(surface);
        self.unmapped.push(window.into());
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.unmapped
            .retain(|newcomer| newcomer.window.toplevel() != Some(&surface));
        if let Some(id) = self.window_of(surface.wl_surface()) {
            self.close(id);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain(&surface);
        if let Err(err) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            warn!("cannot track a popup: {err}");
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain(&surface);
        surface.send_repositioned(token);
    }

    fn popup_destroyed(&mut self, _surface: PopupSurface) {
        self.needs_redraw = true;
    }

    fn grab(&mut self, surface: PopupSurface, seat: WlSeat, serial: Serial) {
        if self.lock.is_some() {
            return surface.send_popup_done();
        }
        let Some(seat) = Seat::<Self>::from_resource(&seat) else {
            return;
        };
        let kind = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        let Ok(mut grab) = (self.popups).grab_popup(root.clone(), kind, &seat, serial) else {
            return;
        };
        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());

        let previous = grab.previous_serial().unwrap_or(serial);
        let foreign_pointer_grab =
            pointer.is_grabbed() && !pointer.has_grab(serial) && !pointer.has_grab(previous);
        if foreign_pointer_grab {
            grab.ungrab(PopupUngrabStrategy::All);
            return;
        }
        keyboard.set_focus(self, grab.current_grab(), serial);
        keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        let before = self.menu.take();
        self.menu = Some(Menu {
            grab,
            serial,
            root,
            panel: before.map_or_else(|| self.demanding_panel(), |menu| menu.panel),
        });
    }

    fn move_request(&mut self, surface: ToplevelSurface, _seat: WlSeat, serial: Serial) {
        self.grab_for_client(&surface, serial, Purpose::Drag);
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _seat: WlSeat,
        serial: Serial,
        edges: ResizeEdge,
    ) {
        self.grab_for_client(&surface, serial, Purpose::Resize(sides_of(edges)));
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, output: Option<WlOutput>) {
        // It is how a presentation gets to the projector.
        let output = output.and_then(|output| self.output_behind(&output));
        let mut is_elsewhere = false;
        if let Some(index) = self.unmapped_index(surface.wl_surface()) {
            self.unmapped[index].wanted_on = output;
        } else if let Some(id) = self.window_of(surface.wl_surface())
            && let Some(screen) = output.and_then(|output| self.screen_on(&output))
        {
            let interrupted = self.shell.interrupted_by(id, screen);
            let is_own = |other| self.is_of_program(surface.wl_surface(), other);
            if may_interrupt(interrupted, just_used(self.used, self.now()), is_own) {
                is_elsewhere = self.shell.move_to_screen(id, screen);
            }
        }
        self.request_fullscreen(&surface, true);
        if is_elsewhere {
            self.bring_cursor();
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.request_fullscreen(&surface, false);
    }

    /// It can be seen on a tab even if the window cannot.
    fn title_changed(&mut self, surface: ToplevelSurface) {
        let id = self.window_of(surface.wl_surface());
        if let Some(window) = id.and_then(|id| self.shell.window(id)) {
            self.needs_redraw |= window.tabs().iter().any(|id| self.is_in_sight(*id));
        }
        self.check_rules();
    }

    fn app_id_changed(&mut self, _surface: ToplevelSurface) {
        self.check_rules();
    }

    fn parent_changed(&mut self, _surface: ToplevelSurface) {
        self.check_rules();
        self.check_dialogs();
    }

    /// Makes the window as large as if it was the only tile, as the key for that does. Many
    /// programs ask for this when they start, because they were large the last time. That
    /// would hide the other tiles, so somebody has to have used the window just before.
    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.request_maximized(&surface, true);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.request_maximized(&surface, false);
    }
}

fn sides_of(edges: ResizeEdge) -> Edges {
    let across = match edges {
        ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft => Some(Side::Left),
        ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight => Some(Side::Right),
        _ => None,
    };
    let down = match edges {
        ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight => Some(Side::Top),
        ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight => Some(Side::Bottom),
        _ => None,
    };
    [across, down]
}

/// The window that somebody has used last, if its program can still mean that.
fn just_used(used: Option<(WindowId, f64)>, now: f64) -> Option<WindowId> {
    used.filter(|(_, at)| now - at < USED).map(|(id, _)| id)
}

/// Whether a program may take a window to where another one is in use. Whoever works there
/// with another program would type into this one. But if they have only just used this one,
/// it is what they are waiting for, and the mouse has gone ahead.
fn may_interrupt(
    interrupted: Option<WindowId>,
    just_used: Option<WindowId>,
    is_own: impl Fn(WindowId) -> bool,
) -> bool {
    interrupted.is_none_or(&is_own) || just_used.is_some_and(is_own)
}

impl Aura {
    fn request_maximized(&mut self, surface: &ToplevelSurface, is_wanted: bool) {
        if let Some(id) = self.window_of(surface.wl_surface()) {
            let is_used = just_used(self.used, self.now()) == Some(id);
            if is_used && !self.shell.is_fullscreen_to_program(id) {
                self.shell
                    .set_fullscreen(id, is_wanted.then_some(FullscreenKind::Pseudo));
                self.describe(id);
                self.needs_redraw = true;
            }
        }
        // The protocol wants an answer in any case.
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn request_fullscreen(&mut self, surface: &ToplevelSurface, fullscreen: bool) {
        if let Some(id) = self.window_of(surface.wl_surface()) {
            let kind = fullscreen.then_some(self.config.layout.fullscreen);
            self.shell.request_fullscreen(id, kind);
            self.describe(id);
            self.needs_redraw = true;
        } else {
            surface.with_pending_state(|state| match fullscreen {
                true => state.states.set(State::Fullscreen),
                false => state.states.unset(State::Fullscreen),
            });
        }
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }
}

/// Windows get their border from us, so clients should not draw another one.
impl XdgDecorationHandler for Aura {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| state.decoration_mode = Some(Mode::ServerSide));
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, _mode: Mode) {
        XdgDecorationHandler::new_decoration(self, toplevel);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        XdgDecorationHandler::new_decoration(self, toplevel);
    }
}

/// The same for programs that only know the older protocol, above all those that use GTK.
/// Whoever draws a title bar all the same is not told otherwise, or that would go on forever.
impl KdeDecorationHandler for Aura {
    fn kde_decoration_state(&self) -> &KdeDecorationState {
        &self.protocols.kde_decoration
    }
}

impl XdgActivationHandler for Aura {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.protocols.activation
    }

    /// Only a client that is being used may pass the focus on. Others may call for attention.
    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        self.protocols.forget_old_tokens();
        let is_used = data.serial.is_some_and(|(serial, _)| {
            (self.keyboard.last_enter()).is_some_and(|enter| serial.is_no_older_than(&enter))
        });
        if !is_used {
            data.user_data.insert_if_missing_threadsafe(|| OnlyCalls);
        }
        true
    }

    fn request_activation(
        &mut self,
        _token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        let may_show = is_recent(&data) && data.user_data.get::<OnlyCalls>().is_none();
        if let Some(id) = self.window_of(&surface) {
            if !may_show {
                return self.call_for(id);
            }
            let focused = self.shell.focused();
            self.shell.show(id);
            if focused != Some(id) {
                self.bring_cursor();
            }
            self.needs_redraw = true;
        } else if let Some(index) = self.unmapped_index(&surface) {
            self.unmapped[index].is_awaited |= may_show;
        }
    }
}

/// Marks a token that somebody got who was not being used.
struct OnlyCalls;

fn is_recent(token: &XdgActivationTokenData) -> bool {
    token.timestamp.elapsed().as_secs() < ACTIVATION_LIFETIME
}

impl Protocols {
    /// What a program needs to show its window to the user, who has just started
    /// it.
    pub fn invitation(&mut self) -> String {
        self.forget_old_tokens();
        let (token, _) = self.activation.create_external_token(None);
        token.to_string()
    }

    fn forget_old_tokens(&mut self) {
        self.activation.retain_tokens(|_, data| is_recent(data));
    }
}

// --- panels -----------------------------------------------------------------

impl WlrLayerShellHandler for Aura {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.protocols.layer_shell
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        output: Option<WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let output = match &output {
            Some(output) => self.output_behind(output),
            None => self.active_output().cloned(),
        };
        let Some(output) = output else {
            return surface.send_close();
        };
        info!("opening a panel called {namespace:?}");
        let panel = LayerSurface::new(surface, namespace);
        if let Err(err) = layer_map_for_output(&output).map_layer(&panel) {
            warn!("cannot show a panel: {err}");
        }
    }

    fn new_popup(&mut self, _parent: WlrLayerSurface, popup: PopupSurface) {
        self.unconstrain(&popup);
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        (self.hidden_panels).retain(|(_, panel)| *panel.layer_surface() != surface);
        for output in self.outputs.clone() {
            let mut panels = layer_map_for_output(&output);
            let panel = panels
                .layers()
                .find(|panel| *panel.layer_surface() == surface)
                .cloned();
            if let Some(panel) = panel {
                panels.unmap_layer(&panel);
                drop(panels);
                self.arrange_panels(&output);
            }
        }
    }
}

// --- input ------------------------------------------------------------------

impl SeatHandler for Aura {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.protocols.seat
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(|surface| self.display.get_client(surface.id()).ok());
        set_data_device_focus(&self.display, seat, client.clone());
        set_primary_focus(&self.display, seat, client);
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor.image = image;
        self.needs_redraw = true;
    }

    fn led_state_changed(&mut self, _seat: &Seat<Self>, leds: smithay::input::keyboard::LedState) {
        self.backend.show_leds(leds);
    }
}

impl TabletSeatHandler for Aura {
    fn tablet_tool_image(&mut self, _pen: &TabletToolDescriptor, image: CursorImageStatus) {
        if self.pen.is_theirs() {
            self.cursor.pen = Some(image);
            self.needs_redraw = true;
        }
    }
}

/// A window may belong to one of another program, such as the dialog of a portal.
impl XdgForeignHandler for Aura {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.protocols.foreign
    }
}

impl InputMethodHandler for Aura {
    fn new_popup(&mut self, surface: InputMethodPopup) {
        self.place_beside_text(&surface);
        if let Err(err) = self.popups.track_popup(PopupKind::from(surface)) {
            warn!("cannot track an input method popup: {err}");
        }
    }

    fn popup_repositioned(&mut self, surface: InputMethodPopup) {
        self.place_beside_text(&surface);
        self.needs_redraw = true;
    }

    fn dismiss_popup(&mut self, surface: InputMethodPopup) {
        let popup = PopupKind::from(surface);
        if let Ok(root) = find_popup_root_surface(&popup) {
            // Fails only if the root is already gone, and the popup with it.
            let _ = PopupManager::dismiss_popup(&root, &popup);
        }
        self.needs_redraw = true;
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        let window = self.window_of(parent);
        window
            .and_then(|id| self.apps.get(&id)?.window.as_ref())
            .map(|window| window.geometry())
            .or_else(|| self.popups.find_popup(parent).map(|popup| popup.geometry()))
            .unwrap_or_default()
    }
}

// --- clipboard, drag and drop -----------------------------------------------

impl SelectionHandler for Aura {
    type SelectionUserData = ();
}

impl DataDeviceHandler for Aura {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.protocols.data_device
    }
}

impl ClientDndGrabHandler for Aura {
    fn started(
        &mut self,
        source: Option<WlDataSource>,
        icon: Option<WlSurface>,
        _seat: Seat<Self>,
    ) {
        self.tear_offs.start(source.as_ref());
        self.pick_up_attached();
        self.drag_icon = icon.map(|surface| {
            if let Some(output) = self.active_output() {
                announce_output_to(&surface, output);
            }
            DragIcon {
                offset: take_shift(&surface),
                surface,
            }
        });
        self.linger.is_on = true;
        self.needs_redraw = true;
    }

    fn dropped(&mut self, _target: Option<WlSurface>, _validated: bool, _seat: Seat<Self>) {
        self.end_tear_off();
        self.drag_icon = None;
        self.linger = Linger::default();
        self.needs_redraw = true;
    }
}

impl ServerDndGrabHandler for Aura {}

impl PrimarySelectionHandler for Aura {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.protocols.primary_selection
    }
}

impl wlr_data_control::DataControlHandler for Aura {
    fn data_control_state(&self) -> &wlr_data_control::DataControlState {
        &self.protocols.wlr_data_control
    }
}

impl ext_data_control::DataControlHandler for Aura {
    fn data_control_state(&self) -> &ext_data_control::DataControlState {
        &self.protocols.ext_data_control
    }
}

smithay::delegate_compositor!(Aura);
smithay::delegate_shm!(Aura);
smithay::delegate_dmabuf!(Aura);
smithay::delegate_single_pixel_buffer!(Aura);
smithay::delegate_viewporter!(Aura);
smithay::delegate_fractional_scale!(Aura);
smithay::delegate_output!(Aura);
smithay::delegate_xdg_shell!(Aura);
smithay::delegate_xdg_decoration!(Aura);
smithay::delegate_kde_decoration!(Aura);
smithay::delegate_xdg_activation!(Aura);
smithay::delegate_xdg_foreign!(Aura);
smithay::delegate_presentation!(Aura);
smithay::delegate_layer_shell!(Aura);
smithay::delegate_seat!(Aura);
smithay::delegate_cursor_shape!(Aura);
smithay::delegate_tablet_manager!(Aura);
smithay::delegate_pointer_gestures!(Aura);
smithay::delegate_pointer_constraints!(Aura);
smithay::delegate_relative_pointer!(Aura);
smithay::delegate_text_input_manager!(Aura);
smithay::delegate_input_method_manager!(Aura);
smithay::delegate_data_device!(Aura);
smithay::delegate_primary_selection!(Aura);
smithay::delegate_data_control!(Aura);
smithay::delegate_ext_data_control!(Aura);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::geom::Rect;
    use crate::shell::Shell;

    /// Two monitors: on the first one the slides and the notes for them, which belong to the
    /// same program, and on the second one a text that is in use.
    fn at_work() -> (Shell, [WindowId; 3]) {
        let mut shell = Shell::new(&Config::default());
        for (name, x) in [("A", 0.0), ("B", 1600.0)] {
            shell.add_screen(name.into(), Rect::new(x, 0.0, 1600.0, 900.0));
        }
        let mut open = |screen: usize| {
            shell.switch_to(shell.screens()[screen].workspace);
            shell.open(shell.active_cell(), None)
        };
        let windows = [open(0), open(0), open(1)];
        (shell, windows)
    }

    #[test]
    fn programs_do_not_interrupt_whoever_uses_another_one() {
        let (mut shell, [slides, notes, text]) = at_work();
        let may_present = |shell: &Shell, used| {
            let is_own = |id| [slides, notes].contains(&id);
            may_interrupt(
                shell.interrupted_by(slides, 1),
                just_used(used, 10.0),
                is_own,
            )
        };
        assert!(!may_present(&shell, None));
        assert!(!may_present(&shell, Some((text, 9.9))));
        // The mouse was faster than the program, and is over the text already.
        assert!(may_present(&shell, Some((slides, 9.5))));
        assert!(may_present(&shell, Some((notes, 9.5))));
        // That was long ago.
        assert!(!may_present(&shell, Some((slides, 10.0 - USED))));
        // Nobody works there, or only with the same program.
        shell.move_to_screen(notes, 1);
        assert!(may_present(&shell, None));
        shell.show(slides);
        assert!(may_present(&shell, Some((text, 9.9))));
    }
}
