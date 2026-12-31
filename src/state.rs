//! The state of the compositor and what keeps its parts in step.
//!
//! Events only ever change the state they are about. Afterwards
//! [`Aura::settle`] works out what follows from that for the focus and the
//! outputs, and [`Aura::advance`] does the same for the clients once per frame.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result};
use smithay::desktop::utils::{
    OutputPresentationFeedback, send_frames_surface_tree, take_presentation_feedback_surface_tree,
    under_from_surface_tree,
};
use smithay::desktop::{
    LayerSurface, PopupGrab, PopupManager, PopupUngrabStrategy, Window, WindowSurfaceType,
    layer_map_for_output,
};
use smithay::input::keyboard::{KeyboardHandle, Keycode, ModifiersState, XkbConfig};
use smithay::input::pointer::{CursorImageStatus, MotionEvent, PointerHandle};
use smithay::input::{Seat, SeatState};
use smithay::output::Output;
use smithay::reexports::calloop::channel::{self, Sender};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken};
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Display, DisplayHandle, Resource};
use smithay::utils::{
    Clock, IsAlive, Logical, Monotonic, Physical, Point, SERIAL_COUNTER, Serial, Size, Transform,
};
use smithay::wayland::compositor::{SurfaceData, with_states};
use smithay::wayland::keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState;
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::shell::wlr_layer::Layer;
use smithay::wayland::shell::xdg::{
    ToplevelSurface, XdgToplevelSurfaceData, XdgToplevelSurfaceRoleAttributes,
};
use smithay::wayland::socket::ListeningSocketSource;
use tracing::{debug, info, warn};

use crate::backend::{self, Backend};
use crate::bars::Bar;
use crate::binds::Bindings;
use crate::browse::Browse;
use crate::capture::Captures;
use crate::config::{self, Config, FullscreenKind};
use crate::docks::Dock;
use crate::gamma::Tint;
use crate::geom::{Rect, Vec2, vec2};
use crate::guide::Guide;
use crate::handlers::{
    ClientState, Plan, Protocols, announce_output, announce_output_to, is_mapped,
};
use crate::icons::Icons;
use crate::idle::Idle;
use crate::input::{HeldKey, Scrolling};
use crate::keys::Keys;
use crate::layouts::Layouts;
use crate::linger::Linger;
use crate::listing::Listing;
use crate::lock::Lock;
use crate::monitors::Arrangement;
use crate::notices::Notices;
use crate::pace::Pace;
use crate::panels::{Panels, is_demanding, shown_in};
use crate::pen::Pen;
use crate::physics::Impact;
use crate::power::Switch;
use crate::remote::Watcher;
use crate::render::cursor::Cursor;
use crate::render::{self, Magnifier, Mood, Picture, Stage};
use crate::rules::{Rule, StayAwake};
use crate::shell::{self, Floating, Outcome, Shell, WindowId};
use crate::signs::Sign;
use crate::sleep::Sleep;
use crate::sound::{Knock, Sound};
use crate::switcher::Switcher;
use crate::tear_off::TearOffs;
use crate::touch::Fingers;
use crate::wallpaper::{Painted, Wallpaper};
use crate::watch::Watch;
use crate::x11::X11;

/// How many windows a dialog may belong to, one above the other, before nobody looks further.
const GENERATIONS: usize = 8;

/// The client side of a window in the shell.
#[derive(Debug)]
pub struct App {
    /// `None` once the client is gone and only the picture is left.
    pub window: Option<Window>,
    pub picture: Picture,
    /// The output it was told to draw for, the scale of that, and how it is turned.
    draws_for: Option<(Output, f64, Transform)>,
    /// When it has asked for attention that it did not get yet.
    pub called_at: Option<f64>,
    /// How opaque a rule says it is.
    pub opacity: Option<f64>,
    /// Whether a rule says that programs get no pictures of it.
    pub is_private: bool,
    /// Whether it has not heard of its size, because it was busy with the one before.
    is_behind: bool,
    /// The keyboard layout that was used in it last.
    pub layout: u32,
    /// When the computer has to stay awake because of it.
    pub stay_awake: Option<StayAwake>,
}

/// A program that is on its way because somebody has pressed its key.
pub struct Awaited {
    pub app_id: String,
    pub since: f64,
    /// Whether it opens in the scratchpad.
    pub is_summoned: bool,
}

impl App {
    pub fn toplevel(&self) -> Option<&ToplevelSurface> {
        self.window.as_ref()?.toplevel()
    }

    pub fn surface(&self) -> Option<Cow<'_, WlSurface>> {
        self.window.as_ref()?.wl_surface()
    }

    pub fn is_urgent(&self) -> bool {
        self.called_at.is_some()
    }

    /// What the client calls the window, or itself.
    pub fn title(&self) -> String {
        let [app_id, title] = self.toplevel().map(names).unwrap_or_default();
        if title.is_empty() { app_id } else { title }
    }
}

/// What a client calls itself, and its window.
pub fn names(toplevel: &ToplevelSurface) -> [String; 2] {
    let names = with_role(toplevel, |role| {
        [&role.app_id, &role.title].map(|name| name.clone().unwrap_or_default())
    });
    names.unwrap_or_default()
}

/// Looks at everything that Smithay knows about a window.
pub fn with_role<T>(
    toplevel: &ToplevelSurface,
    look: impl FnOnce(&XdgToplevelSurfaceRoleAttributes) -> T,
) -> Option<T> {
    with_states(toplevel.wl_surface(), |states| {
        let role = states.data_map.get::<XdgToplevelSurfaceData>();
        role.and_then(|role| role.lock().ok())
            .map(|role| look(&role))
    })
}

/// A window that has nothing to show yet.
#[derive(Debug)]
pub struct Newcomer {
    pub window: Window,
    /// Whether the user is waiting for it, so that it may take them along to
    /// wherever it opens.
    pub is_awaited: bool,
    /// Where it wants to be fullscreen, if it has said so.
    pub wanted_on: Option<Output>,
}

impl From<Window> for Newcomer {
    fn from(window: Window) -> Self {
        Self {
            window,
            is_awaited: false,
            wanted_on: None,
        }
    }
}

pub struct Aura {
    pub display: DisplayHandle,
    pub event_loop: LoopHandle<'static, Self>,
    pub stop: LoopSignal,
    /// What clients find in `$WAYLAND_DISPLAY`.
    pub socket: OsString,
    pub x11: Option<X11>,
    pub clock: Clock<Monotonic>,

