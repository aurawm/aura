//! wlr-virtual-pointer. Programs that show this screen somewhere else, such as wayvnc, move
//! the cursor, click and scroll with it. For aura that is a mouse like any other, except that
//! it can do nothing while the screen is locked.

use std::path::PathBuf;
use std::sync::Mutex;

use smithay::backend::input::{
    Axis, AxisRelativeDirection, AxisSource, ButtonState, Device, DeviceCapability, Event,
    InputBackend, InputEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    UnusedEvent,
};
use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::virtual_pointer::v1::server::{
    zwlr_virtual_pointer_manager_v1::{self, ZwlrVirtualPointerManagerV1},
    zwlr_virtual_pointer_v1::{self, Error, ZwlrVirtualPointerV1},
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::protocol::wl_pointer;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use smithay::utils::{Logical, Point};

use crate::geom::{Rect, vec2};
use crate::sandbox::is_trusted;
use crate::state::Aura;

/// How far one step of a wheel goes, as programs count it.
const STEP: f64 = 120.0;

/// What a program does with its mouse.
#[derive(Debug, Default)]
pub struct Hand {
    /// The only screen that it reaches, if there is one.
    output: Option<Output>,
    held: Vec<u32>,
    scrolls: Option<Scroll>,
}

#[derive(Debug)]
struct Remote;

#[derive(Debug, PartialEq, Eq, Hash)]
struct Mouse;

/// When, in ms, and what.
#[derive(Debug)]
struct Did<T>(u32, T);

#[derive(Debug)]
struct Click {
    button: u32,
    state: ButtonState,
}

/// One frame of scrolling, first to the side and then up or down.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Scroll {
    source: Option<AxisSource>,
    amounts: [Option<f64>; 2],
    steps: [Option<f64>; 2],
}

fn index(axis: Axis) -> usize {
    match axis {
        Axis::Horizontal => 0,
        Axis::Vertical => 1,
    }
}

/// Where in an area something is that is said to be at `at` of `size`.
fn place(area: Rect, at: (u32, u32), size: (u32, u32)) -> Option<Point<f64, Logical>> {
    let part = |at: u32, size: u32| (size > 0).then(|| f64::from(at) / f64::from(size));
    let to = area.at(vec2(part(at.0, size.0)?, part(at.1, size.1)?));
    Some(to.into())
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ZwlrVirtualPointerManagerV1, _>(2, ());
}

impl Aura {
    /// The screen that a program reaches, or all of them together.
    fn reach(&self, output: Option<&Output>) -> Option<Rect> {
        if let Some(output) = output {
            let screen = self.screen_on(output)?;
            return Some(self.shell.screens()[screen].area);
        }
        let areas = self.shell.screens().iter().map(|screen| screen.area);
        areas.reduce(|all, area| {
            let (min, max) = (all.min(), all.max());
            let min = vec2(min.x.min(area.min().x), min.y.min(area.min().y));
            let max = vec2(max.x.max(area.max().x), max.y.max(area.max().y));
            Rect::from_min_size(min, max - min)
        })
    }

