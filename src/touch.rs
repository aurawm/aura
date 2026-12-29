//! Touchscreens.
//!
//! A program that knows about fingers hears of all of them. Everywhere else, the first one
//! does what the mouse would do with its left button: on tabs and borders, in the overview,
//! on whatever has something in the way of aura, and in programs that only know mice.

use smithay::backend::input::{AbsolutePositionEvent, ButtonState, InputBackend, TouchSlot};
use smithay::input::pointer::GrabStartData;
use smithay::input::touch::{DownEvent, MotionEvent, TouchHandle, UpEvent};
use smithay::output::Output;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Serial, Size};
use tracing::info;

use crate::grabs::Purpose;
use crate::input::BUTTON_LEFT;
use crate::shell::WindowId;
use crate::state::{Aura, area};

/// The beginnings of the names of screens that are part of a computer.
const BUILT_IN: [&str; 3] = ["eDP-", "LVDS-", "DSI-"];

#[derive(Debug, Default)]
pub struct Fingers {
    /// How many devices there are that can feel them.
    devices: usize,
    /// The one that takes the place of the mouse.
    as_mouse: Option<TouchSlot>,
    /// Those that programs hear of, and where they are.
    theirs: Vec<(TouchSlot, Point<f64, Logical>)>,
}

impl Aura {
    /// Programs only prepare for fingers if there is something that can feel them.
    pub fn add_touchscreen(&mut self) {
        self.fingers.devices += 1;
        if self.fingers.devices == 1 {
            info!("there is a touchscreen");
            self.seat.add_touch();
        }
    }

    pub fn remove_touchscreen(&mut self) {
        self.fingers.devices = self.fingers.devices.saturating_sub(1);
        if self.fingers.devices == 0 {
            self.lift_all(self.milliseconds());
            self.seat.remove_touch();
        }
    }

    /// The screen that somebody touches.
    fn touched_output(&self) -> Option<&Output> {
        let wanted = &self.config.input.touchscreen.output;
        let mut outputs = self.outputs.iter();
        if !wanted.is_empty() {
            return outputs.find(|output| output.name() == *wanted);
        }
        let is_built_in =
            |output: &&Output| BUILT_IN.iter().any(|kind| output.name().starts_with(kind));
        outputs.find(is_built_in).or(self.outputs.first())
    }

