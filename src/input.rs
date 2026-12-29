//! Keyboard and pointer, from the device to the client or the shell.

use std::env;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::Result;
use smithay::backend::input::{
    AbsolutePositionEvent, Axis, AxisSource, ButtonState, Device, DeviceCapability, Event,
    GestureBeginEvent, GestureEndEvent, GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _,
    InputBackend, InputEvent, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
    PointerMotionEvent, Switch, SwitchState, SwitchToggleEvent, TouchEvent,
};
use smithay::input::keyboard::{
    FilterResult, Keycode, Keysym, KeysymHandle, ModifiersState, keysyms,
};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
    GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
    GestureSwipeUpdateEvent, GrabStartData, RelativeMotionEvent,
};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use smithay::reexports::rustix::process::{Pid, PidfdFlags, pidfd_open};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Size};
use tracing::{info, warn};

use crate::backend::tty;
use crate::binds::{Held, is_of_device};
use crate::config::{Action, Bound, Modifier, Trigger, Zoom};
use crate::files;
use crate::geom::{Rect, Vec2, vec2};
use crate::grabs::{FINGERS, Purpose};
use crate::idle::is_touch;
use crate::layout::Side;
use crate::lock::Lock;
use crate::shell::{HELD_STEP, KEY_STEP, WindowId};
use crate::state::{App, Aura, Awaited, Under, names};
use crate::switcher::Turn;

/// Button codes from linux/input-event-codes.h.
pub const BUTTON_LEFT: u32 = 0x110;
pub const BUTTON_RIGHT: u32 = 0x111;
pub const BUTTON_MIDDLE: u32 = 0x112;

/// How long it takes at most to lift all fingers off a touchpad, in seconds.
/// While that goes on nothing is heard of the ones that still move.
const LIFTING_TIME: f64 = 0.1;

/// Used when the configuration names no command. The first one installed wins.
const TERMINALS: &[&str] = &[
    "kitty",
    "alacritty",
    "foot",
    "ghostty",
    "wezterm",
    "konsole",
];
const LAUNCHERS: &[&str] = &["fuzzel", "wofi --show drun", "rofi -show drun", "tofi-drun"];
/// hyprlock comes last because it does not start without a configuration file.
const LOCKERS: &[&str] = &["swaylock", "gtklock", "waylock", "hyprlock"];

/// Calls back when a program ends that aura has started. Whoever is called has to wait
/// for it, which then takes no time.
pub fn when_ended(
    event_loop: &LoopHandle<'static, Aura>,
    id: Pid,
    mut ended: impl FnMut(&mut Aura) + 'static,
) -> Result<()> {
    let process = pidfd_open(id, PidfdFlags::empty())?;
    event_loop
        .insert_source(
            Generic::new(process, Interest::READ, Mode::Level),
            move |_, _, state| {
                ended(state);
                Ok(PostAction::Remove)
            },
        )
        .map_err(|err| err.error)?;
    Ok(())
}

/// What a shell ends with if it cannot find a program, and how soon it does, unless it has
/// done something else before.
const NOT_FOUND: i32 = 127;
const FAILING_TIME: Duration = Duration::from_secs(2);
/// How long a program may take, in seconds, before its key starts it once more.
const SUMMONING_TIME: f64 = 10.0;

/// A part of the screens, in the way that programs like grim and slurp write it.
fn geometry(place: Rect) -> String {
    format!("{},{} {}x{}", place.x, place.y, place.w, place.h)
}

/// The program that a command runs.
fn program_of(command: &str) -> &str {
    command.split(' ').next().unwrap_or(command)
}

/// Whether there is a program with this name.
pub fn is_installed(program: &str) -> bool {
    let directories = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&directories).any(|directory| directory.join(program).is_file())
}

/// How long a device that does not say when it is let go has to be quiet for that, in
/// seconds.
const SILENCE: f64 = 0.12;
/// What a wheel reports for one notch.
const NOTCH: f64 = 120.0;

/// What becomes of scrolling.
#[derive(Debug, Default)]
pub struct Scrolling {
    /// Whether the fingers on the touchpad pull at a workspace, or scroll in a window.
    /// They go on with what they have started until they leave.
    is_workspace: Option<bool>,
    /// When a workspace was pulled last by something that does not say when it is let go.
    pulled: Option<f64>,
    /// How far a wheel is on its way to the next notch, to the right and down.
    turned: Vec2,
}

impl Scrolling {
    /// Counts what a wheel does. Returns which way it has gone, once for each whole notch.
    fn turn(&mut self, steps: Vec2) -> Vec<Side> {
        // Whoever turns back does not have to undo first what was left over.
        if self.turned.dot(steps) < 0.0 {
            self.turned = Vec2::ZERO;
        }
        self.turned += steps;
        let whole = vec2(self.turned.x.trunc(), self.turned.y.trunc());
        self.turned -= whole;
        let count = |side: &Side| match side {
            Side::Left | Side::Right => whole.x.abs() as usize,
            Side::Top | Side::Bottom => whole.y.abs() as usize,
        };
        (sides_of(whole))
            .flat_map(|side| std::iter::repeat_n(side, count(&side)))
            .collect()
    }
}

/// Which ways something goes, sideways first.
fn sides_of(way: Vec2) -> impl Iterator<Item = Side> {
    let side = |way: f64, back, on| match way {
        0.0 => None,
        ..0.0 => Some(back),
        _ => Some(on),
    };
    let across = side(way.x, Side::Left, Side::Right);
    across
        .into_iter()
        .chain(side(way.y, Side::Top, Side::Bottom))
}

/// How many notches a wheel has turned, to the right and down.
fn wheel_steps<B: InputBackend>(event: &B::PointerAxisEvent) -> Vec2 {
    let steps = |axis| event.amount_v120(axis).unwrap_or(0.0) / NOTCH;
    vec2(steps(Axis::Horizontal), steps(Axis::Vertical))
}

/// A key whose binding repeats for as long as it is held.
#[derive(Debug)]
pub struct HeldKey {
    code: Keycode,
    timer: RegistrationToken,
}

/// Keys that belong to the computer and not to what is on the screen. Their commands run
/// while it is locked as well.
const DEVICE_KEYS: &[Keysym] = &[
    Keysym::XF86_AudioMute,
    Keysym::XF86_AudioMicMute,
    Keysym::XF86_AudioPlay,
    Keysym::XF86_AudioPause,
    Keysym::XF86_AudioStop,
    Keysym::XF86_AudioNext,
    Keysym::XF86_AudioPrev,
    Keysym::XF86_KbdLightOnOff,
];
/// Those that make something a little more or less, so one holds them.
const LEVEL_KEYS: &[Keysym] = &[
    Keysym::XF86_AudioRaiseVolume,
    Keysym::XF86_AudioLowerVolume,
    Keysym::XF86_MonBrightnessUp,
    Keysym::XF86_MonBrightnessDown,
    Keysym::XF86_KbdBrightnessUp,
    Keysym::XF86_KbdBrightnessDown,
];

