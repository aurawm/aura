//! Drawing tablets.
//!
//! A program that knows about pens hears of everything that they do. Everywhere else a pen
//! is the mouse: its tip is the left button, and the ones on it are the right and the middle
//! one. The cursor goes along either way.

use smithay::backend::input::{
    AbsolutePositionEvent, ButtonState, Device, Event, InputBackend, ProximityState,
    TabletToolButtonEvent, TabletToolEvent, TabletToolProximityEvent, TabletToolTipEvent,
    TabletToolTipState,
};
use smithay::input::pointer::CursorImageStatus;
use smithay::output::Output;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Serial, Size};
use smithay::wayland::tablet_manager::{TabletDescriptor, TabletSeatTrait, TabletToolHandle};
use tracing::info;

use crate::geom::{Rect, vec2};
use crate::grabs::Purpose;
use crate::input::{BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT};
use crate::shell::WindowId;
use crate::state::{Aura, Under, area};

/// The upper one of two buttons on a pen. The other one is where the index finger rests.
const UPPER_BUTTON: u32 = 0x14c;

/// Which program the pen is in, and where that begins on the screen.
type Focus = Option<(WlSurface, Point<f64, Logical>)>;

#[derive(Debug, Default)]
pub struct Pen {
    /// `None` if there is none in reach of a tablet.
    tool: Option<TabletToolHandle>,
    /// The program that hears of it. There is none where it is the mouse.
    focus: Focus,
    /// What the tip came down with, and where, as long as it touches the tablet.
    down: Option<(Serial, Point<f64, Logical>)>,
    /// The buttons of the mouse that it holds.
    held: Vec<u32>,
}

impl Pen {
    /// Whether a program hears of it instead of the mouse.
    pub fn is_theirs(&self) -> bool {
        self.focus.is_some()
    }

    /// Whether this is what the tip came down with.
    pub fn came_down_with(&self, serial: Serial) -> bool {
        self.focus.is_some() && self.down.is_some_and(|(down, _)| down == serial)
    }
}

/// The part of a tablet that stands for the screen, from 0 to 1, so that circles stay
/// circles. Both ratios are the width divided by the height.
fn kept_ratio(tablet: f64, screen: f64) -> Rect {
    let (w, h) = ((screen / tablet).min(1.0), (tablet / screen).min(1.0));
    Rect::new((1.0 - w) / 2.0, (1.0 - h) / 2.0, w, h)
}

impl Aura {
    pub fn add_tablet(&mut self, device: &impl Device) {
        info!("there is a drawing tablet: {}", device.name());
        let display = self.display.clone();
        let tablet = TabletDescriptor::from(device);
        (self.seat.tablet_seat()).add_tablet::<Self>(&display, &tablet);
    }

    pub fn remove_tablet(&mut self, device: &impl Device) {
        self.put_pen_away(self.milliseconds());
        let tablets = self.seat.tablet_seat();
        tablets.remove_tablet(&TabletDescriptor::from(device));
        if tablets.count_tablets() == 0 {
            tablets.clear_tools();
        }
    }

    /// The screen that a tablet stands for, and whether it lies on it.
    fn drawn_output(&self) -> Option<(&Output, bool)> {
        let wanted = &self.config.input.tablet.output;
        if !wanted.is_empty() {
            let output = self.outputs.iter().find(|output| output.name() == *wanted);
            return output.map(|output| (output, true));
        }
        let output = self.output_on(self.shell.active_screen())?;
        Some((output, false))
    }