    pub config: Config,
    config_path: PathBuf,
    pub watch: Watch,
    pub notices: Notices,

    pub shell: Shell,
    pub apps: BTreeMap<WindowId, App>,
    pub unmapped: Vec<Newcomer>,
    /// Panels that show nothing at the moment, and where they were.
    pub hidden_panels: Vec<(Output, LayerSurface)>,
    pub panels: Panels,
    pub popups: PopupManager,
    pub outputs: Vec<Output>,
    /// By the name of the output, which may be gone before the thread that works for it.
    pub wallpapers: BTreeMap<String, Wallpaper>,
    /// Takes wallpapers from the threads that make them.
    pub painter: Sender<Painted>,
    pub icons: Icons,
    /// Hides everything above and keeps input away from it.
    pub lock: Option<Lock>,
    /// When a program has locked the screen last.
    pub last_locked: Option<f64>,
    pub captures: Captures,
    pub bars: Vec<Bar>,
    pub docks: Vec<Dock>,
    /// Who makes the colours of an output warmer.
    pub tints: Vec<Tint>,
    pub switches: Vec<Switch>,
    pub listing: Listing,
    /// Programs that hear about every change.
    pub watchers: Vec<Watcher>,
    pub idle: Idle,
    pub sleep: Sleep,
    pub keys: Keys,
    pub switcher: Switcher,
    pub guide: Guide,

    pub seat: Seat<Self>,
    pub keyboard: KeyboardHandle<Self>,
    pub pointer: PointerHandle<Self>,
    pub cursor: Cursor,
    pub sound: Sound,
    /// What is being dragged from one client to another.
    pub drag_icon: Option<DragIcon>,
    pub arrangement: Arrangement,
    pub linger: Linger,
    pub tear_offs: TearOffs,
    /// The menu that is open, if it holds on to the keyboard and the pointer.
    pub menu: Option<Menu>,
    /// A panel that was clicked and wants to be typed into.
    pub focused_layer: Option<LayerSurface>,
    /// The surface under the cursor, and where its corner is.
    pub pointer_focus: Option<(WlSurface, Point<f64, Logical>)>,
    /// When fingers on a touchpad that carry a window moved last.
    pub carried_by_fingers: Option<f64>,
    /// Whether a program hears of the fingers that move on a touchpad together.
    pub passes_swipe: bool,
    /// The app id of a window that will belong to the scratchpad, and since when it is
    /// awaited.
    pub awaited: Option<Awaited>,
    /// When a program has rung the last time.
    pub last_ring: f64,
    /// What fingers do that go through the workspaces.
    pub browses: Option<Browse>,
    /// The same if something is bound to them.
    pub sign: Option<Sign>,
    /// Those on a touchscreen.
    pub fingers: Fingers,
    pub pen: Pen,
    pub layouts: Layouts,
    pub bindings: Bindings,
    pub pace: Pace,
    pub magnifier: Magnifier,
    /// The window in which somebody has pressed a button or a key last, and when.
    pub used: Option<(WindowId, f64)>,
    /// When the mouse or the touchpad was used last, and whether something waits for the
    /// cursor to have rested long enough.
    pub moved: f64,
    pub awaits_rest: bool,
    pub scrolling: Scrolling,
    /// The key that repeats because it is held.
    pub held_key: Option<HeldKey>,
    /// Keys whose press was a binding, so clients must not see the release.
    pub captured_keys: HashSet<Keycode>,
    /// Buttons of the mouse that no program hears of until they come up.
    pub captured_buttons: HashSet<u32>,

    pub backend: Backend,
    pub stage: Stage,
    pub needs_redraw: bool,
    /// When the animation got to, unless nothing is moving.
    animated_until: Option<Duration>,

    pub protocols: Protocols,
}

pub struct Menu {
    pub grab: PopupGrab<Aura>,
    pub serial: Serial,
    /// The window or panel it belongs to.
    pub root: WlSurface,
    /// The panel that had the keyboard to itself when the menu was opened.
    pub panel: Option<LayerSurface>,
}

/// What is at some point of the screen.
#[derive(Debug, Default)]
pub struct Under {
    /// The surface there and its position.
    pub surface: Option<(WlSurface, Point<f64, Logical>)>,
    /// The window that is shown there.
    pub window: Option<WindowId>,
    /// The window whose tab is there.
    pub tab: Option<WindowId>,
    pub layer: Option<LayerSurface>,
}

/// Has `act` called with everything that a thread sends from now on.
pub fn hear_from_thread<T: 'static>(
    events: &LoopHandle<'static, Aura>,
    act: fn(&mut Aura, T),
) -> Result<Sender<T>> {
    let (sender, sent) = channel::channel();
    events
        .insert_source(sent, move |event, _, state| {
            if let channel::Event::Msg(message) = event {
                act(state, message);
            }
        })
        .map_err(|err| err.error)?;
    Ok(sender)
}

/// Lets programs connect, and hears what they want. Returns the name of the socket.
fn open_door(events: &LoopHandle<'static, Aura>, display: Display<Aura>) -> Result<OsString> {
    let listener = ListeningSocketSource::new_auto().context("cannot listen for clients")?;
    let socket = listener.socket_name().to_owned();
    events
        .insert_source(listener, |stream, _, state| {
            let client = Arc::new(ClientState::default());
            if let Err(err) = state.display.insert_client(stream, client) {
                warn!("cannot accept a client: {err}");
            }
        })
        .map_err(|err| err.error)?;
    events
        .insert_source(
            Generic::new(display, Interest::READ, Mode::Level),
            |_, display, state| {
                // SAFETY: the display is not dropped here.
                unsafe { display.get_mut() }.dispatch_clients(state)?;
                Ok(PostAction::Continue)
            },
        )
        .map_err(|err| err.error)?;
    Ok(socket)
}