    fn on_hand(
        &mut self,
        pointer: &ZwlrVirtualPointerV1,
        hand: &mut Hand,
        request: zwlr_virtual_pointer_v1::Request,
    ) {
        use zwlr_virtual_pointer_v1::Request as Asked;
        let is_locked = self.lock.is_some();
        match request {
            Asked::Motion { time, dx, dy } if !is_locked => {
                let event = Did(time, Point::from((dx, dy)));
                self.process_input::<Remote>(InputEvent::PointerMotion { event });
            }
            Asked::MotionAbsolute {
                time,
                x,
                y,
                x_extent,
                y_extent,
            } if !is_locked && !self.is_cursor_leashed() => {
                let area = self.reach(hand.output.as_ref());
                let to = area.and_then(|area| place(area, (x, y), (x_extent, y_extent)));
                if let Some(to) = to {
                    let event = Did(time, to - self.pointer.current_location());
                    self.process_input::<Remote>(InputEvent::PointerMotion { event });
                }
            }
            Asked::Button {
                time,
                button,
                state,
            } => match state {
                WEnum::Value(wl_pointer::ButtonState::Pressed) if !is_locked => {
                    if !hand.held.contains(&button) {
                        hand.held.push(button);
                        self.click(time, button, ButtonState::Pressed);
                    }
                }
                WEnum::Value(wl_pointer::ButtonState::Released) => {
                    // Also while the screen is locked: nothing should stay in the hand.
                    if let Some(at) = hand.held.iter().position(|held| *held == button) {
                        hand.held.remove(at);
                        self.click(time, button, ButtonState::Released);
                    }
                }
                _ => {}
            },
            Asked::Axis { axis, value, .. } => match direction(axis) {
                Some(axis) => {
                    let amount = &mut hand.scrolls.get_or_insert_default().amounts[axis];
                    *amount = Some(amount.unwrap_or(0.0) + value);
                }
                None => pointer.post_error(Error::InvalidAxis, "there is no such axis"),
            },
            Asked::AxisDiscrete {
                axis,
                value,
                discrete,
                ..
            } => match direction(axis) {
                Some(axis) => {
                    let scroll = hand.scrolls.get_or_insert_default();
                    scroll.amounts[axis] = Some(value);
                    scroll.steps[axis] = Some(f64::from(discrete) * STEP);
                }
                None => pointer.post_error(Error::InvalidAxis, "there is no such axis"),
            },
            Asked::AxisStop { axis, .. } => match direction(axis) {
                Some(axis) => hand.scrolls.get_or_insert_default().amounts[axis] = Some(0.0),
                None => pointer.post_error(Error::InvalidAxis, "there is no such axis"),
            },
            Asked::AxisSource { axis_source } => {
                let source = match axis_source {
                    WEnum::Value(wl_pointer::AxisSource::Wheel) => AxisSource::Wheel,
                    WEnum::Value(wl_pointer::AxisSource::Finger) => AxisSource::Finger,
                    WEnum::Value(wl_pointer::AxisSource::Continuous) => AxisSource::Continuous,
                    WEnum::Value(wl_pointer::AxisSource::WheelTilt) => AxisSource::WheelTilt,
                    _ => {
                        let what = "there is no such source";
                        return pointer.post_error(Error::InvalidAxisSource, what);
                    }
                };
                hand.scrolls.get_or_insert_default().source = Some(source);
            }
            Asked::Frame => {
                let scroll = hand.scrolls.take().filter(|_| !is_locked);
                if let Some(scroll) = scroll.filter(|scroll| scroll.amounts != [None; 2]) {
                    let event = Did(self.milliseconds(), scroll);
                    self.process_input::<Remote>(InputEvent::PointerAxis { event });
                }
            }
            _ => {}
        }
    }

    fn click(&mut self, time: u32, button: u32, state: ButtonState) {
        let event = Did(time, Click { button, state });
        self.process_input::<Remote>(InputEvent::PointerButton { event });
    }
}

fn direction(axis: WEnum<wl_pointer::Axis>) -> Option<usize> {
    match axis {
        WEnum::Value(wl_pointer::Axis::HorizontalScroll) => Some(index(Axis::Horizontal)),
        WEnum::Value(wl_pointer::Axis::VerticalScroll) => Some(index(Axis::Vertical)),
        _ => None,
    }
}

impl GlobalDispatch<ZwlrVirtualPointerManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrVirtualPointerManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _manager: &ZwlrVirtualPointerManagerV1,
        request: zwlr_virtual_pointer_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_virtual_pointer_manager_v1::Request as Asked;
        let (id, output) = match request {
            Asked::CreateVirtualPointer { id, .. } => (id, None),
            Asked::CreateVirtualPointerWithOutput { id, output, .. } => (id, output),
            _ => return,
        };
        let output = output.as_ref().and_then(Output::from_resource);
        let hand = Hand {
            output,
            ..Hand::default()
        };
        data_init.init(id, Mutex::new(hand));
    }
}

