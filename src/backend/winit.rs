//! Runs aura as a window of another desktop, which is the easy way to try it.

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent, WinitEventLoop, WinitGraphicsBackend};
use smithay::input::pointer::{CursorIcon, CursorImageStatus};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::LoopSignal;
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind;
use smithay::reexports::winit::dpi::LogicalSize;
use smithay::reexports::winit::window::Window;
use smithay::utils::{Physical, Size, Transform};
use smithay::wayland::presentation::Refresh;
use tracing::warn;

use crate::render::SceneElement;
use crate::state::Aura;

pub struct Winit {
    graphics: WinitGraphicsBackend<GlesRenderer>,
    output: Output,
    tracker: OutputDamageTracker,
    shown_cursor: Option<CursorIcon>,
    shows_session: bool,
}

/// Ends aura when it is dropped, because without a window nobody could reach it.
struct Host(LoopSignal);

impl Drop for Host {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl Winit {
    pub fn new() -> Result<(Self, WinitEventLoop)> {
        let attributes = Window::default_attributes()
            .with_title("aura")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
        let (graphics, events) = winit::init_from_attributes::<GlesRenderer>(attributes)
            .map_err(|err| anyhow!("{err}"))
            .context("cannot open a window")?;

        let output = Output::new(
            "nested".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "aura".into(),
                model: "window".into(),
            },
        );
        let mut winit = Self {
            tracker: OutputDamageTracker::from_output(&output),
            output,
            shown_cursor: Some(CursorIcon::Default),
            shows_session: false,
            graphics,
        };
        winit.resize(winit.graphics.window_size(), winit.graphics.scale_factor());
        Ok((winit, events))
    }

    /// Shows the output and starts processing events.
    pub fn start(state: &mut Aura, events: WinitEventLoop) -> Result<()> {
        let Some(winit) = state.backend.winit() else {
            return Ok(());
        };
        let output = winit.output.clone();
        output.create_global::<Aura>(&state.display);
        state.add_output(output);
        // The only sign of the host being gone is that its events are dropped.
        let host = Host(state.stop.clone());
        state
            .event_loop
            .insert_source(events, move |event, _, state| {
                let _ = &host;
                match event {
                    WinitEvent::Resized { size, scale_factor } => {
                        let Some(winit) = state.backend.winit() else {
                            return;
                        };
                        winit.resize(size, scale_factor);
                        let output = winit.output.clone();
                        state.arrange_output(&output);
                    }
                    WinitEvent::Input(event) => state.process_input(event),
                    WinitEvent::Redraw => draw(state),
                    WinitEvent::CloseRequested => state.stop.stop(),
                    // Keys come up elsewhere then.
                    WinitEvent::Focus(_) => {
                        state.let_go_of_key();
                        state.release_all();
                    }
                }
            })
            .map_err(|err| err.error)?;
        Ok(())
    }

    pub fn renderer(&mut self) -> &mut GlesRenderer {
        self.graphics.renderer()
    }

    pub fn shows_session(&self) -> bool {
        self.shows_session
    }

    pub fn queue_redraw(&self) {
        self.graphics.window().request_redraw();
    }

    fn resize(&mut self, size: Size<i32, Physical>, scale: f64) {
        let mode = Mode {
            size,
            refresh: 60_000,
        };
        self.output.change_current_state(
            Some(mode),
            None,
            Some(Scale::Fractional(scale)),
            Some((0, 0).into()),
        );
        self.output.set_preferred(mode);
        // The buffers of a window have their first row at the bottom.
        self.tracker = OutputDamageTracker::new(size, scale, Transform::Flipped180);
    }

    /// Lets the host draw the cursor if it can. Returns whether it does.
    fn show_cursor(&mut self, cursor: CursorImageStatus) -> bool {
        let icon = match cursor {
            CursorImageStatus::Named(icon) => Some(icon),
            CursorImageStatus::Hidden | CursorImageStatus::Surface(_) => None,
        };
        if icon != self.shown_cursor {
            self.shown_cursor = icon;
            let window = self.graphics.window();
            window.set_cursor_visible(icon.is_some());
            if let Some(icon) = icon {
                window.set_cursor(icon);
            }
        }
        icon.is_some()
    }

    /// Draws everything every time instead of only what changed. It costs a
    /// little, but the host sets the pace with each frame it gets to show, so
    /// it has to get one.
    fn show(&mut self, scene: &[SceneElement], background: [f32; 4]) -> Result<()> {
        let (renderer, mut buffer) = self.graphics.bind().map_err(|err| anyhow!("{err}"))?;
        self.tracker
            .render_output(renderer, &mut buffer, 0, scene, background)
            .map_err(|err| anyhow!("{err}"))?;
        drop(buffer);
        self.graphics.submit(None).map_err(|err| anyhow!("{err}"))
    }
}

fn draw(state: &mut Aura) {
    state.advance(state.clock.now().into());
    let Some(winit) = state.backend.winit() else {
        return;
    };
    let hosted = winit.show_cursor(state.cursor.current());
    let output = winit.output.clone();
    let scene = state.scene(&output);
    let background = state.config.theme.background.0;
    let Some(winit) = state.backend.winit() else {
        return;
    };
    let shown = match hosted {
        true => scene.without_cursor(),
        false => scene.elements(),
    };
    match winit.show(shown, background) {
        Ok(()) => {
            winit.shows_session = state.lock.is_none();
            // When the host really gets to show it is its secret.
            let refresh = Refresh::fixed(Duration::from_secs(1) / 60);
            let now = state.clock.now();
            (state.take_feedback(&output)).presented(now, refresh, 0, Kind::empty());
        }
        Err(err) => warn!("cannot draw: {err:#}"),
    }
    state.take_pictures(&output, &scene);
    state.send_frames(&output);
}
