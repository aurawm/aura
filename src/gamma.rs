//! wlr-gamma-control. A program such as wlsunset or gammastep makes the colours of a screen
//! warmer at night. Only one can do that for each screen, and once it is gone everything
//! looks as usual again.

use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;

use anyhow::{Context, Result};
use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::gamma_control::v1::server::{
    zwlr_gamma_control_manager_v1::{self, ZwlrGammaControlManagerV1},
    zwlr_gamma_control_v1::{self, Error, ZwlrGammaControlV1},
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use tracing::warn;

use crate::sandbox::is_trusted;
use crate::state::Aura;

/// Who decides about the colours of an output.
#[derive(Debug)]
pub struct Tint {
    object: ZwlrGammaControlV1,
    output: Output,
}

/// How bright each value of red, green and blue is, one after the other.
#[derive(Debug, Clone, PartialEq)]
pub struct Ramps(Vec<u16>);

impl Ramps {
    /// Everything as it is.
    pub fn plain(steps: usize) -> Self {
        let last = steps.saturating_sub(1).max(1);
        let ramp = (0..steps).map(|step| (step * usize::from(u16::MAX) / last) as u16);
        Self(ramp.clone().chain(ramp.clone()).chain(ramp).collect())
    }

    /// Reads what a program has written down, without waiting for one that writes nothing.
    fn read(file: OwnedFd, steps: usize) -> Result<Self> {
        let mut bytes = vec![0; steps * 3 * size_of::<u16>()];
        File::from(file).read_exact_at(&mut bytes, 0)?;
        let (values, _) = bytes.as_chunks();
        Ok(Self(
            values.iter().copied().map(u16::from_ne_bytes).collect(),
        ))
    }

    pub fn colors(&self) -> [&[u16]; 3] {
        let steps = self.0.len() / 3;
        [0, 1, 2].map(|color| &self.0[color * steps..(color + 1) * steps])
    }
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ZwlrGammaControlManagerV1, _>(1, ());
}

impl Aura {
    /// Has to be called when an output goes away.
    pub fn remove_tint(&mut self, output: &Output) {
        for tint in (self.tints).extract_if(.., |tint| tint.output == *output) {
            tint.object.failed();
        }
    }

    fn tint(&mut self, object: &ZwlrGammaControlV1, file: OwnedFd) -> Result<()> {
        let tint = self.tints.iter().find(|tint| tint.object == *object);
        // It has heard already that this will not work.
        let Some(output) = tint.map(|tint| tint.output.clone()) else {
            return Ok(());
        };
        let steps = self.backend.gamma_steps(&output).context("it has none")?;
        self.backend.tint(&output, Some(Ramps::read(file, steps)?))
    }
}

impl GlobalDispatch<ZwlrGammaControlManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrGammaControlManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrGammaControlManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        _manager: &ZwlrGammaControlManagerV1,
        request: zwlr_gamma_control_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_gamma_control_manager_v1::Request as Asked;
        let Asked::GetGammaControl { id, output } = request else {
            return;
        };
        let object = data_init.init(id, ());
        let output = Output::from_resource(&output).filter(|output| {
            let is_free = !state.tints.iter().any(|tint| tint.output == *output);
            is_free && state.outputs.contains(output)
        });
        let steps = (output.as_ref()).and_then(|output| state.backend.gamma_steps(output));
        let Some((output, steps)) = output.zip(steps) else {
            return object.failed();
        };
        object.gamma_size(steps as u32);
        state.tints.push(Tint { object, output });
    }
}

impl Dispatch<ZwlrGammaControlV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        object: &ZwlrGammaControlV1,
        request: zwlr_gamma_control_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwlr_gamma_control_v1::Request::SetGamma { fd } = request
            && let Err(err) = state.tint(object, fd)
        {
            warn!("cannot change the colours of a screen: {err:#}");
            object.post_error(
                Error::InvalidGamma,
                "these are not the ramps of this screen",
            );
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, object: &ZwlrGammaControlV1, _data: &()) {
        for tint in (state.tints).extract_if(.., |tint| tint.object == *object) {
            if let Err(err) = state.backend.tint(&tint.output, None) {
                warn!("cannot give a screen its colours back: {err:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use smithay::reexports::rustix::fs::{MemfdFlags, memfd_create};
    use smithay::reexports::rustix::pipe::pipe;

    use super::*;

    fn file(values: &[u16]) -> OwnedFd {
        let mut file = File::from(memfd_create("ramps", MemfdFlags::empty()).unwrap());
        let bytes: Vec<_> = values
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        file.write_all(&bytes).unwrap();
        file.into()
    }

    #[test]
    fn plain_ramps_go_all_the_way() {
        let plain = Ramps::plain(256);
        for ramp in plain.colors() {
            assert_eq!((ramp.len(), ramp[0], ramp[255]), (256, 0, u16::MAX));
            assert!(ramp.is_sorted());
        }
    }

    #[test]
    fn ramps_are_read_from_the_beginning_and_have_to_be_complete() {
        let ramps = Ramps::read(file(&[1, 2, 3, 4, 5, 6]), 2).unwrap();
        assert_eq!(ramps.colors(), [&[1, 2], &[3, 4], &[5, 6]]);
        assert!(Ramps::read(file(&[1, 2, 3, 4, 5]), 2).is_err());
        // Nobody writes into this one, and aura must not wait for that.
        let (end, _other) = pipe().unwrap();
        assert!(Ramps::read(end, 2).is_err());
    }
}