impl Dispatch<ZwlrVirtualPointerV1, Mutex<Hand>> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        pointer: &ZwlrVirtualPointerV1,
        request: zwlr_virtual_pointer_v1::Request,
        hand: &Mutex<Hand>,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        state.on_hand(pointer, &mut hand.lock().unwrap(), request);
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        _pointer: &ZwlrVirtualPointerV1,
        hand: &Mutex<Hand>,
    ) {
        // Otherwise a window would stay in a hand that is gone.
        let time = state.milliseconds();
        for button in std::mem::take(&mut hand.lock().unwrap().held) {
            state.click(time, button, ButtonState::Released);
        }
    }
}

impl Device for Mouse {
    fn id(&self) -> String {
        "remote".into()
    }

    fn name(&self) -> String {
        "the mouse of a program".into()
    }

    fn has_capability(&self, capability: DeviceCapability) -> bool {
        capability == DeviceCapability::Pointer
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }

    fn syspath(&self) -> Option<PathBuf> {
        None
    }
}

impl<T> Event<Remote> for Did<T> {
    fn time(&self) -> u64 {
        u64::from(self.0) * 1000
    }

    fn device(&self) -> Mouse {
        Mouse
    }
}

impl PointerMotionEvent<Remote> for Did<Point<f64, Logical>> {
    fn delta_x(&self) -> f64 {
        self.1.x
    }

    fn delta_y(&self) -> f64 {
        self.1.y
    }

    fn delta_x_unaccel(&self) -> f64 {
        self.1.x
    }

    fn delta_y_unaccel(&self) -> f64 {
        self.1.y
    }
}

impl PointerButtonEvent<Remote> for Did<Click> {
    fn button_code(&self) -> u32 {
        self.1.button
    }

    fn state(&self) -> ButtonState {
        self.1.state
    }
}

impl PointerAxisEvent<Remote> for Did<Scroll> {
    fn amount(&self, axis: Axis) -> Option<f64> {
        self.1.amounts[index(axis)]
    }

    fn amount_v120(&self, axis: Axis) -> Option<f64> {
        self.1.steps[index(axis)]
    }

    fn source(&self) -> AxisSource {
        self.1.source.unwrap_or(AxisSource::Wheel)
    }

    fn relative_direction(&self, _axis: Axis) -> AxisRelativeDirection {
        AxisRelativeDirection::Identical
    }
}

impl InputBackend for Remote {
    type Device = Mouse;
    type KeyboardKeyEvent = UnusedEvent;
    type PointerAxisEvent = Did<Scroll>;
    type PointerButtonEvent = Did<Click>;
    type PointerMotionEvent = Did<Point<f64, Logical>>;
    type PointerMotionAbsoluteEvent = UnusedEvent;
    type GestureSwipeBeginEvent = UnusedEvent;
    type GestureSwipeUpdateEvent = UnusedEvent;
    type GestureSwipeEndEvent = UnusedEvent;
    type GesturePinchBeginEvent = UnusedEvent;
    type GesturePinchUpdateEvent = UnusedEvent;
    type GesturePinchEndEvent = UnusedEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;
    type TouchDownEvent = UnusedEvent;
    type TouchUpEvent = UnusedEvent;
    type TouchMotionEvent = UnusedEvent;
    type TouchCancelEvent = UnusedEvent;
    type TouchFrameEvent = UnusedEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;
    type SwitchToggleEvent = UnusedEvent;
    type SpecialEvent = UnusedEvent;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_parts_of_what_can_be_reached() {
        let area = Rect::from_min_size(vec2(100.0, 50.0), vec2(800.0, 600.0));
        let to = place(area, (1, 1), (4, 2)).unwrap();
        assert_eq!((to.x, to.y), (300.0, 350.0));
        assert_eq!(place(area, (1, 1), (0, 2)), None);
    }
}
