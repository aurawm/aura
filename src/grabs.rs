//! While a window is being dragged or resized the pointer belongs to us, and
//! no client gets to see it.

use smithay::desktop::PopupPointerGrab;
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, CursorIcon, Focus, GestureHoldBeginEvent, GestureHoldEndEvent,
    GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
    GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab,
    PointerInnerHandle, RelativeMotionEvent,
};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Serial};
use smithay::wayland::shell::xdg::ToplevelSurface;

use crate::geom::Vec2;
use crate::layout::Side;
use crate::shell::{Edges, WindowId};
use crate::state::Aura;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Drag,
    /// By these edges, or by the closest corner if there are none.
    Resize(Edges),
    /// To show what was clicked in the overview, unless it turns out to be a drag.
    Show,
}

/// How far the cursor may move, in px, for a click to still be one.
const CLICK: f64 = 8.0;

/// Takes the place of a button when fingers on a touchpad hold the window. No
/// button has this code.
pub const FINGERS: u32 = 0;

struct WindowGrab {
    start: GrabStartData<Aura>,
    /// There is always one, except in the overview.
    id: Option<WindowId>,
    purpose: Purpose,
}

impl Aura {
    /// Takes hold of a window at the point where the button went down, or where
    /// the cursor was when the fingers started to move.
    pub fn grab_window(
        &mut self,
        id: WindowId,
        purpose: Purpose,
        start: GrabStartData<Self>,
        serial: Serial,
    ) {
        let (cursor, now) = (start.location.into(), self.now());
        match purpose {
            Purpose::Drag => self.shell.begin_drag(id, cursor, now),
            Purpose::Resize(edges) => self.shell.begin_resize(id, cursor, edges),
            Purpose::Show => {}
        }
        self.hold(Some(id), purpose, start, serial);
    }

    /// The same on behalf of a client whose title bar or edge was pressed.
    pub fn grab_for_client(
        &mut self,
        toplevel: &ToplevelSurface,
        serial: Serial,
        purpose: Purpose,
    ) {
        let Some(id) = self.window_of(toplevel.wl_surface()) else {
            return;
        };
        if let Some(touch) = self.seat.get_touch().filter(|touch| touch.has_grab(serial)) {
            return self.grab_for_finger(id, &touch, serial, purpose);
        }
        if self.pen.came_down_with(serial) {
            return self.grab_for_pen(id, serial, purpose);
        }
        if !self.pointer.has_grab(serial) {
            return;
        }
        let Some(start) = self.pointer.grab_start_data() else {
            return;
        };
        let owner = toplevel.wl_surface().id();
        let is_own_click = |(surface, _): &(WlSurface, _)| surface.id().same_client_as(&owner);
        if start.focus.as_ref().is_some_and(is_own_click) {
            self.grab_window(id, purpose, start, serial);
        }
    }

    /// A button went down in the overview, on a window or on nothing but a cell.
    pub fn grab_in_overview(
        &mut self,
        id: Option<WindowId>,
        start: GrabStartData<Self>,
        serial: Serial,
    ) {
        self.hold(id, Purpose::Show, start, serial);
    }

    fn hold(
        &mut self,
        id: Option<WindowId>,
        purpose: Purpose,
        start: GrabStartData<Self>,
        serial: Serial,
    ) {
        let grab = WindowGrab { start, id, purpose };
        grab.show(self);
        let pointer = self.pointer.clone();
        pointer.set_grab(self, grab, serial, Focus::Clear);
    }

    /// Where a button went down if a client has the pointer until it comes up again. An
    /// open menu has it for longer than that.
    pub fn held_by_client(&self) -> Option<GrabStartData<Self>> {
        let start = self.pointer.grab_start_data()?;
        let is_other = self
            .pointer
            .with_grab(|_, grab| grab.is::<WindowGrab>() || grab.is::<PopupPointerGrab<Self>>())?;
        (!is_other).then_some(start)
    }
}