    fn pen_at<B: InputBackend>(
        &mut self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Option<Point<f64, Logical>> {
        let ratio = match self.config.input.tablet.keep_ratio {
            true => (self.backend.tty()).and_then(|tty| tty.ratio_of(&event.device().id())),
            false => None,
        };
        let (output, is_on_it) = self.drawn_output()?;
        let area = area(output);
        let turned = output.current_transform();
        // One that lies on a screen is turned like that. Another one is as the user sees it.
        let size: Size<i32, Logical> = match is_on_it {
            true => turned.invert().transform_size(area.size().into()),
            false => area.size().into(),
        };
        let mut at = event.position_transformed(size);
        if let Some(ratio) = ratio {
            let size = vec2(size.w.into(), size.h.into());
            let kept = kept_ratio(ratio, size.x / size.y);
            at.x = ((at.x / size.x - kept.x) / kept.w).clamp(0.0, 1.0) * size.x;
            at.y = ((at.y / size.y - kept.y) / kept.h).clamp(0.0, 1.0) * size.y;
        }
        if is_on_it {
            at = turned.transform_point_in(at, &size.to_f64());
        }
        let screen = self.shell.screen_named(&output.name())?;
        let at = self.shell.screens()[screen].closest(area.min() + at.into());
        Some(at.into())
    }

    /// What a pen is over, if that is a program that wants to hear of it.
    fn pen_focus(&self, under: &Under) -> Focus {
        if self.pen.down.is_some() {
            return self.pen.focus.clone();
        }
        let holds_window = self.pointer.is_grabbed() && self.menu.is_none();
        let is_held = self.modifier().is_pressed(&self.keyboard.modifier_state());
        if holds_window || is_held || self.is_list_shown() || self.guide.is_open() {
            return None;
        }
        let surface = under.surface.clone();
        surface.filter(|(surface, _)| self.has_object(surface, "zwp_tablet_seat_v2"))
    }

    /// Every event says all there is to know about the pen.
    pub fn on_pen<B: InputBackend>(&mut self, event: &(impl TabletToolEvent<B> + Event<B>)) {
        let time = event.time_msec();
        let tablets = self.seat.tablet_seat();
        let tablet = tablets.get_tablet(&TabletDescriptor::from(&event.device()));
        let Some((tablet, at)) = tablet.zip(self.pen_at(event)) else {
            return;
        };
        let display = self.display.clone();
        let tool = tablets.add_tool(self, &display, &event.tool());
        if event.pressure_has_changed() {
            tool.pressure(event.pressure());
        }
        if event.distance_has_changed() {
            tool.distance(event.distance());
        }
        if event.tilt_has_changed() {
            tool.tilt(event.tilt());
        }
        if event.slider_has_changed() {
            tool.slider_position(event.slider_position());
        }
        if event.rotation_has_changed() {
            tool.rotation(event.rotation());
        }
        if event.wheel_has_changed() {
            tool.wheel(event.wheel_delta(), event.wheel_delta_discrete());
        }

        let under = self.under(at);
        let focus = match self.pen.held.is_empty() {
            true => self.pen_focus(&under),
            false => None,
        };
        let serial = SERIAL_COUNTER.next_serial();
        tool.motion(at, focus.clone(), &tablet, serial, time);
        self.pen.tool = Some(tool);
        let surface = |focus: &Focus| focus.as_ref().map(|(surface, _)| surface.clone());
        if surface(&focus) != surface(&self.pen.focus) {
            // Until the program says what it wants instead.
            let usual = CursorImageStatus::default_named();
            self.cursor.pen = focus.is_some().then_some(usual);
        }
        self.pen.focus = focus;
        match self.pen.is_theirs() {
            true => self.accompany_pen(at, &under, time),
            false => self.on_motion(at, time),
        }
    }

    /// The cursor goes along, but the program does not hear of a mouse as well.
    fn accompany_pen(&mut self, at: Point<f64, Logical>, under: &Under, time: u32) {
        self.shell.pointer_moved(at.into());
        if self.pen.down.is_none() {
            self.follow(under, at.into());
        }
        self.point_at(at, &Under::default(), time);
        self.needs_redraw = true;
    }

    pub fn on_pen_in_reach<B: InputBackend>(&mut self, event: &B::TabletToolProximityEvent) {
        match event.state() {
            ProximityState::In => self.on_pen(event),
            ProximityState::Out => self.put_pen_away(event.time_msec()),
        }
    }

    pub fn on_pen_tip<B: InputBackend>(&mut self, event: &B::TabletToolTipEvent) {
        let time = event.time_msec();
        self.on_pen(event);
        let theirs = self.pen.tool.clone().filter(|_| self.pen.is_theirs());
        match (event.tip_state(), theirs) {
            (TabletToolTipState::Down, Some(tool)) => {
                let at = self.pointer.current_location();
                self.attend(at);
                let serial = SERIAL_COUNTER.next_serial();
                self.pen.down = Some((serial, at));
                tool.tip_down(serial, time);
            }
            (TabletToolTipState::Up, Some(tool)) => {
                tool.tip_up(time);
                self.pen.down = None;
                self.used = self.used.map(|(id, _)| (id, self.now()));
                // It may be somewhere else by now.
                self.on_pen(event);
            }
            (TabletToolTipState::Down, None) => self.press_with_pen(BUTTON_LEFT, true, time),
            (TabletToolTipState::Up, None) => self.press_with_pen(BUTTON_LEFT, false, time),
        }
    }

    pub fn on_pen_button<B: InputBackend>(&mut self, event: &B::TabletToolButtonEvent) {
        self.on_pen(event);
        let (time, state) = (event.time_msec(), event.button_state());
        let theirs = self.pen.tool.clone().filter(|_| self.pen.is_theirs());
        if let Some(tool) = theirs {
            if state == ButtonState::Pressed {
                self.attend(self.pointer.current_location());
            }
            let serial = SERIAL_COUNTER.next_serial();
            return tool.button(event.button(), state, serial, time);
        }
        let button = match event.button() {
            UPPER_BUTTON => BUTTON_MIDDLE,
            _ => BUTTON_RIGHT,
        };
        self.press_with_pen(button, state == ButtonState::Pressed, time);
    }

    /// Does nothing if a program has got the other half of it.
    fn press_with_pen(&mut self, button: u32, is_down: bool, time: u32) {
        let was_down = self.pen.held.contains(&button);
        if was_down == is_down {
            return;
        }
        if is_down {
            self.pen.held.push(button);
            return self.press(button, ButtonState::Pressed, time);
        }
        self.pen.held.retain(|held| *held != button);
        self.press(button, ButtonState::Released, time);
    }

    /// It is out of reach of the tablet, or that is gone.
    fn put_pen_away(&mut self, time: u32) {
        let pen = std::mem::take(&mut self.pen);
        for button in pen.held {
            self.press(button, ButtonState::Released, time);
        }
        if let Some(tool) = pen.tool {
            tool.proximity_out(time);
        }
        self.needs_redraw |= self.cursor.pen.take().is_some();
    }

    /// A program wants its window to be carried or resized by the pen, whose tip came down
    /// just now. From here on it is the mouse until it is lifted.
    pub fn grab_for_pen(&mut self, id: WindowId, serial: Serial, purpose: Purpose) {
        let owner = self.apps.get(&id).and_then(|app| app.surface());
        let is_own = (self.pen.focus.as_ref()).zip(owner.as_ref());
        let is_own = is_own.is_some_and(|((it, _), owner)| it.id().same_client_as(&owner.id()));
        let Some((_, start)) = self
            .pen
            .down
            .filter(|_| is_own && !self.pointer.is_grabbed())
        else {
            return;
        };
        let (time, at) = (self.milliseconds(), self.pointer.current_location());
        if let Some(tool) = &self.pen.tool {
            tool.proximity_out(time);
        }
        self.pen.focus = None;
        self.pen.down = None;
        self.pen.held.push(BUTTON_LEFT);
        self.cursor.pen = None;
        self.grab_as_mouse(id, purpose, start, at, serial);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tablet_of_another_shape_keeps_circles_round() {
        // One that is less wide than the screen gives away some of its height.
        let kept = kept_ratio(1.6, 1.6 * 1.25);
        assert_eq!((kept.x, kept.w), (0.0, 1.0));
        assert!((kept.h - 0.8).abs() < 1e-9 && (kept.y - 0.1).abs() < 1e-9);
        // One that is wider does so with its width.
        let kept = kept_ratio(2.0, 1.0);
        assert_eq!((kept.x, kept.y, kept.w, kept.h), (0.25, 0.0, 0.5, 1.0));
        assert_eq!(kept_ratio(1.6, 1.6), Rect::new(0.0, 0.0, 1.0, 1.0));
    }
}
