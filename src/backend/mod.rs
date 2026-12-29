//! What aura runs on: a window of another desktop, or the hardware itself.

use std::ffi::CStr;
use std::time::Duration;

use anyhow::Result;
use smithay::backend::allocator::{Fourcc, Modifier};
use smithay::backend::drm::DrmNode;
use smithay::backend::egl::EGLDevice;
use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::gles::{GlesRenderer, ffi};
use smithay::input::keyboard::LedState;
use smithay::output::Output;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder, DmabufState};
use tracing::warn;

use crate::config;
use crate::gamma::Ramps;
use crate::shell::WindowId;
use crate::state::Aura;

mod devices;
pub mod edid;
pub mod tty;
pub mod winit;

use tty::Tty;
use winit::Winit;

pub enum Backend {
    Winit(Winit),
    Tty(Tty),
}

/// What Xrgb8888 buffers on the GPU have to be like for aura to draw into them.
#[derive(Debug)]
pub struct Canvases {
    pub device: u64,
    pub modifiers: Vec<Modifier>,
    /// Whether everybody who reads one waits until the GPU is done with it, without being
    /// told to.
    pub are_fenced: bool,
}

fn render_node(renderer: &GlesRenderer) -> Option<DrmNode> {
    let device = EGLDevice::device_for_display(renderer.egl_context().display()).ok()?;
    device.try_get_render_node().ok().flatten()
}

impl Backend {
    pub fn renderer(&mut self) -> &mut GlesRenderer {
        match self {
            Self::Winit(winit) => winit.renderer(),
            Self::Tty(tty) => tty.renderer(),
        }
    }

    fn winit(&mut self) -> Option<&mut Winit> {
        match self {
            Self::Winit(winit) => Some(winit),
            Self::Tty(_) => None,
        }
    }

    pub fn tty(&mut self) -> Option<&mut Tty> {
        match self {
            Self::Winit(_) => None,
            Self::Tty(tty) => Some(tty),
        }
    }

    /// The first time after `now` at which a screen can show something new, and how far
    /// apart these times are. The desktop around a window does not say.
    pub fn refresh_after(&self, output: &Output, now: Duration) -> Option<(Duration, Duration)> {
        match self {
            Self::Winit(_) => None,
            Self::Tty(tty) => tty.refresh_after(output, now),
        }
    }

    pub fn is_nested(&self) -> bool {
        matches!(self, Self::Winit(_))
    }

    /// Whether cursors from the theme are ours to draw.
    pub fn draws_cursor(&self) -> bool {
        !self.is_nested()
    }

    /// Whether anything besides the lock may be on a screen right now.
    pub fn shows_session(&self) -> bool {
        match self {
            Self::Winit(winit) => winit.shows_session(),
            Self::Tty(tty) => tty.shows_session(),
        }
    }

    /// Asks for a new frame on every output.
    pub fn queue_redraw(&mut self) {
        match self {
            Self::Winit(winit) => winit.queue_redraw(),
            Self::Tty(tty) => tty.queue_redraw(),
        }
    }

    pub fn configure_devices(&mut self, config: &config::Input) {
        if let Some(tty) = self.tty() {
            tty.configure_devices(config);
        }
    }

    pub fn show_leds(&mut self, leds: LedState) {
        if let Some(tty) = self.tty() {
            tty.show_leds(leds);
        }
    }

    /// Whether the screens show nothing at all, because nobody is there.
    pub fn is_dark(&self) -> bool {
        match self {
            Self::Winit(_) => false,
            Self::Tty(tty) => tty.is_dark(),
        }
    }

    pub fn set_dark(&mut self, is_dark: bool) {
        if let Some(tty) = self.tty() {
            tty.set_dark(is_dark);
        }
    }

    /// Whether an output shows anything. Nothing can be done about that in a window.
    pub fn is_on(&self, output: &Output) -> Option<bool> {
        match self {
            Self::Winit(_) => None,
            Self::Tty(tty) => tty.is_on(output),
        }
    }

    /// Whether anything is drawn on an output at the moment.
    pub fn draws_on(&self, output: &Output) -> bool {
        match self {
            Self::Winit(_) => true,
            Self::Tty(tty) => tty.is_active() && tty.is_on(output) == Some(true),
        }
    }

    /// Switches a single output on or off.
    pub fn switch(&mut self, output: &Output, is_on: bool) {
        if let Some(tty) = self.tty() {
            tty.switch(output, is_on);
        }
    }

    /// In how many steps the colours of an output can be changed, if at all.
    pub fn gamma_steps(&mut self, output: &Output) -> Option<usize> {
        self.tty()?.gamma_steps(output)
    }

    /// Changes the colours of an output, or shows them as they are.
    pub fn tint(&mut self, output: &Output, ramps: Option<Ramps>) -> Result<()> {
        match self {
            Self::Winit(_) => Ok(()),
            Self::Tty(tty) => tty.tint(output, ramps),
        }
    }

    /// Has to be called when the lid of a laptop is closed or opened. Says whether that
    /// matters to the screens.
    pub fn set_lid(&mut self, is_closed: bool) -> bool {
        self.tty().is_some_and(|tty| tty.set_lid(is_closed))
    }

    /// The GPU that the screens are connected to, if there are any.
    pub fn gpu(&mut self) -> Option<DrmNode> {
        self.tty()?.gpu()
    }

    /// Which buffers a program should use for a window that the screen could show as it is.
    pub fn feedback_for(&mut self, id: WindowId) -> Option<DmabufFeedback> {
        self.tty()?.feedback_for(id)
    }

    pub fn switch_terminal(&mut self, number: i32) {
        if let Some(tty) = self.tty() {
            tty.switch_terminal(number);
        }
    }

    /// Buffers on the GPU that clients can have something drawn into.
    pub fn canvases(&mut self) -> Option<Canvases> {
        let renderer = self.renderer();
        let device = render_node(renderer)?.dev_id();
        // Clients can only hand over what could be shown as well.
        let known = renderer.dmabuf_formats();
        let modifiers: Vec<_> = (renderer.egl_context().dmabuf_render_formats().iter())
            .filter(|format| format.code == Fourcc::Xrgb8888 && known.contains(format))
            .map(|format| format.modifier)
            .collect();
        // The drivers of Mesa note that in the buffer. NVIDIA's do not.
        let version = renderer.with_context(|gl| unsafe {
            // SAFETY: the context is current, and the string lives as long as it does.
            let version = gl.GetString(ffi::VERSION);
            (!version.is_null()).then(|| CStr::from_ptr(version.cast()).to_owned())
        });
        let version = version.ok().flatten().unwrap_or_default();
        let are_fenced = version.to_string_lossy().contains("Mesa");
        (!modifiers.is_empty()).then_some(Canvases {
            device,
            modifiers,
            are_fenced,
        })
    }

    /// Lets clients hand over buffers without copying them, and says which ones they hear
    /// are the best.
    pub fn announce_dmabuf(
        &mut self,
        state: &mut DmabufState,
        display: &DisplayHandle,
    ) -> Option<DmabufFeedback> {
        let renderer = self.renderer();
        let formats = renderer.dmabuf_formats();
        let node = render_node(renderer);
        let feedback = node.and_then(|node| {
            DmabufFeedbackBuilder::new(node.dev_id(), formats.clone())
                .build()
                .inspect_err(|err| warn!("cannot describe the GPU to clients: {err}"))
                .ok()
        });
        match &feedback {
            Some(feedback) => {
                state.create_global_with_default_feedback::<Aura>(display, feedback);
            }
            None => {
                state.create_global::<Aura>(display, formats);
            }
        }
        feedback
    }
}