impl Aura {
    pub fn new(
        event_loop: &mut EventLoop<'static, Self>,
        config: Config,
        config_path: PathBuf,
        mut backend: Backend,
    ) -> Result<Self> {
        let display = Display::<Self>::new().context("cannot create a Wayland display")?;
        let handle = display.handle();
        handle.set_default_max_buffer_size(PATIENCE);
        let events = event_loop.handle();

        let socket = open_door(&events, display)?;
        events
            .insert_source(Timer::from_duration(HIDDEN_FRAME), |_, _, state| {
                state.send_hidden_frames();
                TimeoutAction::ToDuration(HIDDEN_FRAME)
            })
            .map_err(|err| err.error)?;

        let painter = hear_from_thread(&events, Self::hang_wallpaper)?;
        let finder = hear_from_thread(&events, Self::hang_icon)?;

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&handle, "seat0");
        let wanted = config.input.keyboard.or_system();
        let keyboard = seat
            .add_keyboard(
                xkb(&wanted),
                wanted.repeat_delay.into(),
                wanted.repeat_rate.into(),
            )
            .or_else(|err| {
                warn!("cannot use the configured keyboard layout: {err}");
                seat.add_keyboard(XkbConfig::default(), 300, 30)
            })
            .context("cannot load a keyboard layout")?;
        set_num_lock(&keyboard, wanted.num_lock);
        let pointer = seat.add_pointer();
        let protocols = Protocols::new(&handle, &mut backend, seat_state);
        (protocols.pastes_with_middle).store(config.input.middle_click_paste, Ordering::Relaxed);
        let clock = Clock::new();
        let now = Duration::from(clock.now()).as_secs_f64();
        let idle = Idle::new(&handle, events.clone(), now);
        let keys = Keys::new(KeyboardShortcutsInhibitState::new::<Self>(&handle));
        let captures = Captures::new(&handle, &mut backend);
        let listing = Listing::new(&handle);