    /// Where a finger is. It feels the screen as it was built, however that is turned.
    pub fn touched_at<B: InputBackend>(
        &self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Option<Point<f64, Logical>> {
        let output = self.touched_output()?;
        let (area, turned) = (area(output), output.current_transform());
        let size: Size<i32, Logical> = turned.invert().transform_size(area.size().into());
        let at = event.position_transformed(size);
        Some(Point::from(area.min()) + turned.transform_point_in(at, &size.to_f64()))
    }

    pub fn on_finger_down(&mut self, slot: TouchSlot, at: Point<f64, Logical>, time: u32) {
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        self.needs_redraw |= self.cursor.step_aside();
        // A hand that holds something with one finger does not do anything else with others.
        if self.fingers.as_mouse.is_some() {
            return;
        }
        let under = self.under(at);
        let is_held = self.modifier().is_pressed(&self.keyboard.modifier_state());
        let is_ours = is_held || self.is_list_shown() || self.guide.is_open();
        let focus = (under.surface).filter(|(it, _)| !is_ours && self.has_object(it, "wl_touch"));
        if focus.is_none() {
            if !touch.is_grabbed() {
                self.fingers.as_mouse = Some(slot);
                self.on_motion(at, time);
                self.press(BUTTON_LEFT, ButtonState::Pressed, time);
            }
            return;
        }

        self.attend(at);
        self.fingers.theirs.push((slot, at));
        let event = DownEvent {
            slot,
            location: at,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        touch.down(self, focus, &event);
    }

    /// Something else than the mouse touches this, and the program will hear of it. What is
    /// there gets the focus.
    pub fn attend(&mut self, at: Point<f64, Logical>) {
        self.shell.pointer_moved(at.into());
        self.close_menu_elsewhere(at);
        self.needs_redraw = true;
        if self.menu.is_some() || self.lock.is_some() {
            return;
        }
        let under = self.under(at);
        self.focused_layer = (under.layer).filter(|panel| panel.can_receive_keyboard_focus());
        if let Some(id) = under.window {
            self.used = Some((id, self.now()));
            self.shell.focus(id);
        }
    }

    pub fn on_finger_motion(&mut self, slot: TouchSlot, at: Point<f64, Logical>, time: u32) {
        if self.fingers.as_mouse == Some(slot) {
            return self.on_motion(at, time);
        }
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        let mut theirs = self.fingers.theirs.iter_mut();
        let Some((_, last)) = theirs.find(|(other, _)| *other == slot) else {
            return;
        };
        *last = at;
        self.needs_redraw |= self.drag_icon.is_some();
        // Only something that is dragged goes by what is there now.
        let under = self.under(at).surface;
        let event = MotionEvent {
            slot,
            location: at,
            time,
        };
        touch.motion(self, under, &event);
    }

    pub fn on_finger_up(&mut self, slot: TouchSlot, time: u32) {
        if self.fingers.as_mouse == Some(slot) {
            self.fingers.as_mouse = None;
            return self.press(BUTTON_LEFT, ButtonState::Released, time);
        }
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        self.fingers.theirs.retain(|(other, _)| *other != slot);
        self.used = self.used.map(|(id, _)| (id, self.now()));
        let serial = SERIAL_COUNTER.next_serial();
        touch.up(self, &UpEvent { slot, serial, time });
    }

    pub fn on_finger_frame(&mut self) {
        if let Some(touch) = self.seat.get_touch() {
            touch.frame(self);
        }
    }

    /// Nothing that the fingers have done so far counts, or they are gone.
    pub fn lift_all(&mut self, time: u32) {
        if self.fingers.as_mouse.take().is_some() {
            self.press(BUTTON_LEFT, ButtonState::Released, time);
        }
        if let Some(touch) = self.seat.get_touch() {
            self.cancel_fingers(&touch, time);
        }
    }

    fn cancel_fingers(&mut self, touch: &TouchHandle<Self>, time: u32) {
        // Smithay 0.7.1 leaves out those that nothing has happened to since the last frame.
        for (slot, location) in std::mem::take(&mut self.fingers.theirs) {
            let event = MotionEvent {
                slot,
                location,
                time,
            };
            touch.motion(self, None, &event);
        }
        touch.cancel(self);
    }

    /// Whether the program that has drawn this uses an interface. So it says that it wants
    /// to hear of fingers, for example.
    pub fn has_object(&self, surface: &WlSurface, interface: &str) -> bool {
        let Some(client) = surface.client() else {
            return false;
        };
        let mut knows = false;
        let display = self.display.backend_handle();
        let _ = display.with_all_objects_for(client.id(), |object| {
            knows |= object.interface().name == interface;
        });
        knows
    }

    /// Where something is that is being dragged from one program to another.
    pub fn dragged_at(&self) -> Point<f64, Logical> {
        let finger = self.fingers.theirs.first().map(|(_, at)| *at);
        finger.unwrap_or(self.pointer.current_location())
    }

    /// A program wants its window to be carried or resized by the finger that has touched
    /// it just now. From here on the finger is the mouse, and the program hears no more
    /// of it.
    pub fn grab_for_finger(
        &mut self,
        id: WindowId,
        touch: &TouchHandle<Self>,
        serial: Serial,
        purpose: Purpose,
    ) {
        let Some(start) = touch.grab_start_data() else {
            return;
        };
        let owner = self.apps.get(&id).and_then(|app| app.surface());
        let is_own = |(surface, _): &(WlSurface, _)| {
            (owner.as_ref()).is_some_and(|owner| surface.id().same_client_as(&owner.id()))
        };
        if !start.focus.as_ref().is_some_and(is_own) || self.pointer.is_grabbed() {
            return;
        }
        let at = (self.fingers.theirs.iter()).find(|(slot, _)| *slot == start.slot);
        let at = at.map_or(start.location, |(_, at)| *at);
        self.cancel_fingers(touch, self.milliseconds());
        self.fingers.as_mouse = Some(start.slot);
        self.grab_as_mouse(id, purpose, start.location, at, serial);
    }

    /// Takes hold of a window as if the left button had gone down on it at `start`. Whatever
    /// did that is somewhere else by now.
    pub fn grab_as_mouse(
        &mut self,
        id: WindowId,
        purpose: Purpose,
        start: Point<f64, Logical>,
        now: Point<f64, Logical>,
        serial: Serial,
    ) {
        let time = self.milliseconds();
        self.on_motion(start, time);
        let start = GrabStartData {
            focus: None,
            button: BUTTON_LEFT,
            location: start,
        };
        self.grab_window(id, purpose, start, serial);
        self.on_motion(now, time);
    }
}
