//! What mice, touchpads and tablets are told to do by the configuration.

use smithay::reexports::input::{
    AccelProfile, ClickMethod, Device, DeviceCapability, ScrollMethod, SendEventsMode, TapButtonMap,
};

use crate::config::{Click, Input, Mouse, Scroll, TapButtons, Touchpad};

/// Whether fingers move on it.
pub fn is_touchpad(device: &Device) -> bool {
    device.config_tap_finger_count() > 0
}

/// `is_off` says that somebody has switched touchpads off with a key.
pub fn configure(device: &mut Device, config: &Input, is_off: bool) {
    // Every device supports only some of all this, and says so with an error.
    let sends = |device: &mut Device, is_off| {
        let _ = device.config_send_events_set_mode(match is_off {
            true => SendEventsMode::DISABLED,
            false => SendEventsMode::ENABLED,
        });
    };
    if device.has_capability(DeviceCapability::TabletTool) {
        sends(device, config.tablet.off);
        let _ = device.config_left_handed_set(config.tablet.left_handed);
        return;
    }
    if device.has_capability(DeviceCapability::Touch) {
        sends(device, config.touchscreen.off);
    }
    match is_touchpad(device) {
        true => configure_touchpad(device, &config.touchpad, is_off),
        false => configure_mouse(device, &config.mouse),
    }
}

fn configure_mouse(device: &mut Device, config: &Mouse) {
    accelerate(device, config.speed, config.acceleration);
    let _ = device.config_scroll_set_natural_scroll_enabled(config.natural_scroll);
    let _ = device.config_left_handed_set(config.left_handed);
    let _ = device.config_middle_emulation_set_enabled(config.middle_emulation);
    let usual = device.config_scroll_default_method();
    let method = match config.scroll_button {
        Some(button) => {
            let _ = device.config_scroll_set_button(button.0);
            Some(ScrollMethod::OnButtonDown)
        }
        // The small sticks between the keys of some laptops do this by themselves.
        None => {
            let _ = device.config_scroll_set_button(device.config_scroll_default_button());
            usual
        }
    };
    let _ = device.config_scroll_set_method(method.unwrap_or(ScrollMethod::NoScroll));
}

fn configure_touchpad(device: &mut Device, config: &Touchpad, is_off: bool) {
    accelerate(device, config.speed, config.acceleration);
    listen(device, config, is_off);
    let _ = device.config_scroll_set_natural_scroll_enabled(config.natural_scroll);
    let scroll = match config.scroll {
        None => device.config_scroll_default_method(),
        Some(Scroll::TwoFingers) => Some(ScrollMethod::TwoFinger),
        Some(Scroll::Edge) => Some(ScrollMethod::Edge),
        Some(Scroll::None) => Some(ScrollMethod::NoScroll),
    };
    let _ = device.config_scroll_set_method(scroll.unwrap_or(ScrollMethod::NoScroll));
    let _ = device.config_tap_set_enabled(config.tap);
    let _ = device.config_tap_set_button_map(match config.tap_buttons {
        TapButtons::LeftRightMiddle => TapButtonMap::LeftRightMiddle,
        TapButtons::LeftMiddleRight => TapButtonMap::LeftMiddleRight,
    });
    let _ = device.config_tap_set_drag_enabled(config.tap_and_drag);
    let _ = device.config_tap_set_drag_lock_enabled(config.drag_lock);
    let click = match config.click {
        None => device.config_click_default_method(),
        Some(Click::Areas) => Some(ClickMethod::ButtonAreas),
        Some(Click::Fingers) => Some(ClickMethod::Clickfinger),
    };
    if let Some(click) = click {
        let _ = device.config_click_set_method(click);
    }
    let _ = device.config_left_handed_set(config.left_handed);
    let _ = device.config_middle_emulation_set_enabled(config.middle_emulation);
    let _ = device.config_dwt_set_enabled(config.disable_while_typing);
}

/// Decides whether a touchpad does anything. Has to be called again when a mouse has come or
/// gone, because libinput 1.33.1 only notices the ones that are there at this moment.
pub fn listen(touchpad: &Device, config: &Touchpad, is_off: bool) {
    let mode = if is_off || config.off {
        SendEventsMode::DISABLED
    } else if config.off_with_mouse {
        let _ = touchpad.config_send_events_set_mode(SendEventsMode::ENABLED);
        SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE
    } else {
        SendEventsMode::ENABLED
    };
    let _ = touchpad.config_send_events_set_mode(mode);
}

fn accelerate(device: &mut Device, speed: f64, acceleration: bool) {
    if device.config_accel_is_available() {
        let _ = device.config_accel_set_speed(speed);
        let _ = device.config_accel_set_profile(match acceleration {
            true => AccelProfile::Adaptive,
            false => AccelProfile::Flat,
        });
    }
}