        let stage = Stage::new(backend.renderer())?;
        render::prepare_tabs(&config.theme);
        let panels = Panels::new(config.physics.clone());
        info!("clients can connect to {}", socket.display());
        let mut state = Self {
            display: handle,
            event_loop: events,
            stop: event_loop.get_signal(),
            socket,
            x11: None,
            clock,
            shell: Shell::new(&config),
            cursor: Cursor::new(&config.cursor),
            sound: Sound::default(),
            config,
            config_path,
            watch: Watch::default(),
            notices: Notices::default(),
            apps: BTreeMap::new(),
            unmapped: Vec::new(),
            hidden_panels: Vec::new(),
            panels,
            popups: PopupManager::default(),
            outputs: Vec::new(),
            wallpapers: BTreeMap::new(),
            painter,
            icons: Icons::new(finder),
            lock: None,
            last_locked: None,
            captures,
            bars: Vec::new(),
            docks: Vec::new(),
            listing,
            tints: Vec::new(),
            switches: Vec::new(),
            watchers: Vec::new(),
            idle,
            sleep: Sleep::default(),
            keys,
            switcher: Switcher::default(),
            guide: Guide::default(),
            seat,
            keyboard,
            pointer,
            drag_icon: None,
            arrangement: Arrangement::default(),
            linger: Linger::default(),
            tear_offs: TearOffs::default(),
            menu: None,
            focused_layer: None,
            pointer_focus: None,
            carried_by_fingers: None,
            passes_swipe: false,
            awaited: None,
            last_ring: f64::NEG_INFINITY,
            browses: None,
            sign: None,
            fingers: Fingers::default(),
            pen: Pen::default(),
            layouts: Layouts::default(),
            bindings: Bindings::default(),
            pace: Pace::default(),
            magnifier: Magnifier::default(),
            used: None,
            moved: 0.0,
            awaits_rest: false,
            scrolling: Scrolling::default(),
            held_key: None,
            captured_keys: HashSet::new(),
            captured_buttons: HashSet::new(),
            backend,
            stage,
            needs_redraw: true,
            animated_until: None,
            protocols,
        };
        state.look_at_layouts();
        Ok(state)
    }

    /// Does something once, some time later. Without an answer it will never happen.
    pub fn after(
        &self,
        delay: Duration,
        act: impl FnOnce(&mut Self) + 'static,
    ) -> Option<RegistrationToken> {
        let mut act = Some(act);
        let timer =
            (self.event_loop).insert_source(Timer::from_duration(delay), move |_, _, state| {
                if let Some(act) = act.take() {
                    act(state);
                }
                TimeoutAction::Drop
            });
        timer
            .inspect_err(|err| warn!("cannot do something later: {err}"))
            .ok()
    }

    /// Seconds on the clock that everything in the shell is measured by.
    pub fn now(&self) -> f64 {
        Duration::from(self.clock.now()).as_secs_f64()
    }

    /// The same for the timestamp of an event, which is in ms and wraps around.
    pub fn time_of(&self, event: u32) -> f64 {
        let now = Duration::from(self.clock.now());
        let age = (now.as_millis() as u32).wrapping_sub(event) as i32;
        now.as_secs_f64() - f64::from(age.clamp(0, 1000)) / 1000.0
    }

    /// The time that goes with events to clients.
    pub fn milliseconds(&self) -> u32 {
        Duration::from(self.clock.now()).as_millis() as u32
    }

    // --- outputs -----------------------------------------------------------

    pub fn add_output(&mut self, output: Output) {
        info!("new output {}", output.name());
        self.shell.add_screen(output.name(), area(&output));
        self.choose_wallpaper(&output);
        self.outputs.push(output);
        self.needs_redraw = true;
    }

    pub fn remove_output(&mut self, output: &Output) {
        info!("output {} is gone", output.name());
        self.shell.remove_screen(&output.name());
        self.outputs.retain(|other| other != output);
        let hidden = self.hidden_panels.extract_if(.., |(on, _)| on == output);
        let hidden: Vec<_> = hidden.map(|(_, panel)| panel).collect();
        for panel in layer_map_for_output(output).layers().chain(&hidden) {
            // Or a launcher would wait forever for keys that go elsewhere.
            panel.layer_surface().send_close();
        }
        if let Some(lock) = &mut self.lock {
            lock.remove_output(output);
        }
        self.captures.remove_output(output);
        self.remove_tint(output);
        self.take_down_wallpaper(output);
        self.stage.forget(output);
        self.needs_redraw = true;
    }

    /// Has to be called when the mode, the scale or the position of an output changes.
    pub fn arrange_output(&mut self, output: &Output) {
        self.arrange_panels(output);
        for panel in layer_map_for_output(output).layers() {
            // Not every one of them gets another size and draws again because of that.
            announce_output_to(panel.wl_surface(), output);
        }
        if let Some(lock) = &self.lock {
            lock.arrange(output, area(output));
        }
        self.captures.update_output(output);
        self.choose_wallpaper(output);
    }

    /// Has to be called when a panel on an output changes. The clock in a bar does that
    /// all the time, so this only concerns what panels take away from the windows.
    pub fn arrange_panels(&mut self, output: &Output) {
        let area = area(output);
        let mut panels = layer_map_for_output(output);
        panels.arrange();
        let usable = Rect::from(panels.non_exclusive_zone()).translated(area.min());
        self.shell.update_screen(&output.name(), area, usable);
        self.needs_redraw = true;
    }

    /// The output that shows a screen of the shell.
    pub fn output_on(&self, screen: usize) -> Option<&Output> {
        self.output_named(&self.shell.screens().get(screen)?.name)
    }

    pub fn output_named(&self, name: &str) -> Option<&Output> {
        self.outputs.iter().find(|output| output.name() == name)
    }

    /// The output that a program means, unless that has been unplugged in the meantime.
    pub fn output_behind(&self, object: &WlOutput) -> Option<Output> {
        Output::from_resource(object).filter(|output| self.outputs.contains(output))
    }

    /// The other way round.
    pub fn screen_on(&self, output: &Output) -> Option<usize> {
        self.shell.screen_named(&output.name())
    }

    /// The output new things should appear on.
    pub fn active_output(&self) -> Option<&Output> {
        let location = self.pointer.current_location();
        self.output_on(self.shell.screen_at(location.into())?)
    }

    /// The output a window is on, or would be if its workspace were visible.
    pub fn output_of(&self, id: WindowId) -> Option<&Output> {
        self.output_on(self.shell.screen_of(id)?)
    }

    // --- windows -----------------------------------------------------------

    /// Has to be called when somebody lets go of what they have pressed in a window.
    pub fn is_still_used(&mut self) {
        self.used = self.used.map(|(id, _)| (id, self.now()));
    }

    /// Whether a surface is one of the program that a window belongs to.
    pub fn is_of_program(&self, surface: &WlSurface, id: WindowId) -> bool {
        let own = self.apps.get(&id).and_then(App::surface);
        own.is_some_and(|own| surface.id().same_client_as(&own.id()))
    }

    pub fn window_of(&self, root: &WlSurface) -> Option<WindowId> {
        let is_root = |app: &App| app.surface().is_some_and(|surface| *surface == *root);
        (self.apps.iter()).find_map(|(id, app)| is_root(app).then_some(*id))
    }

    /// Whether somebody could be looking at a window right now, even if only for as long as
    /// it takes to get past it.
    pub fn is_in_sight(&self, id: WindowId) -> bool {
        let is_covered = |window: &shell::Window| window.is_covered();
        self.lock.is_none()
            && self.shell.is_around(id)
            && !self.shell.window(id).is_some_and(is_covered)
    }

    /// Whether somebody sees a window, on a screen, in a list or in a call that shares it.
    pub fn is_watched(&self, id: WindowId) -> bool {
        let is_shown = self.captures.are_of(id) || self.switcher.pictures(id);
        self.is_in_sight(id) || (self.lock.is_none() && is_shown)
    }

    /// Shows a window that has just drawn its first picture.
    pub fn open(&mut self, newcomer: Newcomer, plan: &Plan) {
        let Newcomer {
            window, is_awaited, ..
        } = newcomer;
        let toplevel = window.toplevel();
        let [app_id, _] = toplevel.map(names).unwrap_or_default();
        info!("opening a window of {app_id:?}");
        // It may want another size than the one it was asked for. If it was not
        // asked yet, that happens once it is open.
        let told = toplevel.and_then(|toplevel| toplevel.current_state().size);
        let size = plan.size.filter(|size| told != Some(*size));
        let size = size.unwrap_or_else(|| window.geometry().size);
        let size = self.shell.with_border(size.into());
        let spot = plan.spot;
        let floating = plan.floats.then_some(Floating { size, spot });
        let held_at = toplevel.and_then(|toplevel| self.tear_offs.held_at(toplevel));
        if let Some(held_at) = held_at {
            // The border goes around what the program knows of.
            let held_at = held_at + self.shell.with_border(Vec2::ZERO) * 0.5;
            let cursor = self.pointer.current_location().into();
            // Whatever the rules say, the hand is here.
            let (cell, now) = (self.shell.active_cell(), self.now());
            let id = (self.shell).open_in_hand(cell, size, plan.floats, held_at, cursor, now);
            self.enter(id, window, plan.opacity);
            return self.introduce_kin(id);
        }
        let over = plan.over.filter(|_| floating.is_none());
        let id = (over.and_then(|other| self.shell.open_over(other)))
            .unwrap_or_else(|| self.shell.open(plan.cell, floating));
        let kind = Some(self.config.layout.fullscreen);
        match (plan.fullscreen, plan.asks_for_fullscreen) {
            (true, true) => self.shell.request_fullscreen(id, kind),
            (true, false) => self.shell.set_fullscreen(id, kind),
            (false, _) => {}
        }
        if plan.is_summoned {
            self.shell.give_own_key(id);
        }
        self.awaited.take_if(|awaited| awaited.app_id == app_id);
        if plan.sticky {
            self.shell.make_sticky(id);
        }
        let is_elsewhere = is_awaited && self.shell.show(id);
        self.enter(id, window, plan.opacity);
        if is_awaited {
            self.close_menu();
        }
        if is_elsewhere {
            self.bring_cursor();
        }
        self.needs_redraw = true;
    }

    /// Keeps what belongs to a window that has just got its place.
    fn enter(&mut self, id: WindowId, window: Window, opacity: Option<f64>) {
        if let Some(output) = self.output_of(id) {
            announce_output(&window, output, &self.outputs);
        }
        self.apps.insert(
            id,
            App {
                window: Some(window),
                picture: Picture::default(),
                draws_for: None,
                called_at: None,
                opacity,
                is_private: false,
                is_behind: false,
                layout: 0,
                stay_awake: None,
            },
        );
        self.check_rules();
        self.check_dialogs();
        if self.shell.focused() == Some(id) {
            self.focused_layer = None;
        }
        self.needs_redraw = true;
    }

    /// Applies the rules that do not only count when a window opens. Has to be called when
    /// one is called something else, because a browser calls it after the page.
    pub fn check_rules(&mut self) {
        let rule = |toplevel: &ToplevelSurface| {
            let [app_id, title] = names(toplevel);
            Rule::combined(&self.config.rule, &app_id, &title)
        };
        let is_private = |toplevel: &ToplevelSurface| rule(toplevel).private == Some(true);
        // A dialog belongs to its window in this as well.
        let family = |app: &App| {
            let parent = |it: &ToplevelSurface| {
                let parent = self.window_of(&it.parent()?)?;
                self.apps.get(&parent)?.toplevel().cloned()
            };
            std::iter::successors(app.toplevel().cloned(), parent).take(GENERATIONS)
        };
        let found: Vec<_> = (self.apps.iter())
            // The picture of one that is gone stays what it was.
            .filter(|(_, app)| app.window.is_some())
            .map(|(id, app)| {
                let is_private = family(app).any(|toplevel| is_private(&toplevel));
                let stay_awake = app
                    .toplevel()
                    .and_then(|toplevel| rule(toplevel).stay_awake);
                (*id, is_private, stay_awake)
            })
            .collect();
        for (id, is_private, stay_awake) in found {
            if let Some(app) = self.apps.get_mut(&id) {
                self.needs_redraw |= app.is_private != is_private;
                app.is_private = is_private;
                app.stay_awake = stay_awake;
            }
        }
    }

    /// Has to be called when a client takes a window away.
    pub fn close(&mut self, id: WindowId) -> Option<Window> {
        self.shell.close(id);
        self.needs_redraw = true;
        let window = self.apps.get_mut(&id)?.window.take()?;
        if let Some(toplevel) = window.toplevel() {
            self.tear_offs.forget(toplevel);
        }
        // It may have been one of two dialogs that hold up the same window.
        self.check_dialogs();
        Some(window)
    }

    /// Prepares what a client is told about its window.
    pub fn describe(&self, id: WindowId) {
        let Some(contents) = self.shell.contents(id) else {
            return;
        };
        let Some(toplevel) = self.apps.get(&id).and_then(App::toplevel) else {
            return;
        };
        let fills = self.shell.fullscreen_kind(id) == Some(FullscreenKind::Pseudo);
        let is_fullscreen = self.shell.is_fullscreen_to_program(id);
        let description = Description {
            size: Some(contents.size().into()),
            is_focused: self.shell.focused() == Some(id),
            is_fullscreen,
            is_maximized: fills && !is_fullscreen,
            is_resizing: self.shell.is_resizing(id),
            is_tile: fills || self.shell.window(id).is_some_and(|w| !w.is_floating()),
        };
        description.prepare(toplevel);
    }

    // --- focus -------------------------------------------------------------

    pub fn under(&self, point: Point<f64, Logical>) -> Under {
        let position = Vec2::from(point);
        let Some(index) = self.shell.screen_at(position) else {
            return Under::default();
        };
        let screen = &self.shell.screens()[index];
        let Some(output) = self.output_on(index) else {
            return Under::default();
        };
        if let Some(lock) = &self.lock {
            let at = Point::from(screen.area.min());
            let kind = WindowSurfaceType::ALL;
            let surface = lock.surface_on(output).and_then(|root| {
                let (surface, offset) = under_from_surface_tree(root, point - at, (0, 0), kind)?;
                Some((surface, at + offset.to_f64()))
            });
            return Under {
                surface,
                ..Under::default()
            };
        }

        if self.on_list(position).is_some() {
            return Under::default();
        }

        let covered = self.shell.covering(index).is_some();
        let panel = |layer| {
            let panels = layer_map_for_output(output);
            let origin = Point::from(screen.area.min());
            shown_in(&panels, layer, covered).find_map(|panel| {
                let at = origin + panels.layer_geometry(panel)?.loc.to_f64();
                let (surface, offset) = panel.surface_under(point - at, WindowSurfaceType::ALL)?;
                Some(Under {
                    surface: Some((surface, at + offset.to_f64())),
                    layer: Some(panel.clone()),
                    ..Under::default()
                })
            })
        };
        let surface_of = |id, kind| {
            // In the overview they are pictures of themselves.
            let app = (self.apps.get(&id)).filter(|_| !self.shell.is_overview())?;
            let window = app.window.as_ref()?;
            let contents = Point::from(self.shell.contents(id)?.min());
            let at = contents - window.geometry().loc.to_f64();
            let (surface, offset) = window.surface_under(point - at, kind)?;
            Some((surface, at + offset.to_f64()))
        };
        let menu = || {
            let kind = WindowSurfaceType::POPUP | WindowSurfaceType::SUBSURFACE;
            self.shell
                .stacking()
                .into_iter()
                .filter(|id| self.shell.window(*id).is_some_and(|w| w.is_visible()))
                .find_map(|id| {
                    Some(Under {
                        surface: Some(surface_of(id, kind)?),
                        window: Some(id),
                        ..Under::default()
                    })
                })
        };
        let window = || {
            let id = self.shell.window_at(position)?;
            let kind = WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE;
            let inside = self.shell.contents(id)?.contains(position);
            Some(Under {
                surface: inside.then(|| surface_of(id, kind)).flatten(),
                window: Some(id),
                tab: self.shell.tab_at(position),
                layer: None,
            })
        };

        // In the overview, whatever is not a window belongs to a cell.
        let below = |layer| (!self.shell.is_overview()).then(|| panel(layer)).flatten();
        panel(Layer::Overlay)
            .or_else(menu)
            .or_else(|| (!covered).then(|| panel(Layer::Top)).flatten())
            .or_else(window)
            .or_else(|| below(Layer::Bottom))
            .or_else(|| below(Layer::Background))
            .unwrap_or_default()
    }

    /// Sends the pointer to `location`, telling clients about it.
    pub fn point_at(&mut self, location: Point<f64, Logical>, under: &Under, time: u32) {
        self.pointer_focus = under.surface.clone();
        let event = MotionEvent {
            location,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        self.leave_attached(under.surface.as_ref().map(|(surface, _)| surface), &event);
        let pointer = self.pointer.clone();
        pointer.motion(self, under.surface.clone(), &event);
        pointer.frame(self);
    }

    /// Windows move under a resting pointer, too.
    fn update_pointer_focus(&mut self) {
        let location = self.pointer.current_location();
        let under = self.under(location);
        if self.pointer.is_grabbed() || self.pen.is_theirs() {
            return;
        }
        if under.surface != self.pointer_focus {
            self.point_at(location, &under, self.milliseconds());
        }
        if under.surface.is_none() && !matches!(self.cursor.image, CursorImageStatus::Named(_)) {
            self.cursor.image = CursorImageStatus::default_named();
            self.needs_redraw = true;
        }
    }

    /// The panel that wants every key while it is there, such as a launcher.
    pub fn demanding_panel(&self) -> Option<LayerSurface> {
        self.outputs.iter().find_map(|output| {
            let panels = layer_map_for_output(output);
            [Layer::Overlay, Layer::Top].into_iter().find_map(|layer| {
                (panels.layers_on(layer).rev())
                    .find(|panel| is_demanding(panel))
                    .cloned()
            })
        })
    }

    /// Closes the menu that is open, and gives back what it holds on to.
    pub fn close_menu(&mut self) {
        let Some(mut menu) = self.menu.take() else {
            return;
        };
        menu.grab.ungrab(PopupUngrabStrategy::All);
        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());
        if pointer.has_grab(menu.serial) {
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), self.milliseconds());
            pointer.frame(self);
        }
        if keyboard.has_grab(menu.serial) {
            keyboard.unset_grab(self);
        }
        self.needs_redraw = true;
    }

    /// Closes the menu if somebody clicks neither on it nor on what it was opened from.
    pub fn close_menu_elsewhere(&mut self, at: Point<f64, Logical>) {
        let Some(menu) = self.menu.as_ref() else {
            return;
        };
        let under = self.under(at);
        let is_window = under.window.is_some() && under.window == self.window_of(&menu.root);
        let is_panel = (under.layer.as_ref()).is_some_and(|it| *it.wl_surface() == menu.root);
        if self.pointer.has_grab(menu.serial) && !is_window && !is_panel {
            self.close_menu();
        }
    }

    /// A menu may keep the keyboard, but not if nobody can see it any more, and not from
    /// a panel that has come up since.
    fn check_menu(&mut self) {
        let Some(menu) = &self.menu else {
            return;
        };
        let is_gone =
            |id| self.lock.is_some() || !self.shell.window(id).is_some_and(|w| w.is_visible());
        let is_hidden = self.window_of(&menu.root).is_some_and(is_gone);
        let is_outdone = self.demanding_panel().is_some_and(|panel| {
            *panel.wl_surface() != menu.root && Some(&panel) != menu.panel.as_ref()
        });
        if is_hidden || is_outdone || menu.grab.has_ended() {
            self.close_menu();
        }
    }

    pub fn update_keyboard_focus(&mut self) {
        let demanding = self.demanding_panel();
        if self.focused_layer.as_ref().is_some_and(|panel| {
            !panel.alive() || !panel.can_receive_keyboard_focus() || !is_mapped(panel.wl_surface())
        }) {
            self.focused_layer = None;
        }
        let window = || {
            let app = self.apps.get(&self.shell.focused()?)?;
            Some(app.surface()?.into_owned())
        };
        let target = match &self.lock {
            Some(lock) => lock.keyboard_focus(self.active_output()).cloned(),
            None if self.switcher.is_open() => None,
            None => demanding
                .or(self.focused_layer.clone())
                .map(|panel| panel.wl_surface().clone())
                .or_else(window),
        };
        let keyboard = self.keyboard.clone();
        if keyboard.current_focus() != target {
            keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
            self.recall_layout();
            self.needs_redraw = true;
        }
    }

    // --- keeping up --------------------------------------------------------

    /// Runs after every batch of events.
    pub fn settle(&mut self) {
        self.popups.cleanup();
        for output in &self.outputs {
            layer_map_for_output(output).cleanup();
        }
        self.check_lock();
        self.check_sleep();
        self.check_menu();
        self.check_switcher();
        self.notice_calls();
        self.update_keyboard_focus();
        self.update_pointer_focus();
        self.check_leash();
        self.check_idle();
        self.check_audience();
        if std::mem::take(&mut self.needs_redraw) || self.shell.is_animating() {
            self.backend.queue_redraw();
        }
        backend::tty::draw(self);
        self.update_bars();
        self.update_docks();
        self.update_switches();
        self.update_arrangers();
        self.update_listing();
        self.update_shared_windows();
        self.update_watchers();
        if let Err(err) = self.display.flush_clients() {
            warn!("cannot reach the clients: {err}");
        }
    }

    /// Moves everything on to the moment the next frame will be seen.
    pub fn advance(&mut self, to: Duration) {
        let step = match self.animated_until {
            Some(from) => to.saturating_sub(from),
            None => FRAME,
        };
        let step = step.as_secs_f64();
        let Outcome { closed, impacts } = self.shell.tick(step, to.as_secs_f64());
        for id in closed {
            self.apps.remove(&id);
        }
        if self.shell.is_any_airborne() {
            self.sound.stand_by(&self.config.sound);
        }
        for impact in impacts {
            self.sound_out(&impact);
        }
        let mut moving = self.shell.is_animating();
        let focused = self.shell.focused();
        let carried = self.shell.carried();
        let inviting = self.shell.inviting();
        for (id, app) in &mut self.apps {
            // A tab behind another one is ready to take its place.
            let is_with = |other: Option<_>| {
                other.is_some_and(|other| {
                    other == *id
                        || (self.shell.window(*id)).is_some_and(|w| w.tabs().contains(&other))
                })
            };
            // The window in the hand may be over a screen where another one has the focus.
            let is_focused = carried == Some(*id) || is_with(focused);
            let mood = Mood {
                is_focused,
                is_inviting: is_with(inviting),
                is_calling: app.is_urgent(),
                is_seen: self.captures.is_window_seen(*id),
            };
            moving |= app.picture.animate(mood, step);
        }
        self.cross_tabs();
        moving |= self.animate_panels(step);
        moving |= self.notices.animate(step);
        moving |= self.switcher.animate(step, to.as_secs_f64());
        moving |= self.guide.animate(step);
        moving |= self.magnifier.animate(step);
        moving |= self.captures.audience.animate(step);
        self.animated_until = moving.then_some(to);
        self.needs_redraw |= moving;

        self.announce_outputs();
        let ids: Vec<_> = self.apps.keys().copied().collect();
        for id in ids {
            self.tell(id);
        }
    }

    /// Tells a program what is new about its window. While somebody resizes windows there is
    /// another size for every frame. A slow program would still be busy with all of them long
    /// after the hand has let go, so it only gets the next one once it has drawn the last.
    fn tell(&mut self, id: WindowId) {
        self.describe(id);
        let is_resizing = self.shell.is_any_resizing() || self.held_key.is_some();
        let Some(app) = self.apps.get_mut(&id) else {
            return;
        };
        let Some(toplevel) = app.window.as_ref().and_then(Window::toplevel) else {
            return;
        };
        app.is_behind = is_resizing && is_busy(toplevel);
        if !app.is_behind {
            toplevel.send_pending_configure();
        }
    }

    /// Has to be called when a program has drawn its window. If it has missed a size
    /// meanwhile, it does not have to wait for the next frame to hear of it.
    pub fn catch_up(&mut self, id: WindowId) {
        if self.apps.get(&id).is_some_and(|app| app.is_behind) {
            self.tell(id);
        }
    }

    /// Tells windows that are on another output now, or at another scale, to draw for that.
    /// One that keeps its size has no other reason to draw again.
    fn announce_outputs(&mut self) {
        let outdated = |(id, app): (&WindowId, &App)| {
            let output = self.output_of(*id)?;
            let scale = output.current_scale().fractional_scale();
            let now = (output.clone(), scale, output.current_transform());
            (app.draws_for.as_ref() != Some(&now)).then_some((*id, now))
        };
        let outdated: Vec<_> = self.apps.iter().filter_map(outdated).collect();
        for (id, now) in outdated {
            let Some(app) = self.apps.get_mut(&id) else {
                continue;
            };
            if let Some(window) = &app.window {
                announce_output(window, &now.0, &self.outputs);
            }
            app.draws_for = Some(now);
        }
    }

    /// Where another tab is shown than before, its contents emerge from the last ones.
    fn cross_tabs(&mut self) {
        let was_shown = |id: &WindowId| self.apps.get(id).is_some_and(|a| a.picture.was_shown);
        let mut crossing = Vec::new();
        for id in self.apps.keys().filter(|id| !was_shown(id)) {
            // One that comes from elsewhere covers the last one by itself.
            let window = (self.shell.window(*id)).filter(|window| window.is_visible());
            if let Some(window) = window.filter(|_| self.shell.tab_behind(*id).is_none())
                && let Some(last) = window.tabs().iter().find(|tab| was_shown(tab))
            {
                let last = &self.apps[last];
                let mut past = last.picture.as_past();
                if let Some(past) = &mut past {
                    past.is_private = last.is_private;
                }
                crossing.push((*id, past));
            }
        }
        for (id, past) in crossing {
            if let Some(app) = self.apps.get_mut(&id) {
                app.picture.emerge_from(past);
            }
        }
        for (id, app) in &mut self.apps {
            app.picture.was_shown = self.shell.window(*id).is_some_and(|w| w.is_visible());
        }
    }

    /// Lets an impact be heard, unless it happens behind a lock.
    fn sound_out(&mut self, impact: &Impact) {
        let center = impact.slot.center();
        let Some(screen) = self.shell.screen_at(center).filter(|_| self.lock.is_none()) else {
            return;
        };
        let screen = self.shell.screens()[screen].area;
        let knock = Knock {
            speed: impact.speed,
            size: vec2(impact.slot.w / screen.w, impact.slot.h / screen.h),
            aspect: screen.w / screen.h,
            place: screen.uv_of(center).x,
        };
        debug!("an impact at {:.0} px/s", knock.speed);
        self.sound.play(knock, &self.config.sound);
    }

    /// Tells everything visible on `output` that it is time to draw again.
    pub fn send_frames(&mut self, output: &Output) {
        self.call_to_draw(output, |is_shown| is_shown);
        self.show_next_pictures(output);
    }

    /// Tells the programs on `output` to draw again. `is_due` says whether that goes for
    /// those that it shows, and for those that it does not.
    fn call_to_draw(&self, output: &Output, is_due: impl Fn(bool) -> bool) {
        let time = self.clock.now();
        let here = |_: &WlSurface, _: &SurfaceData| Some(output.clone());
        for (id, app) in &self.apps {
            if let Some(window) = app.window.as_ref().filter(|_| is_due(self.is_watched(*id)))
                && self.output_of(*id) == Some(output)
            {
                window.send_frame(output, time, None, here);
            }
        }
        if is_due(self.lock.is_none()) {
            for panel in layer_map_for_output(output).layers() {
                panel.send_frame(output, time, None, here);
            }
        }
        if is_due(true) {
            let lock = self.lock.as_ref().and_then(|lock| lock.surface_on(output));
            let icon = self.drag_icon.as_ref().map(|icon| &icon.surface);
            for surface in lock.into_iter().chain(self.cursor.surface()).chain(icon) {
                send_frames_surface_tree(surface, output, time, None, here);
            }
        }
    }

    /// Whether what `output` shows includes a surface.
    pub fn shows(&self, output: &Output, surface: &WlSurface) -> bool {
        let root = self.host_of(surface);
        let is_loose = |other: &WlSurface| *other == root;
        if self.cursor.surface().is_some_and(is_loose)
            || (self.drag_icon.as_ref()).is_some_and(|icon| is_loose(&icon.surface))
        {
            return true;
        }
        if let Some(lock) = &self.lock {
            return lock.surface_on(output).is_some_and(is_loose);
        }
        if let Some(id) = self.window_of(&root) {
            return self.is_watched(id) && self.output_of(id) == Some(output);
        }
        let panels = layer_map_for_output(output);
        panels.layers().any(|panel| *panel.wl_surface() == root)
    }

    /// Collects who wants to know when what `output` shows now could be seen.
    pub fn take_feedback(&self, output: &Output) -> OutputPresentationFeedback {
        let mut feedback = OutputPresentationFeedback::new(output);
        let here = |_: &WlSurface, _: &SurfaceData| Some(output.clone());
        // Whether the hardware shows it without a copy does not matter to anybody so far.
        let flags = |_: &WlSurface, _: &SurfaceData| Kind::empty();
        for (id, app) in &self.apps {
            if let Some(window) = app.window.as_ref().filter(|_| self.is_in_sight(*id))
                && self.output_of(*id) == Some(output)
            {
                window.take_presentation_feedback(&mut feedback, here, flags);
            }
        }
        if self.lock.is_none() {
            for panel in layer_map_for_output(output).layers() {
                panel.take_presentation_feedback(&mut feedback, here, flags);
            }
        }
        if let Some(lock) = self.lock.as_ref().and_then(|lock| lock.surface_on(output)) {
            take_presentation_feedback_surface_tree(lock, &mut feedback, here, flags);
        }
        feedback
    }

    /// Some clients stop responding altogether when they cannot draw. So let
    /// the ones out of sight draw as well, just very slowly. While a screen is dark, or
    /// shows another session, that is everything on it.
    fn send_hidden_frames(&mut self) {
        for output in &self.outputs {
            let is_drawn = self.backend.draws_on(output);
            self.call_to_draw(output, |is_shown| !(is_shown && is_drawn));
        }
        self.show_hidden_pictures();
    }

    /// Where files are that the configuration names without a full path.
    pub fn config_directory(&self) -> &Path {
        self.config_path.parent().unwrap_or(Path::new(""))
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn reload_config(&mut self) {
        // Whatever is saved from here on is read once more.
        self.watch_config();
        let config = match Config::load(&self.config_path) {
            Ok(config) => config,
            Err(err) => {
                warn!("keeping the old configuration: {err:#}");
                let mistake = config::explain(&err, &self.config_path);
                return self.show_mistake(Some(format!(
                    "{mistake}\nUntil that is put right, aura keeps the settings it has."
                )));
            }
        };
        info!("reloaded {}", self.config_path.display());
        self.show_mistake(None);
        let keyboard = self.keyboard.clone();
        if config.input.keyboard != self.config.input.keyboard {
            let wanted = config.input.keyboard.or_system();
            keyboard.change_repeat_info(wanted.repeat_rate.into(), wanted.repeat_delay.into());
            if let Err(err) = keyboard.set_xkb_config(self, xkb(&wanted)) {
                warn!("cannot use the configured keyboard layout: {err}");
            }
            self.look_at_layouts();
            self.keep_layout();
            if wanted.num_lock != self.config.input.keyboard.num_lock {
                set_num_lock(&keyboard, wanted.num_lock);
            }
            self.backend.show_leds(keyboard.led_state());
        }
        self.cursor.reconfigure(&config.cursor);
        self.backend.configure_devices(&config.input);
        (self.protocols.pastes_with_middle)
            .store(config.input.middle_click_paste, Ordering::Relaxed);
        self.shell.reconfigure(&config);
        self.panels.reconfigure(config.physics.clone());
        let outputs_changed = config.output != self.config.output;
        self.config = config;
        self.show_mode();
        for app in self.apps.values_mut() {
            let rule = app.toplevel().map(|it| self.config.rule_for(it));
            app.opacity = rule.and_then(|rule| rule.opacity);
        }
        self.check_rules();
        if outputs_changed {
            self.arrangement.clear();
            backend::tty::connect(self);
        }
        self.await_idleness();
        self.icons.forget();
        for output in self.outputs.clone() {
            self.choose_wallpaper(&output);
        }
        self.needs_redraw = true;
    }
}