impl WindowGrab {
    /// Lets the cursor say what the hand does with the window, and where its edges can go.
    /// That may be nothing: a fullscreen window cannot be resized, nor can the only tile, and
    /// one that leaves the screen slips away.
    fn show(&self, state: &mut Aura) {
        let shell = &state.shell;
        let icon = match (self.purpose, self.id) {
            (Purpose::Drag, Some(id)) if shell.is_dragging(id) => Some(CursorIcon::Grabbing),
            (Purpose::Resize(_), Some(id)) if shell.is_resizing(id) => {
                match shell.edges_in_hand() {
                    [Some(across), Some(down)] => {
                        match (across == Side::Left) == (down == Side::Top) {
                            true => Some(CursorIcon::NwseResize),
                            false => Some(CursorIcon::NeswResize),
                        }
                    }
                    [Some(_), None] => Some(CursorIcon::EwResize),
                    [None, Some(_)] => Some(CursorIcon::NsResize),
                    [None, None] => None,
                }
            }
            _ => None,
        };
        state.cursor.busy = icon;
        state.needs_redraw = true;
    }

    /// Whether the cursor is too far from where the button went down for a click.
    fn has_left(&self, cursor: Vec2) -> bool {
        (cursor - self.start.location.into()).length() > CLICK
    }

    fn follow(&mut self, state: &mut Aura, event: &MotionEvent) {
        let cursor = event.location.into();
        let now = state.time_of(event.time);
        state.shell.pointer_moved(cursor);
        if let (Purpose::Show, Some(id)) = (self.purpose, self.id)
            && self.has_left(cursor)
            && state.shell.is_overview()
        {
            self.purpose = Purpose::Drag;
            (state.shell).begin_drag(id, self.start.location.into(), now);
        }
        match self.purpose {
            Purpose::Drag => state.shell.drag_to(cursor, now),
            Purpose::Resize(_) => state.shell.resize_to(cursor),
            Purpose::Show => {}
        }
        self.show(state);
    }

    /// Goes to what was clicked in the overview, if the cursor is still there.
    fn go_there(&self, state: &mut Aura, cursor: Vec2) {
        // A key may have been quicker.
        if !self.has_left(cursor) && state.shell.is_overview() {
            state.shell.point_out(self.start.location.into());
            if let Some(id) = self.id {
                state.shell.focus(id);
            }
            state.shell.toggle_overview();
        }
    }
}

impl PointerGrab<Aura> for WindowGrab {
    fn motion(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(state, None, event);
        self.follow(state, event);
    }

    fn button(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &ButtonEvent,
    ) {
        handle.button(state, event);
        let button = self.start.button;
        if button != FINGERS && !handle.current_pressed().contains(&button) {
            match self.purpose {
                Purpose::Drag => state.shell.end_drag(state.time_of(event.time)),
                Purpose::Show => self.go_there(state, handle.current_location().into()),
                Purpose::Resize(_) => {}
            }
            handle.unset_grab(self, state, event.serial, event.time, true);
        }
    }

    /// Whatever the reason, a window never stays in the hand after this.
    fn unset(&mut self, state: &mut Aura) {
        match self.purpose {
            Purpose::Drag => state.shell.end_drag(state.now()),
            Purpose::Resize(_) => state.shell.end_resize(),
            Purpose::Show => {}
        }
        state.carried_by_fingers = None;
        self.show(state);
    }

    fn start_data(&self) -> &GrabStartData<Aura> {
        &self.start
    }

    fn relative_motion(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(state, None, event);
    }

    fn axis(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        details: AxisFrame,
    ) {
        handle.axis(state, details);
    }

    fn frame(&mut self, state: &mut Aura, handle: &mut PointerInnerHandle<'_, Aura>) {
        handle.frame(state);
    }

    fn gesture_swipe_begin(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(state, event);
    }

    fn gesture_swipe_update(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(state, event);
    }

    fn gesture_swipe_end(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(state, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(state, event);
    }

    fn gesture_pinch_update(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(state, event);
    }

    fn gesture_pinch_end(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(state, event);
    }

    fn gesture_hold_begin(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(state, event);
    }

    fn gesture_hold_end(
        &mut self,
        state: &mut Aura,
        handle: &mut PointerInnerHandle<'_, Aura>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(state, event);
    }
}
