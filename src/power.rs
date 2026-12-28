//! wlr-output-power-management. Programs such as wlopm switch single screens off and on
//! again. One that is off stays like that, unless it was the last one: then it is as if aura
//! had switched them all off, and whoever touches something sees them again.

use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::output_power_management::v1::server::{
    zwlr_output_power_manager_v1::{self, ZwlrOutputPowerManagerV1},
    zwlr_output_power_v1::{self, Error, Mode, ZwlrOutputPowerV1},
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use tracing::info;

use crate::sandbox::is_trusted;
use crate::state::Aura;

/// A program that wants to know whether an output is on, and may change that.
#[derive(Debug)]
pub struct Switch {
    object: ZwlrOutputPowerV1,
    output: Output,
    is_on: bool,
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ZwlrOutputPowerManagerV1, _>(1, ());
}

fn tell(object: &ZwlrOutputPowerV1, is_on: bool) {
    object.mode(if is_on { Mode::On } else { Mode::Off });
}

impl Aura {
    /// Runs after every batch of events.
    pub fn update_switches(&mut self) {
        let outputs = &self.outputs;
        // The screen may have been unplugged.
        for switch in (self.switches).extract_if(.., |switch| !outputs.contains(&switch.output)) {
            switch.object.failed();
        }
        for switch in &mut self.switches {
            let is_on = self.backend.is_on(&switch.output);
            if is_on != Some(switch.is_on) {
                switch.is_on = !switch.is_on;
                tell(&switch.object, switch.is_on);
            }
        }
    }
}

impl GlobalDispatch<ZwlrOutputPowerManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrOutputPowerManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrOutputPowerManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        _manager: &ZwlrOutputPowerManagerV1,
        request: zwlr_output_power_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_output_power_manager_v1::Request as Asked;
        let Asked::GetOutputPower { id, output } = request else {
            return;
        };
        let object = data_init.init(id, ());
        let output = Output::from_resource(&output).filter(|it| state.outputs.contains(it));
        let is_on = (output.as_ref()).and_then(|output| state.backend.is_on(output));
        let Some((output, is_on)) = output.zip(is_on) else {
            return object.failed();
        };
        tell(&object, is_on);
        state.switches.push(Switch {
            object,
            output,
            is_on,
        });
    }
}

impl Dispatch<ZwlrOutputPowerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        object: &ZwlrOutputPowerV1,
        request: zwlr_output_power_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let zwlr_output_power_v1::Request::SetMode { mode } = request else {
            return;
        };
        let is_on = match mode {
            WEnum::Value(Mode::On) => true,
            WEnum::Value(Mode::Off) => false,
            _ => return object.post_error(Error::InvalidMode, "a screen is either on or off"),
        };
        let Some(switch) = state.switches.iter().find(|it| it.object == *object) else {
            return;
        };
        let output = switch.output.clone();
        if state.backend.is_on(&output) != Some(is_on) {
            let what = if is_on { "on again" } else { "off" };
            info!("a program has switched {} {what}", output.name());
            state.backend.switch(&output, is_on);
            state.needs_redraw = true;
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, object: &ZwlrOutputPowerV1, _data: &()) {
        state.switches.retain(|switch| switch.object != *object);
    }
}