/// What hangs from the pointer while something is dragged from one program to another.
#[derive(Debug)]
pub struct DragIcon {
    pub surface: WlSurface,
    /// Where the program wants it to be, relative to the pointer.
    pub offset: Point<i32, Logical>,
}

/// What a program has to know about its window to draw it.
#[derive(Debug, Default, Clone, Copy)]
pub struct Description {
    /// Without one the program chooses.
    pub size: Option<Size<i32, Logical>>,
    pub is_focused: bool,
    pub is_fullscreen: bool,
    /// As large as it can be without that. Then its button for this turns it back.
    pub is_maximized: bool,
    pub is_resizing: bool,
    /// Whether it should fill the size exactly, with nothing of its own around it.
    pub is_tile: bool,
}

impl Description {
    /// Replaces whatever was said before, for the next time that something is sent.
    pub fn prepare(self, toplevel: &ToplevelSurface) {
        toplevel.with_pending_state(|state| {
            state.size = self.size;
            for (flag, on) in [
                (State::Activated, self.is_focused),
                (State::Fullscreen, self.is_fullscreen),
                (State::Maximized, self.is_maximized),
                (State::Resizing, self.is_resizing),
                (State::TiledLeft, self.is_tile),
                (State::TiledRight, self.is_tile),
                (State::TiledTop, self.is_tile),
                (State::TiledBottom, self.is_tile),
            ] {
                match on {
                    true => state.states.set(flag),
                    false => state.states.unset(flag),
                };
            }
        });
    }
}