pub fn is_device_key(symbol: Keysym) -> bool {
    DEVICE_KEYS.contains(&symbol) || LEVEL_KEYS.contains(&symbol)
}

/// Whether something comes from a mouse, a touchpad or a pen.
fn is_of_hand<B: InputBackend>(event: &InputEvent<B>) -> bool {
    matches!(
        event,
        InputEvent::PointerMotion { .. }
            | InputEvent::PointerMotionAbsolute { .. }
            | InputEvent::PointerButton { .. }
            | InputEvent::PointerAxis { .. }
            | InputEvent::GestureSwipeBegin { .. }
            | InputEvent::GesturePinchBegin { .. }
            | InputEvent::TabletToolAxis { .. }
            | InputEvent::TabletToolProximity { .. }
            | InputEvent::TabletToolTip { .. }
            | InputEvent::TabletToolButton { .. }
    )
}

/// What a key press does instead of reaching a client.
enum Intercepted {
    /// Together with the key, in case it repeats.
    Bound(Bound, Keysym),
    /// In the list of windows.
    Turn(Turn),
    Nothing,
    SwitchTerminal(i32),
    Quit,
}

impl Aura {
    pub fn process_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        let was_dark = is_touch(&event) && self.on_touch();
        if is_of_hand(&event) {
            self.needs_redraw |= self.cursor.come_back();
            self.await_rest();
        }
        let is_quiet = matches!(
            event,
            InputEvent::Keyboard { .. }
                | InputEvent::PointerMotion { .. }
                | InputEvent::PointerMotionAbsolute { .. }
        );
        if !is_quiet {
            self.bindings.is_no_tap();
        }
        match event {
            InputEvent::Keyboard { event } => self.on_key::<B>(&event, was_dark),
            InputEvent::PointerMotion { event } => {
                let by = RelativeMotionEvent {
                    delta: event.delta(),
                    delta_unaccel: event.delta_unaccel(),
                    utime: event.time(),
                };
                self.on_mouse(&by, event.time_msec());
            }
            InputEvent::PointerMotionAbsolute { .. } if self.is_cursor_leashed() => {}
            InputEvent::PointerMotionAbsolute { event } => {
                if let Some(screen) = self.shell.screens().first() {
                    let area = screen.area;
                    let size: Size<i32, Logical> = area.size().into();
                    let to = Point::from(area.min()) + event.position_transformed(size);
                    self.on_motion(to, event.time_msec());
                }
            }
            InputEvent::SwitchToggle { event } if event.switch() == Some(Switch::Lid) => {
                self.on_lid(event.state() == SwitchState::On);
            }
            InputEvent::PointerButton { event } => {
                self.press(event.button_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerAxis { event } => self.on_axis::<B>(&event),
            InputEvent::GestureSwipeBegin { event } => self.on_swipe_begin::<B>(&event),
            InputEvent::GestureSwipeUpdate { event } if self.sign.is_some() => {
                self.swipe(event.delta().into());
            }
            InputEvent::GestureSwipeUpdate { event } if self.carried_by_fingers.is_some() => {
                self.carried_by_fingers = Some(self.time_of(event.time_msec()));
                let to = self.pointer.current_location() + event.delta();
                self.on_motion(to, event.time_msec());
            }
            InputEvent::GestureSwipeUpdate { event } if self.browses.is_some() => {
                self.browse(event.delta(), event.time_msec());
            }
            InputEvent::GestureSwipeUpdate { event } if self.passes_swipe => {
                let (time, delta) = (event.time_msec(), event.delta());
                let event = GestureSwipeUpdateEvent { time, delta };
                self.pointer.clone().gesture_swipe_update(self, &event);
            }
            InputEvent::GestureSwipeEnd { event } => {
                self.on_swipe_end(event.time_msec(), event.cancelled());
            }
            InputEvent::GesturePinchBegin { event } if self.begin_pinch(event.fingers()) => {}
            InputEvent::GesturePinchUpdate { event } if self.sign.is_some() => {
                self.pinch(event.scale());
            }
            InputEvent::GesturePinchEnd { .. } if self.sign.take().is_some() => {}
            InputEvent::GesturePinchBegin { event } => {
                let event = GesturePinchBeginEvent {
                    serial: SERIAL_COUNTER.next_serial(),
                    time: event.time_msec(),
                    fingers: event.fingers(),
                };
                self.pointer.clone().gesture_pinch_begin(self, &event);
            }
            InputEvent::GesturePinchUpdate { event } => {
                let event = GesturePinchUpdateEvent {
                    time: event.time_msec(),
                    delta: event.delta(),
                    scale: event.scale(),
                    rotation: event.rotation(),
                };
                self.pointer.clone().gesture_pinch_update(self, &event);
            }
            InputEvent::GesturePinchEnd { event } => {
                let event = GesturePinchEndEvent {
                    serial: SERIAL_COUNTER.next_serial(),
                    time: event.time_msec(),
                    cancelled: event.cancelled(),
                };
                self.pointer.clone().gesture_pinch_end(self, &event);
            }
            InputEvent::GestureHoldBegin { event } => {
                let event = GestureHoldBeginEvent {
                    serial: SERIAL_COUNTER.next_serial(),
                    time: event.time_msec(),
                    fingers: event.fingers(),
                };
                self.pointer.clone().gesture_hold_begin(self, &event);
            }
            InputEvent::GestureHoldEnd { event } => {
                let event = GestureHoldEndEvent {
                    serial: SERIAL_COUNTER.next_serial(),
                    time: event.time_msec(),
                    cancelled: event.cancelled(),
                };
                self.pointer.clone().gesture_hold_end(self, &event);
            }
            InputEvent::DeviceAdded { device }
                if device.has_capability(DeviceCapability::Touch) =>
            {
                self.add_touchscreen();
            }
            InputEvent::DeviceRemoved { device }
                if device.has_capability(DeviceCapability::Touch) =>
            {
                self.remove_touchscreen();
            }
            // Nobody can see yet what they would touch.
            InputEvent::TouchDown { .. } if was_dark => {}
            InputEvent::TouchDown { event } => {
                if let Some(at) = self.touched_at(&event) {
                    self.on_finger_down(event.slot(), at, event.time_msec());
                }
            }
            InputEvent::TouchMotion { event } => {
                if let Some(at) = self.touched_at(&event) {
                    self.on_finger_motion(event.slot(), at, event.time_msec());
                }
            }
            InputEvent::TouchUp { event } => self.on_finger_up(event.slot(), event.time_msec()),
            InputEvent::TouchFrame { .. } => self.on_finger_frame(),
            InputEvent::TouchCancel { event } => self.lift_all(event.time_msec()),
            InputEvent::DeviceAdded { device }
                if device.has_capability(DeviceCapability::TabletTool) =>
            {
                self.add_tablet(&device);
            }
            InputEvent::DeviceRemoved { device }
                if device.has_capability(DeviceCapability::TabletTool) =>
            {
                self.remove_tablet(&device);
            }
            InputEvent::TabletToolProximity { event } => self.on_pen_in_reach::<B>(&event),
            // A program that has the mouse to itself does not lose it to a pen.
            InputEvent::TabletToolAxis { .. }
            | InputEvent::TabletToolTip { .. }
            | InputEvent::TabletToolButton { .. }
                if self.is_cursor_leashed() => {}
            InputEvent::TabletToolAxis { event } => self.on_pen(&event),
            InputEvent::TabletToolTip { event } => self.on_pen_tip::<B>(&event),
            InputEvent::TabletToolButton { event } => self.on_pen_button::<B>(&event),
            _ => {}
        }
    }

    pub fn modifier(&self) -> Modifier {
        match self.backend.is_nested() {
            true => self.config.nested_modifier,
            false => self.config.modifier,
        }
    }

    // --- keyboard ----------------------------------------------------------

    /// `was_dark` says that whoever pressed it could not see anything.
    fn on_key<B: InputBackend>(&mut self, event: &B::KeyboardKeyEvent, was_dark: bool) {
        let serial = SERIAL_COUNTER.next_serial();
        let keyboard = self.keyboard.clone();
        let is_pressed = event.state() == KeyState::Pressed;
        if is_pressed
            || self
                .held_key
                .as_ref()
                .is_some_and(|key| key.code == event.key_code())
        {
            self.let_go_of_key();
        }
        let modifiers = keyboard.modifier_state();
        let mut is_modifier = false;
        if self.lock.is_some() {
            // An input method can grab it at any time and would get the password.
            keyboard.unset_grab(self);
        }
        // It only was to bring the screens back. A password is typed blindly by many.
        let is_lost = was_dark && self.lock.is_none();
        let gives_all_keys = self.gives_all_keys();
        let mut is_typed = false;
        let command = keyboard.input(
            self,
            event.key_code(),
            event.state(),
            serial,
            event.time_msec(),
            |state, modifiers, key| {
                is_modifier = key.modified_sym().is_modifier_key();
                match event.state() {
                    KeyState::Pressed => {
                        let was_guide_open = !is_modifier && !is_lost && state.close_guide();
                        let is_escape = key.modified_sym() == Keysym::Escape
                            && !(modifiers.logo || modifiers.ctrl || modifiers.alt);
                        let command = match state.command_for(modifiers, &key, gives_all_keys) {
                            _ if is_lost && !is_modifier => None,
                            // These have done what they are for by closing it.
                            _ if was_guide_open && is_escape => None,
                            Some(Intercepted::Bound(bound, _))
                                if was_guide_open && bound.action == Action::ShowKeys =>
                            {
                                None
                            }
                            None => {
                                is_typed = !is_modifier;
                                return FilterResult::Forward;
                            }
                            command => command,
                        };
                        state.captured_keys.insert(key.raw_code());
                        FilterResult::Intercept(command)
                    }
                    KeyState::Released if state.captured_keys.remove(&key.raw_code()) => {
                        FilterResult::Intercept(None)
                    }
                    KeyState::Released => FilterResult::Forward,
                }
            },
        );
        if !is_pressed {
            self.release(Held::Key(event.key_code()));
        }
        // Whoever types looks at the text, and the cursor may be in front of it.
        if is_typed && let Some(id) = self.shell.focused() {
            self.used = Some((id, self.now()));
        }
        if is_typed && self.config.cursor.hide_while_typing && keyboard.is_focused() {
            self.needs_redraw |= self.cursor.step_aside();
        }
        match command.flatten() {
            Some(Intercepted::Bound(bound, symbol)) => {
                if !is_of_device(&bound, Trigger::Key(symbol.raw())) {
                    self.use_up_mode();
                }
                self.await_release(Held::Key(event.key_code()), &bound);
                let action = bound.action.clone();
                if self.repeats(&bound, symbol) {
                    self.hold_key(event.key_code(), symbol, bound);
                }
                self.perform(action);
            }
            Some(Intercepted::Turn(turn)) => self.turn(turn),
            Some(Intercepted::SwitchTerminal(number)) => self.backend.switch_terminal(number),
            Some(Intercepted::Quit) => self.stop.stop(),
            Some(Intercepted::Nothing) => self.use_up_mode(),
            None => {}
        }
        self.watch_for_tap(is_modifier && !is_lost, is_pressed, &modifiers);
        self.check_layout();
        self.check_choice();
    }

    fn command_for(
        &self,
        modifiers: &ModifiersState,
        key: &KeysymHandle<'_>,
        gives_all_keys: bool,
    ) -> Option<Intercepted> {
        if !self.backend.is_nested() {
            // Without these a bad configuration could lock somebody out.
            let symbol = key.modified_sym().raw();
            if (keysyms::KEY_XF86Switch_VT_1..=keysyms::KEY_XF86Switch_VT_12).contains(&symbol) {
                let number = symbol - keysyms::KEY_XF86Switch_VT_1 + 1;
                return Some(Intercepted::SwitchTerminal(number as i32));
            }
            let is_quit = key.raw_syms().contains(&Keysym::BackSpace);
            // Behind the lock is whatever aura was started from.
            if modifiers.ctrl && modifiers.alt && is_quit && self.lock.is_none() {
                return Some(Intercepted::Quit);
            }
        }
        let symbol = key.raw_latin_sym_or_raw_current_sym()?;
        if self.switcher.is_open() {
            return self.command_in_switcher(modifiers, symbol);
        }
        let trigger = Trigger::Key(symbol.raw());
        if self.bound_at_all(trigger, modifiers).is_none() {
            return (self.command_in_overview(modifiers, symbol))
                .or_else(|| self.command_in_mode(modifiers, symbol));
        }
        let bound = self.bound(trigger, modifiers)?;
        let is_ours =
            !gives_all_keys || bound.action == Action::TakeKeys || is_of_device(bound, trigger);
        is_ours.then(|| Intercepted::Bound(bound.clone(), symbol))
    }

    /// Whether something may happen now, whoever asks for it. Behind the lock hardly
    /// anything does.
    pub fn is_allowed(&self, action: &Action) -> bool {
        self.lock.as_ref().is_none_or(|lock| match action {
            // Somebody has to be in charge of the lock again.
            Action::Lock => lock.is_abandoned(),
            // A password may need another layout, and somebody may have to look closely.
            Action::ScreensOff | Action::SwitchLayout(_) | Action::Zoom(_) => true,
            _ => false,
        })
    }

    /// Whether something happens again and again while its key is held: what goes on in
    /// small steps does.
    fn repeats(&self, bound: &Bound, symbol: Keysym) -> bool {
        bound.repeat.unwrap_or(match bound.action {
            Action::Resize(_) | Action::Zoom(Zoom::In | Zoom::Out) => true,
            // A tile goes past a whole window each time.
            Action::Move(_) => (self.shell.focused())
                .and_then(|id| self.shell.window(id))
                .is_some_and(|window| window.is_floating()),
            Action::Spawn(_) => LEVEL_KEYS.contains(&symbol),
            _ => false,
        })
    }

    /// Has the binding of a key repeat like the letters in a program do.
    fn hold_key(&mut self, code: Keycode, symbol: Keysym, bound: Bound) {
        let (rate, delay) = {
            let keyboard = &self.config.input.keyboard;
            (keyboard.repeat_rate, keyboard.repeat_delay)
        };
        if rate == 0 {
            return;
        }
        let interval = Duration::from_secs(1) / rate.into();
        let delay = Timer::from_duration(Duration::from_millis(delay.into()));
        let timer = self.event_loop.insert_source(delay, move |_, _, state| {
            // Other keys, the lock or a new configuration may have changed what it does.
            let modifiers = state.keyboard.modifier_state();
            let goes_on = state.keyboard.pressed_keys().contains(&code)
                && state.bound(Trigger::Key(symbol.raw()), &modifiers) == Some(&bound)
                && state.repeats(&bound, symbol);
            if !goes_on {
                state.held_key = None;
                state.needs_redraw = true;
                return TimeoutAction::Drop;
            }
            state.act(bound.action.clone(), HELD_STEP);
            TimeoutAction::ToDuration(interval)
        });
        match timer {
            Ok(timer) => self.held_key = Some(HeldKey { code, timer }),
            Err(err) => warn!("cannot repeat a key: {err}"),
        }
    }

    /// Has to be called when it may be that nobody says when a key comes up again.
    pub fn let_go_of_key(&mut self) {
        if let Some(key) = self.held_key.take() {
            self.event_loop.remove(key.timer);
            // Whoever is still busy with an earlier size hears about the last one.
            self.needs_redraw = true;
        }
    }

    /// In the overview keys choose a cell. No program gets them, because none is there to
    /// type into, unless it is a launcher.
    fn command_in_overview(
        &self,
        modifiers: &ModifiersState,
        symbol: Keysym,
    ) -> Option<Intercepted> {
        let is_free =
            self.lock.is_none() && self.focused_layer.is_none() && self.demanding_panel().is_none();
        if !self.shell.is_overview() || !is_free || symbol.is_modifier_key() {
            return None;
        }
        if modifiers.ctrl || modifiers.alt || modifiers.logo {
            return Some(Intercepted::Nothing);
        }
        let action = match symbol {
            Keysym::Left | Keysym::h => Action::Look(Side::Left),
            Keysym::Right | Keysym::l => Action::Look(Side::Right),
            Keysym::Up | Keysym::k => Action::Look(Side::Top),
            Keysym::Down | Keysym::j => Action::Look(Side::Bottom),
            Keysym::Return | Keysym::KP_Enter | Keysym::Escape => Action::Overview,
            _ => return Some(Intercepted::Nothing),
        };
        Some(Intercepted::Bound(Bound::to(action), symbol))
    }

    /// The keys that a mode has nothing for reach no program either, or somebody would type
    /// by mistake.
    fn command_in_mode(&self, modifiers: &ModifiersState, symbol: Keysym) -> Option<Intercepted> {
        let (_, mode) = self.mode()?;
        if mode.pass_keys || symbol.is_modifier_key() {
            return None;
        }
        let is_free = !(modifiers.ctrl || modifiers.alt || modifiers.logo);
        Some(match symbol {
            Keysym::Escape if is_free => Intercepted::Bound(Bound::to(Action::Mode(None)), symbol),
            _ => Intercepted::Nothing,
        })
    }

    /// What the keys do while there is a list of windows to choose from.
    fn command_in_switcher(
        &self,
        modifiers: &ModifiersState,
        symbol: Keysym,
    ) -> Option<Intercepted> {
        if symbol.is_modifier_key() {
            return None;
        }
        let action = (self.config.binds).action(symbol, modifiers, self.modifier());
        Some(match (action, Turn::from_key(symbol)) {
            (Some(action @ Action::SwitchWindow { .. }), _) => {
                Intercepted::Bound(Bound::to(action.clone()), symbol)
            }
            (_, Some(turn)) => Intercepted::Turn(turn),
            _ => Intercepted::Nothing,
        })
    }

    /// Does what the key for it would.
    pub fn perform(&mut self, action: Action) {
        self.act(action, KEY_STEP);
    }

    /// `step` is how far windows and edges move, in px, if they do not go to a place of
    /// their own.
    fn act(&mut self, action: Action, step: f64) {
        self.needs_redraw = true;
        let focused = self.shell.focused();
        let is_about_windows = action.is_about_windows();
        // Which actions take the cursor along is the same as in Hyprland.
        let mut takes_cursor = false;
        match action {
            Action::Terminal => {
                self.spawn_one_of("terminal", &self.config.terminal.clone(), TERMINALS);
            }
            Action::Launcher => {
                self.spawn_one_of("launcher", &self.config.launcher.clone(), LAUNCHERS);
            }
            Action::Lock => {
                self.start_locker();
            }
            Action::Spawn(command) => self.spawn(&command),
            Action::Close => {
                let app = focused.and_then(|id| self.apps.get(&id));
                if let Some(toplevel) = app.and_then(App::toplevel) {
                    toplevel.send_close();
                }
            }
            Action::ToggleFloating => {
                if let Some(id) = focused {
                    self.shell.toggle_floating(id);
                }
            }
            Action::ToggleSticky => {
                if let Some(id) = focused {
                    self.shell.toggle_sticky(id);
                }
            }
            Action::ToggleFullscreen(kind) => {
                if let Some(id) = focused {
                    let kind = kind.unwrap_or(self.config.layout.fullscreen);
                    let is_on = self.shell.fullscreen_kind(id) == Some(kind);
                    self.shell.set_fullscreen(id, (!is_on).then_some(kind));
                }
            }
            Action::ToggleSplit => self.shell.toggle_split(),
            Action::NextTab => self.shell.focus_tab(true),
            Action::PreviousTab => self.shell.focus_tab(false),
            Action::Focus(side) => takes_cursor = self.shell.focus_side(side),
            Action::Move(side) => takes_cursor = self.shell.move_side(side, step),
            Action::Join(side) => takes_cursor = self.shell.join_side(side),
            Action::Resize(side) => self.shell.resize_side(side, step),
            Action::Workspace(index) => takes_cursor = self.shell.switch_to(index),
            Action::WorkspaceBeside { back } => {
                let next = self.shell.workspace_beside(back);
                takes_cursor = next.is_some_and(|index| self.shell.switch_to(index));
            }
            Action::LastWorkspace => {
                let last = self.shell.last_workspace();
                takes_cursor = last.is_some_and(|index| self.shell.switch_to(index));
            }
            Action::MoveWorkspace(side) => takes_cursor = self.shell.move_workspace(side),
            Action::SendTo(index) => self.shell.send_to(index),
            Action::Scratchpad => {
                self.shell.toggle_scratchpad();
                takes_cursor = self.is_cursor_elsewhere();
            }
            Action::Summon { app_id, command } => {
                self.summon(app_id, command);
                takes_cursor = self.is_cursor_elsewhere();
            }
            // This knows best itself whether the cursor has to come along.
            Action::GoTo { app_id, command } => self.go_to(app_id, command),
            Action::Stow => {
                if let Some(id) = focused {
                    self.shell.stow(id);
                }
            }
            Action::Look(side) => {
                self.shell.look_side(side);
            }
            Action::Overview => {
                self.close_menu();
                self.shell.toggle_overview();
            }
            // These know best themselves whether the cursor has to come along.
            Action::SwitchWindow { back } => self.switch_window(back),
            Action::ShowWindow(number) => {
                let mut windows = self.apps.keys().copied();
                if let Some(id) = windows.find(|id| id.number() == number) {
                    self.pick(id);
                }
            }
            Action::ShowUrgent => self.show_urgent(),
            Action::ShowKeys => self.guide.toggle(),
            Action::TakeKeys => self.take_keys(),
            Action::ToggleTouchpad => self.toggle_touchpad(),
            Action::SwitchLayout(to) => self.switch_layout(to),
            // A held key goes on in smaller steps.
            Action::Zoom(Zoom::In) => self.magnifier.zoom(step / KEY_STEP),
            Action::Zoom(Zoom::Out) => self.magnifier.zoom(-step / KEY_STEP),
            Action::Zoom(Zoom::Off) => self.magnifier.stop(),
            Action::Mode(name) => self.change_mode(name),
            Action::ScreensOff => self.darken(),
            Action::Reload => self.reload_config(),
            Action::Quit => self.stop.stop(),
            Action::None => {}
        }
        if is_about_windows {
            self.focused_layer = None;
        }
        if takes_cursor {
            self.bring_cursor();
        }
    }

    /// Whether the next movement of the mouse would take the focus away from the window that
    /// has it.
    fn is_cursor_elsewhere(&self) -> bool {
        let cursor = self.pointer.current_location().into();
        let focused = self.shell.focused();
        focused.is_some() && self.shell.window_at(cursor) != focused
    }

    /// Brings the window of a program or puts it away, or starts the program.
    fn summon(&mut self, app_id: String, command: Option<String>) {
        let ids = self.windows_of(&app_id);
        let has_own_key = |id: &&WindowId| self.shell.has_own_key(**id);
        if let Some(id) = ids.iter().find(has_own_key).or(ids.first()) {
            return self.shell.toggle_own(*id);
        }
        self.start_awaited(app_id, command, true);
    }

    /// Goes to the window of a program that was used last, or from there to the next one, or
    /// starts the program.
    fn go_to(&mut self, app_id: String, command: Option<String>) {
        let ids = self.windows_of(&app_id);
        let now = (self.shell.focused()).and_then(|id| ids.iter().position(|it| *it == id));
        let next = match now {
            // In the order in which they have been opened, so that all of them have their turn.
            Some(index) => ids.get((index + 1) % ids.len()).copied(),
            None => self
                .windows_by_use()
                .into_iter()
                .find(|id| ids.contains(id)),
        };
        match next {
            Some(id) => self.pick(id),
            None => self.start_awaited(app_id, command, false),
        }
    }

    /// The windows of a program, the oldest one first.
    fn windows_of(&self, app_id: &str) -> Vec<WindowId> {
        let is_it = |id: &WindowId| {
            let toplevel = self.apps[id].toplevel();
            toplevel.is_some_and(|toplevel| names(toplevel)[0] == app_id)
        };
        self.apps.keys().copied().filter(is_it).collect()
    }

    fn start_awaited(&mut self, app_id: String, command: Option<String>, is_summoned: bool) {
        // Somebody who presses the key again because the program takes its time does not
        // want it twice.
        let now = self.now();
        let is_on_its_way =
            |other: &Awaited| other.app_id == app_id && now - other.since < SUMMONING_TIME;
        if self.awaited.as_ref().is_some_and(is_on_its_way) {
            return;
        }
        match command {
            Some(command) => {
                self.awaited = Some(Awaited {
                    app_id,
                    since: now,
                    is_summoned,
                });
                self.spawn(&command);
            }
            None => {
                let action = if is_summoned { "scratchpad" } else { "go-to" };
                self.remark(format!(
                    "There is no window of {app_id}\nThe key for it can start the program as \
                     well: \"{action} {app_id} <command>\""
                ));
            }
        }
    }

    /// Says whether there is a program that may lock the screen now.
    pub fn start_locker(&mut self) -> bool {
        let command = self.choose("locker", &self.config.locker.clone(), LOCKERS);
        let is_there = command.is_some();
        if let Some(command) = command {
            self.try_locker(command, Vec::new());
        }
        is_there
    }

    /// If it ends without having locked the screen, it is the turn of the next one that is
    /// installed: another lock than usual is better than none. `failed` are those that have
    /// tried it already.
    fn try_locker(&mut self, command: String, mut failed: Vec<String>) {
        let start = self.now();
        let env = self.surroundings();
        let name = command.clone();
        self.launch(&command, &env, move |state, status| {
            let is_open = state.lock.as_ref().is_none_or(Lock::is_abandoned);
            let has_locked = state.last_locked.is_some_and(|locked| locked >= start);
            if status.success() || has_locked || !is_open {
                return;
            }
            warn!("{name:?} has not locked the screen, it ended with {status}");
            failed.push(name.clone());
            let is_next = |other: &&&str| {
                let program = program_of(other);
                is_installed(program) && !failed.iter().any(|it| program_of(it) == program)
            };
            let next = LOCKERS.iter().find(is_next).map(|next| (*next).to_owned());
            let advice = format!("Run this in a terminal to see why: {}", failed[0]);
            match next {
                Some(next) => {
                    // Nobody could read it before.
                    state.remark_once_unlocked(format!(
                        "{} could not lock the screen, so {next} did\n{advice}",
                        failed.join(" and "),
                    ));
                    state.try_locker(next, std::mem::take(&mut failed));
                }
                None => state.remark(format!("The screen is not locked\n{advice}")),
            }
        });
    }

    fn spawn_one_of(&mut self, name: &str, configured: &str, candidates: &[&str]) {
        if let Some(command) = self.choose(name, configured, candidates) {
            self.spawn(&command);
        }
    }

    /// The command to run for something. `name` is what the configuration calls it.
    fn choose(&mut self, name: &str, configured: &str, candidates: &[&str]) -> Option<String> {
        let installed = (candidates.iter()).find(|command| is_installed(program_of(command)));
        let command = match (configured, installed) {
            ("", None) => {
                let known: Vec<_> = candidates.iter().map(|it| program_of(it)).collect();
                self.remark(format!(
                    "There is no {name} to run\nNone of these is installed: {}. Another one can \
                     be set as \"{name}\" in the configuration.",
                    known.join(", ")
                ));
                return None;
            }
            ("", Some(command)) => command,
            (command, _) => command,
        };
        Some(command.to_owned())
    }

    fn spawn(&mut self, command: &str) {
        let env = self.surroundings();
        self.run(command, &env);
    }

    /// What a command hears that somebody has just asked for: its window may take them to
    /// where it opens, and where they are.
    fn surroundings(&mut self) -> Vec<(&'static str, String)> {
        let token = self.protocols.invitation();
        let mut env = vec![
            ("XDG_ACTIVATION_TOKEN", token.clone()),
            ("DESKTOP_STARTUP_ID", token),
        ];
        if let Some(screen) = self.shell.screens().get(self.shell.active_screen()) {
            env.push(("AURA_OUTPUT", screen.name.clone()));
        }
        let focused = self.shell.focused();
        if let Some(place) = focused.and_then(|id| self.shell.contents_in_view(id)) {
            env.push(("AURA_WINDOW", geometry(place)));
        }
        env
    }

    pub fn run(&self, command: &str, env: &[(&str, String)]) {
        let (name, start) = (command.to_owned(), Instant::now());
        self.launch(command, env, move |state, status| {
            // Some programs end like the last command that was typed into them.
            let is_early = start.elapsed() < FAILING_TIME;
            if is_early && status.code() == Some(NOT_FOUND) {
                state.remark(format!("A program is not installed\nThis needs it: {name}"));
            }
        });
    }

    /// Runs a command, and calls back when it has ended.
    fn launch(
        &self,
        command: &str,
        env: &[(&str, String)],
        mut ended: impl FnMut(&mut Self, ExitStatus) + 'static,
    ) {
        info!("running {command:?}");
        let mut program = self.program("/bin/sh");
        program.args(["-c", command]);
        program.envs(env.iter().map(|(name, value)| (name, value)));
        let mut child = match program.spawn() {
            Ok(child) => child,
            Err(err) => return warn!("cannot run {command:?}: {err}"),
        };
        // Somebody has to wait for it to end, or it stays as a zombie.
        let watched = when_ended(
            &self.event_loop,
            Pid::from_child(&child),
            move |state| match child.wait() {
                Ok(status) => ended(state, status),
                Err(err) => warn!("cannot tell how a program ended: {err}"),
            },
        );
        if let Err(err) = watched {
            warn!("cannot tell when {command:?} ends: {err}");
        }
    }

    /// A program that will run inside aura.
    pub fn program(&self, path: &str) -> Command {
        let mut program = Command::new(path);
        program
            .env("XDG_CURRENT_DESKTOP", "aura")
            .env("XDG_SESSION_TYPE", "wayland");
        for (name, value) in &self.config.environment.0 {
            match value {
                Some(value) => program.env(name, value),
                None => program.env_remove(name),
            };
        }
        program
            .env("WAYLAND_DISPLAY", &self.socket)
            .stdin(Stdio::null())
            // Out of reach of a ctrl+c meant for aura.
            .process_group(0);
        match &self.x11 {
            Some(x11) => program.env("DISPLAY", x11.name()),
            // Inherited from the desktop aura is nested in. X11 programs would
            // open over there.
            None => program.env_remove("DISPLAY"),
        };
        files::leave_as_usual(&mut program);
        program
    }

    /// The windows on the screen of a laptop that somebody has closed go to another one, and
    /// come back when it is opened.
    fn on_lid(&mut self, is_closed: bool) {
        if self.backend.set_lid(is_closed) {
            info!("the lid is {}", if is_closed { "closed" } else { "open" });
            tty::connect(self);
        }
    }

    // --- pointer -----------------------------------------------------------

    pub fn on_motion(&mut self, to: Point<f64, Logical>, time: u32) {
        let Some(screen) = self.shell.screen_at(to.into()) else {
            return;
        };
        let to = self.shell.screens()[screen].closest(to.into());
        self.shell.pointer_moved(to);

        self.point_at_list(to);

        let location = Point::from(to);
        let under = self.under(location);
        self.follow(&under, to);
        self.linger(&under);
        self.point_at(location, &under, time);
        self.carry_attached(under.surface, location, time);
        self.needs_redraw |= self.backend.draws_cursor()
            || self.drag_icon.is_some()
            || self.captures.are_wanted()
            || self.magnifier.is_on();
    }

    /// Focuses the window under the cursor if that is wanted. In the overview, one can point
    /// at an empty cell as well.
    pub fn follow(&mut self, under: &Under, cursor: Vec2) {
        // Not only when the cursor comes from another window: keys, menus, panels and new
        // windows take the focus away from one that it never leaves. Behind a launcher the
        // focus stays where the next window is meant to open.
        let follows = self.config.input.focus_follows_mouse
            && !self.pointer.is_grabbed()
            && !self.switcher.is_open()
            && self.demanding_panel().is_none();
        if let Some(id) = under.window.filter(|_| follows) {
            self.shell.hover(id);
            self.focused_layer = None;
        } else if follows && under.layer.is_none() {
            self.shell.point_out(cursor);
        }
    }

    /// Takes the cursor to the focused window. If it stayed over another one, the next
    /// movement of the mouse would give the focus back to that. For the same reason no
    /// menu stays open.
    pub fn bring_cursor(&mut self) {
        self.close_menu();
        // In a window of another desktop the cursor is not ours to move, and something in
        // the hand would come along.
        let is_free = !self.backend.is_nested() && !self.pointer.is_grabbed();
        if !is_free || !self.config.input.cursor_follows_focus || self.lock.is_some() {
            return;
        }
        if let Some(to) = self.shell.middle() {
            self.move_cursor(to);
        }
    }

    /// Something that floats may be in front of what the cursor is meant to be on. It does
    /// not get the focus, because nobody has pointed at it.
    fn move_cursor(&mut self, to: Vec2) {
        self.shell.pointer_moved(to);
        let location = Point::from(to);
        let under = self.under(location);
        self.point_at(location, &under, self.milliseconds());
        self.needs_redraw = true;
    }

    /// The screen the cursor is on, and where it is from its top left corner.
    pub fn cursor_on_screen(&self) -> Option<(String, Vec2)> {
        let at = Vec2::from(self.pointer.current_location());
        let screen = &self.shell.screens()[self.shell.screen_at(at)?];
        Some((screen.name.clone(), at - screen.area.min()))
    }

    /// Has to be called when screens have changed, with where the cursor was before. It
    /// moves with its screen, and does not vanish with it.
    pub fn keep_cursor(&mut self, (name, at): (String, Vec2)) {
        let screen = (self.shell.screen_named(&name)).map(|index| &self.shell.screens()[index]);
        let to = match screen {
            Some(screen) => Some(screen.closest(screen.area.min() + at)),
            None => self.shell.middle(),
        };
        if let Some(to) = to.filter(|to| *to != self.pointer.current_location().into()) {
            self.move_cursor(to);
        }
    }

    /// Hides the cursor once nobody has used the mouse for as long as configured.
    fn await_rest(&mut self) {
        self.moved = self.now();
        if self.config.cursor.hide_after == 0 || self.awaits_rest {
            return;
        }
        let rest = Timer::from_duration(Duration::from_secs(self.config.cursor.hide_after.into()));
        let waits = self.event_loop.insert_source(rest, |_, _, state| {
            let left = f64::from(state.config.cursor.hide_after) - (state.now() - state.moved);
            if left > 0.0 {
                return TimeoutAction::ToDuration(Duration::from_secs_f64(left));
            }
            state.awaits_rest = false;
            // Whoever holds something wants to see where.
            if state.config.cursor.hide_after > 0 && !state.pointer.is_grabbed() {
                state.needs_redraw |= state.cursor.step_aside();
            }
            TimeoutAction::Drop
        });
        self.awaits_rest = waits.is_ok();
    }

    /// A button goes down or comes up again.
    pub fn press(&mut self, button: u32, state: ButtonState, time: u32) {
        let serial = SERIAL_COUNTER.next_serial();
        let pointer = self.pointer.clone();
        self.needs_redraw = true;

        if state == ButtonState::Released && self.captured_buttons.remove(&button) {
            return self.release(Held::Button(button));
        }
        if state == ButtonState::Pressed && self.is_list_shown() && !pointer.is_grabbed() {
            self.captured_buttons.insert(button);
            let at = pointer.current_location().into();
            return self.click_list(at, button == BUTTON_LEFT);
        }
        if state == ButtonState::Pressed {
            self.close_menu_elsewhere(pointer.current_location());
            self.close_guide();
            if let Some(bound) = self.bound_to_button(button) {
                self.captured_buttons.insert(button);
                self.use_up_mode();
                self.await_release(Held::Button(button), &bound);
                return self.perform(bound.action);
            }
        }
        if state == ButtonState::Pressed && !pointer.is_grabbed() {
            let location = pointer.current_location();
            let under = self.under(location);
            let held = self.modifier().is_pressed(&self.keyboard.modifier_state());
            let purpose = match button {
                // A tab is ours, so it takes no key to pull at it.
                BUTTON_LEFT if held || under.tab.is_some() => Some(Purpose::Drag),
                BUTTON_RIGHT if held => Some(Purpose::Resize([None, None])),
                _ => None,
            };
            let start = |focus| GrabStartData {
                focus,
                button,
                location,
            };
            let is_panel = under.layer.is_some();
            self.focused_layer = under
                .layer
                .filter(|panel| panel.can_receive_keyboard_focus());
            if self.shell.is_overview() && !is_panel {
                if button == BUTTON_LEFT {
                    self.grab_in_overview(under.window, start(None), serial);
                }
            } else if let Some(id) = under.tab.or(under.window) {
                self.used = Some((id, self.now()));
                self.shell.focus(id);
                if let Some(purpose) = purpose {
                    self.grab_window(id, purpose, start(None), serial);
                }
            }
        }

        if state == ButtonState::Released {
            self.announce_drop(button);
            // Buttons in programs do what they do when they are let go.
            self.used = self.used.map(|(id, _)| (id, self.now()));
        }
        let held = self.held_by_client();
        // If the pointer was just grabbed no client gets to see this.
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state,
                serial,
                time,
            },
        );
        pointer.frame(self);
        if let Some(start) = held.filter(|_| !pointer.is_grabbed()) {
            self.let_go(&start, time);
        }
    }

    /// What a button is bound to, if that may happen now. It is about the window under the
    /// cursor, which has the focus from now on.
    fn bound_to_button(&mut self, button: u32) -> Option<Bound> {
        if self.pointer.is_grabbed() {
            return None;
        }
        let bound = self.bound_to_hand(Trigger::button(button))?.clone();
        self.focus_under_cursor();
        Some(bound)
    }

    pub fn focus_under_cursor(&mut self) {
        let under = self.under(self.pointer.current_location());
        if under.layer.is_none()
            && !self.shell.is_overview()
            && let Some(id) = under.tab.or(under.window)
        {
            self.focused_layer = None;
            self.shell.focus(id);
        }
    }

    /// The same for anything else than a key. The keys of the keyboard that a program has
    /// asked for include these.
    fn bound_to_hand(&self, trigger: Trigger) -> Option<&Bound> {
        let bound = self.bound(trigger, &self.keyboard.modifier_state())?;
        (!self.gives_all_keys() || bound.action == Action::TakeKeys).then_some(bound)
    }

    pub fn action_of_hand(&self, trigger: Trigger) -> Option<Action> {
        let bound = self.bound_to_hand(trigger)?;
        Some(bound.action.clone())
    }

    /// A client keeps the pointer for as long as a button is held, wherever the cursor
    /// goes. Afterwards it is the turn of what is under the cursor, as if it had just
    /// come there.
    fn let_go(&mut self, start: &GrabStartData<Self>, time: u32) {
        let location = self.pointer.current_location();
        let under = self.under(location);
        let surface = |focus: &Option<(WlSurface, _)>| focus.as_ref().map(|(it, _)| it.clone());
        if surface(&start.focus) == surface(&under.surface) {
            return;
        }
        if self.under(start.location).window != under.window {
            self.follow(&under, location.into());
        }
        self.point_at(location, &under, time);
    }

    fn on_axis<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) {
        let is_ours = self.turn_list::<B>(event)
            || self.turn_bound_wheel::<B>(event)
            || self.pull_workspace::<B>(event);
        if is_ours {
            return;
        }
        let source = event.source();
        let speed = self.scroll_speed(source);
        let mut frame = AxisFrame::new(event.time_msec()).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let steps = event.amount_v120(axis).map(|steps| steps * speed);
            let amount = (event.amount(axis).map(|amount| amount * speed))
                .unwrap_or_else(|| steps.unwrap_or(0.0) * 15.0 / 120.0);
            if amount != 0.0 {
                frame = frame
                    .relative_direction(axis, event.relative_direction(axis))
                    .value(axis, amount);
                if let Some(steps) = steps {
                    frame = frame.v120(axis, steps as i32);
                }
            } else if source == AxisSource::Finger {
                // Lifting the fingers is what starts kinetic scrolling.
                frame = frame.stop(axis);
            }
        }
        let pointer = self.pointer.clone();
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    /// How much further than usual programs scroll. In a window that is up to the desktop
    /// around it.
    fn scroll_speed(&self, source: AxisSource) -> f64 {
        let input = &self.config.input;
        match source {
            _ if self.backend.is_nested() => 1.0,
            AxisSource::Finger => input.touchpad.scroll_speed,
            _ => input.mouse.scroll_speed,
        }
    }

    /// While there is a list of windows, the wheel goes through that. Says whether it does.
    fn turn_list<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
        // Fingers that were scrolling before it came up still have to let go of that.
        let goes_on = event.source() == AxisSource::Finger && self.scrolling.is_workspace.is_some();
        if !self.is_list_shown() || goes_on {
            return false;
        }
        for side in self.scrolling.turn(wheel_steps::<B>(event)) {
            self.turn(match side {
                Side::Left | Side::Top => Turn::Back,
                Side::Right | Side::Bottom => Turn::Next,
            });
        }
        true
    }

    /// Does what the wheel is bound to together with the modifiers that are held, for each
    /// notch. Says whether that is anything.
    fn turn_bound_wheel<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
        if !matches!(event.source(), AxisSource::Wheel | AxisSource::WheelTilt) {
            return false;
        }
        let steps = wheel_steps::<B>(event);
        let is_bound = |state: &Self, side| state.action_of_hand(Trigger::Wheel(side));
        if sides_of(steps).all(|side| is_bound(self, side).is_none()) {
            return false;
        }
        for side in self.scrolling.turn(steps) {
            if let Some(action) = is_bound(self, side) {
                self.perform(action);
            }
        }
        true
    }

    /// With the modifier held it is the workspace that scrolls, and not what is in a
    /// window. Says whether that is so.
    fn pull_workspace<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
        let is_held = self.modifier().is_pressed(&self.keyboard.modifier_state());
        let amount = |axis| event.amount(axis).unwrap_or(0.0);
        let by = vec2(amount(Axis::Horizontal), amount(Axis::Vertical));
        let source = event.source();
        let is_wanted = is_held && self.lock.is_none();
        match source {
            AxisSource::Finger => {
                let has_ended = by == Vec2::ZERO;
                let is_ours = *(self.scrolling.is_workspace).get_or_insert(is_wanted);
                if has_ended {
                    self.scrolling.is_workspace = None;
                }
                if is_ours {
                    self.pull(by, event.time_msec());
                }
                is_ours
            }
            AxisSource::Continuous if is_wanted || self.scrolling.pulled.is_some() => {
                self.pull(by, event.time_msec());
                self.await_silence();
                true
            }
            AxisSource::Wheel | AxisSource::WheelTilt if is_wanted => {
                self.turn_wheel(wheel_steps::<B>(event));
                true
            }
            _ => false,
        }
    }

    /// Has the workspace follow by so many px. Nothing at all means that it was let go.
    fn pull(&mut self, by: Vec2, time: u32) {
        let now = self.time_of(time);
        match by {
            Vec2::ZERO => self.shell.end_scroll(now),
            _ => self.shell.scroll(by, now),
        }
        self.needs_redraw = true;
    }

    /// Lets go of the workspace once nothing has pulled at it for a while.
    fn await_silence(&mut self) {
        let now = self.now();
        if self.scrolling.pulled.replace(now).is_some() {
            return;
        }
        let silence = Timer::from_duration(Duration::from_secs_f64(SILENCE));
        let waits = self.event_loop.insert_source(silence, |_, _, state| {
            let quiet = state.now() - state.scrolling.pulled.unwrap_or_default();
            if quiet < SILENCE {
                return TimeoutAction::ToDuration(Duration::from_secs_f64(SILENCE - quiet));
            }
            state.scrolling.pulled = None;
            state.shell.end_scroll(state.now());
            state.needs_redraw = true;
            TimeoutAction::Drop
        });
        if let Err(err) = waits {
            warn!("cannot wait for the end of scrolling: {err}");
            self.scrolling.pulled = None;
            self.shell.end_scroll(now);
        }
    }

    /// Each notch of a wheel shows the next cell. Most have only one direction, so shift
    /// turns up and down into left and right.
    fn turn_wheel(&mut self, mut steps: Vec2) {
        if self.keyboard.modifier_state().shift && self.modifier() != Modifier::Shift {
            steps = vec2(steps.y, steps.x);
        }
        for side in self.scrolling.turn(steps) {
            self.shell.look_side(side);
        }
        self.needs_redraw = true;
    }

    // --- touchpad ----------------------------------------------------------

    fn toggle_touchpad(&mut self) {
        let config = &self.config.input;
        let is_on = self
            .backend
            .tty()
            .and_then(|tty| tty.toggle_touchpads(config));
        match is_on {
            Some(true) => self.mention("The touchpad is on".into()),
            Some(false) => self.mention("The touchpad is off\nThe same key brings it back.".into()),
            None => {}
        }
    }

    /// Fingers that swipe together take hold of the window under the cursor, which then
    /// follows them, or of the whole workspace. If either takes another number of them, the
    /// program there may make something of it.
    fn on_swipe_begin<B: InputBackend>(&mut self, event: &B::GestureSwipeBeginEvent) {
        let pointer = self.pointer.clone();
        let fingers = event.fingers();
        if self.begin_swipe(fingers) {
            return;
        }
        let touchpad = &self.config.input.touchpad;
        let carries = fingers == touchpad.carry_fingers;
        let browses = fingers == touchpad.workspace_fingers;
        self.passes_swipe = !carries && !browses;
        if self.passes_swipe {
            let event = GestureSwipeBeginEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time: event.time_msec(),
                fingers,
            };
            return pointer.gesture_swipe_begin(self, &event);
        }
        let location = pointer.current_location();
        let under = self.under(location);
        let window = under.tab.or(under.window).filter(|_| carries);
        if window.is_none() && browses {
            self.begin_browsing();
        }
        if pointer.is_grabbed() {
            return;
        }
        if let Some(id) = window {
            let start = GrabStartData {
                focus: None,
                button: FINGERS,
                location,
            };
            self.focused_layer = None;
            self.grab_window(id, Purpose::Drag, start, SERIAL_COUNTER.next_serial());
            self.carried_by_fingers = Some(self.time_of(event.time_msec()));
        }
    }

    fn on_swipe_end(&mut self, time: u32, cancelled: bool) {
        if self.sign.take().is_some() {
            return;
        }
        if std::mem::take(&mut self.passes_swipe) {
            let serial = SERIAL_COUNTER.next_serial();
            let event = GestureSwipeEndEvent {
                serial,
                time,
                cancelled,
            };
            return self.pointer.clone().gesture_swipe_end(self, &event);
        }
        if self.browses.is_some() {
            return self.end_browsing(time);
        }
        let Some(moved) = self.carried_by_fingers else {
            return;
        };
        // It is as fast as it was before the first finger was lifted.
        let now = self.time_of(time);
        self.shell.end_drag(match now - moved < LIFTING_TIME {
            true => moved,
            false => now,
        });
        let pointer = self.pointer.clone();
        pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
        pointer.frame(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_written_like_grim_reads_them() {
        let place = Rect::new(808.0, 10.0, 782.0, 880.0);
        assert_eq!(geometry(place), "808,10 782x880");
    }
}
