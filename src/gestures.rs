//! Fingers on a touchpad that move together, and who gets to hear of it: something that is
//! bound to it, a window that they carry, the workspaces, or else the program that is
//! pointed at.

use smithay::backend::input::{
    Event, GestureBeginEvent, GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _,
    InputBackend,
};
use smithay::input::pointer::{
    GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent, GesturePinchEndEvent,
    GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent,
    GrabStartData,
};
use smithay::utils::SERIAL_COUNTER;

use crate::grabs::{FINGERS, Purpose};
use crate::state::Aura;

/// How long it takes at most to lift all fingers off a touchpad, in seconds.
/// While that goes on nothing is heard of the ones that still move.
const LIFTING_TIME: f64 = 0.1;

impl Aura {
    /// Fingers that swipe together take hold of the window under the cursor, which then
    /// follows them, or of the whole workspace. If either takes another number of them, the
    /// program there may make something of it.
    pub fn on_swipe_begin<B: InputBackend>(&mut self, event: &B::GestureSwipeBeginEvent) {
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

    pub fn on_swipe<B: InputBackend>(&mut self, event: &B::GestureSwipeUpdateEvent) {
        let (time, delta) = (event.time_msec(), event.delta());
        let pointer = self.pointer.clone();
        if self.sign.is_some() {
            self.swipe(delta.into());
        } else if self.carried_by_fingers.is_some() {
            self.carried_by_fingers = Some(self.time_of(time));
            self.on_motion(pointer.current_location() + delta, time);
        } else if self.browses.is_some() {
            self.browse(delta, time);
        } else if self.passes_swipe {
            pointer.gesture_swipe_update(self, &GestureSwipeUpdateEvent { time, delta });
        }
    }

    pub fn on_swipe_end(&mut self, time: u32, cancelled: bool) {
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

    pub fn on_pinch_begin<B: InputBackend>(&mut self, event: &B::GesturePinchBeginEvent) {
        let fingers = event.fingers();
        if self.begin_pinch(fingers) {
            return;
        }
        let event = GesturePinchBeginEvent {
            serial: SERIAL_COUNTER.next_serial(),
            time: event.time_msec(),
            fingers,
        };
        self.pointer.clone().gesture_pinch_begin(self, &event);
    }

    pub fn on_pinch<B: InputBackend>(&mut self, event: &B::GesturePinchUpdateEvent) {
        if self.sign.is_some() {
            return self.pinch(event.scale());
        }
        let event = GesturePinchUpdateEvent {
            time: event.time_msec(),
            delta: event.delta(),
            scale: event.scale(),
            rotation: event.rotation(),
        };
        self.pointer.clone().gesture_pinch_update(self, &event);
    }

    pub fn on_pinch_end(&mut self, time: u32, cancelled: bool) {
        if self.sign.take().is_some() {
            return;
        }
        let event = GesturePinchEndEvent {
            serial: SERIAL_COUNTER.next_serial(),
            time,
            cancelled,
        };
        self.pointer.clone().gesture_pinch_end(self, &event);
    }

    /// Fingers that lie still, which often stops something that still moves.
    pub fn on_hold_begin<B: InputBackend>(&mut self, event: &B::GestureHoldBeginEvent) {
        let event = GestureHoldBeginEvent {
            serial: SERIAL_COUNTER.next_serial(),
            time: event.time_msec(),
            fingers: event.fingers(),
        };
        self.pointer.clone().gesture_hold_begin(self, &event);
    }

    pub fn on_hold_end(&mut self, time: u32, cancelled: bool) {
        let event = GestureHoldEndEvent {
            serial: SERIAL_COUNTER.next_serial(),
            time,
            cancelled,
        };
        self.pointer.clone().gesture_hold_end(self, &event);
    }
}