/// Whether there is only another size to tell a program, and it has not drawn the last one.
fn is_busy(toplevel: &ToplevelSurface) -> bool {
    let drawn = toplevel.current_state().size;
    let is_busy = with_role(toplevel, |role| {
        let told = role.current_server_state();
        role.server_pending.as_ref().is_some_and(|next| {
            let mut same = told.clone();
            same.size = next.size;
            same == *next && told.size != drawn
        })
    });
    is_busy.unwrap_or_default()
}

/// How much may wait for a program that does not listen, in bytes. If it is more, the program
/// loses its connection and with it its windows. Each move of the mouse over a window takes
/// some 30 of these, and programs do hang for a while.
const PATIENCE: usize = 1024 * 1024;
/// Frames for windows out of sight come this far apart.
const HIDDEN_FRAME: Duration = Duration::from_millis(1000);
/// How far to advance on the first frame after standing still.
const FRAME: Duration = Duration::from_micros(16_667);

fn set_num_lock(keyboard: &KeyboardHandle<Aura>, is_on: bool) {
    keyboard.set_modifier_state(ModifiersState {
        num_lock: is_on,
        ..keyboard.modifier_state()
    });
}

fn xkb(config: &config::Keyboard) -> XkbConfig<'_> {
    XkbConfig {
        rules: "",
        model: &config.model,
        layout: &config.layout,
        variant: &config.variant,
        options: (!config.options.is_empty()).then(|| config.options.clone()),
    }
}

/// How many px an output shows, the way round one looks at it.
pub fn pixels(output: &Output) -> Option<Size<i32, Physical>> {
    let mode = output.current_mode()?;
    Some(output.current_transform().transform_size(mode.size))
}

/// The part of the global space an output shows.
pub fn area(output: &Output) -> Rect {
    let size = pixels(output)
        .unwrap_or_else(|| (1, 1).into())
        .to_f64()
        .to_logical(output.current_scale().fractional_scale());
    Rect::from_min_size(output.current_location().into(), vec2(size.w, size.h)).round()
}
