//! Runs aura on the hardware: screens through KMS, keyboards and mice through
//! libinput, and the permission to use them from seatd or logind.
//!
//! Every screen is drawn at its own pace, right after it has shown the previous
//! frame, and only while there is something new to show.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use smithay::backend::SwapBuffersError;
use smithay::backend::allocator::{Format, Fourcc};
use smithay::backend::allocator::format::get_opaque;
use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice};
use smithay::backend::drm::compositor::{FrameFlags, PrimaryPlaneElement, RenderFrameError};
use smithay::backend::drm::exporter::gbm::GbmFramebufferExporter;
use smithay::backend::drm::output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements};
use smithay::backend::drm::{
    DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode,
};
use smithay::backend::egl::context::ContextPriority;
use smithay::backend::egl::{EGLContext, EGLDevice, EGLDisplay};
use smithay::backend::input::{Device as _, InputEvent};
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::damage::Error as DamageError;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::session::libseat::{LibSeatSession, LibSeatSessionNotifier};
use smithay::backend::session::{Event as SessionEvent, Session};
use smithay::backend::udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu};
use smithay::desktop::utils::OutputPresentationFeedback;
use smithay::input::keyboard::LedState;
use smithay::output::{Mode, Output, PhysicalProperties, Scale};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use smithay::reexports::drm::control::{
    Device as _, Mode as DrmMode, ModeTypeFlags, connector, crtc, property,
};
use smithay::reexports::input::{Device, Led, Libinput};
use smithay::reexports::rustix::fs::OFlags;
use smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags;
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::{DeviceFd, Monotonic, Transform};
use smithay::wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder};
use smithay::wayland::presentation::Refresh;
use smithay_drm_extras::drm_scanner::DrmScanner;
use tracing::{debug, info, warn};

use crate::backend::devices::{configure, is_touchpad, listen};
use crate::backend::edid::Identity;
use crate::config;
use crate::gamma::Ramps;
use crate::render::{Scene, SceneElement};
use crate::shell::WindowId;
use crate::state::{Aura, area};
use crate::switcher::Turn;

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
type Manager = DrmOutputManager<Allocator, Exporter, FrameKind, DrmDeviceFd>;
type Surface = DrmOutput<Allocator, Exporter, FrameKind, DrmDeviceFd>;

const FORMATS: [Fourcc; 2] = [Fourcc::Argb8888, Fourcc::Abgr8888];
/// Windows and the cursor may go to the screen without being copied, whatever format they
/// have: whether the screen can show it is asked each time. Overlay planes are left alone,
/// too many drivers get them wrong.
const PLANES: FrameFlags =
    FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY.union(FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT);
/// Screens with at least this many px per inch get a scale of 2 on their own.
const DENSE: f64 = 192.0;
/// How long to wait before drawing again if it keeps failing.
const RETRY: Duration = Duration::from_secs(1);
/// How long programs may take to hear that a screen is gone. Until then they can ask for it.
const LATE: Duration = Duration::from_secs(10);

pub struct Tty {
    /// The source of [`DrmEvent`]s, which holds on to the device.
    watching: Option<(LoopHandle<'static, Aura>, RegistrationToken)>,
    // Dropped in this order: the screens need the device, and the device needs
    // the session to give the screens back.
    monitors: Vec<Monitor>,
    /// What draws, as programs know it.
    gpu: Option<DrmNode>,
    /// Whether all screens are switched off for as long as nobody is there, also those that
    /// have not been plugged in yet.
    is_dark: bool,
    is_lid_closed: bool,
    manager: Manager,
    scanner: DrmScanner,
    plugged: Vec<Plugged>,
    renderer: GlesRenderer,
    devices: Vec<Device>,
    /// Somebody has switched them off with a key.
    are_touchpads_off: bool,
    libinput: Libinput,
    session: LibSeatSession,
}

/// Everything that wakes aura up.
pub struct Sources {
    session: LibSeatSessionNotifier,
    input: LibinputInputBackend,
    screens: DrmDeviceNotifier,
    udev: UdevBackend,
}

struct Monitor {
    connector: connector::Handle,
    output: Output,
    global: GlobalId,
    surface: Surface,
    mode: DrmMode,
    frame: Frame,
    /// When the screen last showed a new frame.
    refreshed: Duration,
    /// Whether that frame, or the one on its way, shows more than the lock.
    shows_session: bool,
    failing: bool,
    is_dark: bool,
    /// Whether it belongs to the computer itself.
    is_built_in: bool,
    /// The colours that a program has asked for.
    ramps: Option<Ramps>,
    /// The window that covers all of it, and which buffers its program should use so that the
    /// screen can show them without a copy. Those that are fastest for drawing often do not
    /// suit the screen.
    covering: Option<WindowId>,
    direct: Option<DmabufFeedback>,
    /// Whether that window was shown without a copy already.
    is_direct: bool,
    /// Whether that has failed, although the screen had promised it would work.
    has_to_copy: bool,
    /// Who wants to know when the last frame can be seen. If it is the same as the one
    /// before, that is at the next refresh.
    feedback: Option<OutputPresentationFeedback>,
}

/// A screen that is plugged in, whether it is used or not.
#[derive(Debug, Clone, PartialEq)]
pub struct Plugged {
    pub name: String,
    pub identity: Identity,
    /// In mm, unless it does not say.
    pub size: Option<(i32, i32)>,
    /// What it can show, and which of these it likes best.
    pub modes: Vec<(Mode, bool)>,
    pub is_built_in: bool,
}

impl Plugged {
    fn new(device: &DrmDevice, connector: &connector::Info) -> Self {
        let mut modes = Vec::new();
        for mode in connector.modes() {
            let is_preferred = mode.mode_type().contains(ModeTypeFlags::PREFERRED);
            let mode = (Mode::from(*mode), is_preferred);
            if !modes.iter().any(|(other, _)| *other == mode.0) {
                modes.push(mode);
            }
        }
        let size = connector
            .size()
            .filter(|(width, height)| width * height > 0);
        Self {
            name: name(connector),
            identity: Identity::parse(&edid(device, connector.handle()).unwrap_or_default()),
            size: size.map(|(width, height)| (width as i32, height as i32)),
            modes,
            is_built_in: is_built_in(connector.interface()),
        }
    }

    /// The same that the output is called.
    pub fn description(&self) -> String {
        let Identity { make, model, .. } = &self.identity;
        format!("{make} - {model} - {}", self.name)
    }
}

/// What a screen says about itself, as it is.
fn edid(device: &DrmDevice, connector: connector::Handle) -> Option<Vec<u8>> {
    let properties = device.get_properties(connector).ok()?;
    let (handles, values) = properties.as_props_and_values();
    (handles.iter().zip(values)).find_map(|(handle, value)| {
        let property = device.get_property(*handle).ok()?;
        let is_edid = property.name().to_bytes() == b"EDID";
        match property.value_type().convert_value(*value) {
            property::Value::Blob(blob) if is_edid => device.get_property_blob(blob).ok(),
            _ => None,
        }
    })
}

/// What a frame on its way to the screen shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum FrameKind {
    Session,
    Lock,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Frame {
    /// What is on the screen is all there is to see.
    Idle,
    /// Something changed, and the screen is ready for it.
    Due,
    /// On its way to the screen. `again` if something changed since.
    Shown { again: bool },
}

impl Monitor {
    fn interval(&self) -> Duration {
        let refresh = Mode::from(self.mode).refresh.max(1_000);
        Duration::from_secs_f64(1_000.0 / f64::from(refresh))
    }

    /// The first time after `now` at which the screen can show something new.
    fn next_refresh(&self, now: Duration) -> Duration {
        let interval = self.interval();
        let since = now.saturating_sub(self.refreshed).as_nanos() % interval.as_nanos();
        now + interval - Duration::from_nanos(since as u64)
    }

    fn queue_redraw(&mut self) {
        self.frame = match self.frame {
            Frame::Idle | Frame::Due => Frame::Due,
            Frame::Shown { .. } => Frame::Shown { again: true },
        };
    }

    /// Has to be called once the screen shows the last frame.
    fn finish(&mut self) {
        self.frame = match self.frame {
            Frame::Shown { again: false } | Frame::Idle => Frame::Idle,
            Frame::Shown { again: true } | Frame::Due => Frame::Due,
        };
    }

    fn switch(&mut self, is_on: bool) {
        self.is_dark = !is_on;
        match is_on {
            // The screen may never have said that it got the last frame.
            true => self.frame = Frame::Due,
            false => self.darken(),
        }
    }

    /// Switches the screen off. The next frame switches it on again.
    fn darken(&mut self) {
        match self
            .surface
            .with_compositor(|compositor| compositor.clear())
        {
            Ok(()) => self.shows_session = false,
            Err(err) => warn!("cannot switch {} off: {err}", self.output.name()),
        }
    }

    /// Returns whether there was anything new to show.
    fn show(
        &mut self,
        renderer: &mut GlesRenderer,
        scene: &Scene,
        background: [f32; 4],
        kind: FrameKind,
    ) -> Result<bool, SwapBuffersError> {
        let planes = match self.has_to_copy {
            true => FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT,
            false => PLANES,
        };
        let frame = (self.surface)
            .render_frame(renderer, scene.elements(), background, planes)
            .map_err(|err| match err {
                RenderFrameError::PrepareFrame(err) => err.into(),
                RenderFrameError::RenderFrame(DamageError::Rendering(err)) => err.into(),
                RenderFrameError::RenderFrame(err) => SwapBuffersError::ContextLost(err.into()),
            })?;
        if frame.is_empty {
            return Ok(false);
        }
        let is_direct = matches!(frame.primary_element, PrimaryPlaneElement::Element(_));
        if is_direct && !self.is_direct {
            info!("{} shows a window without copying it", self.output.name());
            self.is_direct = true;
        }
        if frame.needs_sync()
            && let PrimaryPlaneElement::Swapchain(picture) = &frame.primary_element
        {
            // The driver cannot wait for the GPU itself.
            let _ = picture.sync.wait();
        }
        drop(frame);
        self.shows_session |= kind == FrameKind::Session;
        self.surface.queue_frame(kind)?;
        Ok(true)
    }
}

impl Tty {
    pub fn new() -> Result<(Self, Sources)> {
        let (mut session, session_events) = LibSeatSession::new().context(
            "cannot take over the screen. Start aura from a text console or inside another \
             desktop, and make sure that seatd or systemd-logind is running",
        )?;
        let seat = session.seat();

        let path = gpu(&seat)?;
        info!("using {}", path.display());
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
        let fd = session
            .open(&path, flags)
            .with_context(|| format!("cannot open {}", path.display()))?;
        let fd = DrmDeviceFd::new(DeviceFd::from(fd));
        let (drm, screens) =
            DrmDevice::new(fd.clone(), true).context("cannot control the screens")?;
        let gbm = GbmDevice::new(fd).context("cannot allocate buffers on the GPU")?;

        // SAFETY: the display holds on to the GBM device it was created from.
        let display =
            unsafe { EGLDisplay::new(gbm.clone()) }.context("cannot use the GPU for drawing")?;
        let device = EGLDevice::device_for_display(&display).ok();
        if device.as_ref().is_none_or(EGLDevice::is_software) {
            warn!("drawing without the help of a GPU, which is slow");
        }
        let gpu = device.and_then(|device| device.try_get_render_node().ok().flatten());
        let context = EGLContext::new_with_priority(&display, ContextPriority::High)
            .context("cannot use the GPU for drawing")?;
        // SAFETY: the context was just created and is not used anywhere else.
        let renderer = unsafe { GlesRenderer::new(context) }.context("cannot use OpenGL ES")?;

        let usage = GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT;
        let formats = renderer.egl_context().dmabuf_render_formats().clone();
        let manager = Manager::new(
            drm,
            GbmAllocator::new(gbm.clone(), usage),
            GbmFramebufferExporter::new(gbm.clone(), gpu),
            Some(gbm),
            FORMATS,
            formats.iter().copied(),
        );

        let interface = LibinputSessionInterface::from(session.clone());
        let mut libinput = Libinput::new_with_udev(interface);
        libinput
            .udev_assign_seat(&seat)
            .map_err(|()| anyhow!("cannot find the input devices of {seat}"))?;

        let sources = Sources {
            session: session_events,
            input: LibinputInputBackend::new(libinput.clone()),
            screens,
            udev: UdevBackend::new(&seat).context("cannot watch for new screens")?,
        };
        let tty = Self {
            watching: None,
            monitors: Vec::new(),
            gpu,
            is_dark: false,
            is_lid_closed: false,
            manager,
            scanner: DrmScanner::new(),
            plugged: Vec::new(),
            renderer,
            devices: Vec::new(),
            are_touchpads_off: false,
            libinput,
            session,
        };
        Ok((tty, sources))
    }

    /// Turns the screens on and starts processing events.
    pub fn start(state: &mut Aura, sources: Sources) -> Result<()> {
        let events = state.event_loop.clone();
        events
            .insert_source(sources.session, |event, _, state| match event {
                SessionEvent::PauseSession => pause(state),
                SessionEvent::ActivateSession => resume(state),
            })
            .map_err(|err| err.error)?;
        events
            .insert_source(sources.input, |event, _, state| {
                let leds = state.keyboard.led_state();
                if let Some(tty) = state.backend.tty() {
                    match &event {
                        InputEvent::DeviceAdded { device } => {
                            let mut device = device.clone();
                            configure(&mut device, &state.config.input, tty.are_touchpads_off);
                            device.led_update(Led::from(leds));
                            tty.devices.push(device);
                            tty.on_other_devices(&state.config.input);
                        }
                        InputEvent::DeviceRemoved { device } => {
                            tty.devices.retain(|other| other != device);
                            tty.on_other_devices(&state.config.input);
                        }
                        _ => {}
                    }
                }
                state.process_input(event);
            })
            .map_err(|err| err.error)?;
        let screens = events
            .insert_source(sources.screens, |event, metadata, state| match event {
                DrmEvent::VBlank(crtc) => refreshed(state, crtc, metadata.take()),
                DrmEvent::Error(err) => warn!("the GPU reports an error: {err}"),
            })
            .map_err(|err| err.error)?;
        if let Some(tty) = state.backend.tty() {
            tty.watching = Some((events.clone(), screens));
        }
        events
            .insert_source(sources.udev, |event, _, state| {
                if let UdevEvent::Changed { device_id } = event
                    && let Some(tty) = state.backend.tty()
                    && tty.manager.device().device_id() == device_id
                {
                    connect(state);
                }
            })
            .map_err(|err| err.error)?;

        connect(state);
        if state.outputs.is_empty() {
            warn!("there is no screen, waiting for one");
        }
        Ok(())
    }

    pub fn renderer(&mut self) -> &mut GlesRenderer {
        &mut self.renderer
    }

    /// Nothing is visible while another terminal is.
    pub fn shows_session(&self) -> bool {
        self.is_active() && self.monitors.iter().any(|m| m.shows_session)
    }

    pub fn queue_redraw(&mut self) {
        for monitor in &mut self.monitors {
            monitor.queue_redraw();
        }
    }

    pub fn configure_devices(&mut self, config: &config::Input) {
        for device in &mut self.devices {
            configure(device, config, self.are_touchpads_off);
        }
    }

    /// How wide a tablet is for its height, if it says how large it is.
    pub fn ratio_of(&self, id: &str) -> Option<f64> {
        let device = self.devices.iter().find(|device| device.id() == id)?;
        let (width, height) = device.size()?;
        (width > 0.0 && height > 0.0).then_some(width / height)
    }

    fn on_other_devices(&self, config: &config::Input) {
        for touchpad in self.devices.iter().filter(|device| is_touchpad(device)) {
            listen(touchpad, &config.touchpad, self.are_touchpads_off);
        }
    }

    /// Says whether touchpads are on now, if there is one.
    pub fn toggle_touchpads(&mut self, config: &config::Input) -> Option<bool> {
        if !self.devices.iter().any(is_touchpad) {
            return None;
        }
        self.are_touchpads_off = !self.are_touchpads_off;
        self.configure_devices(config);
        Some(!self.are_touchpads_off)
    }

    pub fn show_leds(&mut self, leds: LedState) {
        for device in &mut self.devices {
            device.led_update(leds.into());
        }
    }

    /// Whether aura is in front, rather than another terminal.
    pub fn is_active(&self) -> bool {
        self.manager.device().is_active()
    }

    pub fn is_lid_closed(&self) -> bool {
        self.is_lid_closed
    }

    /// Everything that is plugged in.
    pub fn plugged(&self) -> &[Plugged] {
        &self.plugged
    }

    pub fn is_dark(&self) -> bool {
        let is_any = !self.monitors.is_empty();
        self.is_dark || (is_any && self.monitors.iter().all(|monitor| monitor.is_dark))
    }

    pub fn set_dark(&mut self, is_dark: bool) {
        self.is_dark = is_dark;
        for monitor in &mut self.monitors {
            monitor.switch(!is_dark);
        }
    }

    pub fn is_on(&self, output: &Output) -> Option<bool> {
        let monitor = self.monitors.iter().find(|m| m.output == *output)?;
        Some(!monitor.is_dark)
    }

    pub fn switch(&mut self, output: &Output, is_on: bool) {
        // Then it is no longer because nobody is there.
        self.is_dark &= !is_on;
        if let Some(monitor) = self.monitor(output) {
            monitor.switch(is_on);
        }
    }

    /// Whether there is nothing but the screen of a closed laptop.
    fn is_shut(&self) -> bool {
        self.is_lid_closed && self.monitors.iter().all(|monitor| monitor.is_built_in)
    }

    /// Says whether that is new.
    pub fn set_lid(&mut self, is_closed: bool) -> bool {
        std::mem::replace(&mut self.is_lid_closed, is_closed) != is_closed
    }

    pub fn gamma_steps(&mut self, output: &Output) -> Option<usize> {
        let crtc = self.monitor(output)?.surface.crtc();
        let steps = self.manager.device().get_crtc(crtc).ok()?.gamma_length();
        // One is no choice, and some drivers have none.
        (steps > 1).then_some(steps as usize)
    }

    pub fn tint(&mut self, output: &Output, ramps: Option<Ramps>) -> Result<()> {
        let Some(steps) = self.gamma_steps(output) else {
            return Ok(());
        };
        let is_active = self.is_active();
        let Some(monitor) = self.monitor(output) else {
            return Ok(());
        };
        let crtc = monitor.surface.crtc();
        let shown = ramps.clone().unwrap_or_else(|| Ramps::plain(steps));
        monitor.ramps = ramps;
        // While another terminal is visible the colours are not ours. They come later.
        if is_active {
            let [red, green, blue] = shown.colors();
            (self.manager.device()).set_gamma(crtc, red, green, blue)?;
        }
        Ok(())
    }

    /// Somebody else may have changed the colours meanwhile.
    fn tint_again(&mut self) {
        let colors: Vec<_> = (self.monitors.iter())
            .map(|monitor| (monitor.output.clone(), monitor.ramps.clone()))
            .collect();
        for (output, ramps) in colors {
            if let Err(err) = self.tint(&output, ramps) {
                warn!("cannot change the colours of {}: {err:#}", output.name());
            }
        }
    }

    pub fn gpu(&self) -> Option<DrmNode> {
        self.gpu
    }

    pub fn feedback_for(&mut self, id: WindowId) -> Option<DmabufFeedback> {
        let monitor = (self.monitors.iter()).find(|monitor| monitor.covering == Some(id));
        monitor?.direct.clone()
    }

    pub fn switch_terminal(&mut self, number: i32) {
        if let Err(err) = self.session.change_vt(number) {
            warn!("cannot switch to terminal {number}: {err}");
        }
    }

    /// When a screen can show something that is drawn from now on, and how far apart its
    /// refreshes are.
    pub fn refresh_after(&self, output: &Output, now: Duration) -> Option<(Duration, Duration)> {
        let monitor = (self.monitors.iter()).find(|monitor| monitor.output == *output)?;
        let (next, interval) = (monitor.next_refresh(now), monitor.interval());
        Some(match monitor.frame {
            // The next one is taken.
            Frame::Shown { .. } => (next + interval, interval),
            Frame::Idle | Frame::Due => (next, interval),
        })
    }

    fn monitor(&mut self, output: &Output) -> Option<&mut Monitor> {
        (self.monitors.iter_mut()).find(|monitor| monitor.output == *output)
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        // Whoever has the screens next expects them to look as usual.
        for output in (self.monitors.iter())
            .filter(|monitor| monitor.ramps.is_some())
            .map(|monitor| monitor.output.clone())
            .collect::<Vec<_>>()
        {
            let _ = self.tint(&output, None);
        }
        if let Some((events, screens)) = self.watching.take() {
            events.remove(screens);
        }
    }
}

/// The device file of the GPU the screens are connected to.
fn gpu(seat: &str) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("AURA_DRM_DEVICE") {
        return Ok(path.into());
    }
    let primary = primary_gpu(seat).context("cannot look for a GPU")?;
    let any = || all_gpus(seat).ok()?.into_iter().next();
    primary.or_else(any).context("there is no GPU")
}

// --- screens ---------------------------------------------------------------

/// Brings the outputs in line with what is plugged in and configured.
pub fn connect(state: &mut Aura) {
    let cursor = state.cursor_on_screen();
    let Some(tty) = state.backend.tty() else {
        return;
    };
    if let Err(err) = tty.scanner.scan_connectors(tty.manager.device()) {
        return warn!("cannot tell which screens are plugged in: {err}");
    }
    let was_shut = tty.is_shut();
    let mut plugged: Vec<_> = tty
        .scanner
        .crtcs()
        .filter(|(connector, _)| !connector.modes().is_empty())
        .map(|(connector, crtc)| (connector.clone(), crtc))
        .collect();
    tty.plugged = (plugged.iter())
        .map(|(connector, _)| Plugged::new(tty.manager.device(), connector))
        .collect();
    let is_off =
        |state: &Aura, connector: &connector::Info| state.output_config(&name(connector)).off;
    if plugged
        .iter()
        .all(|(connector, _)| is_off(state, connector))
    {
        // The one that a program has left on is gone.
        state.arrangement.light_up();
    }
    plugged.retain(|(connector, _)| !is_off(state, connector));
    let Some(tty) = state.backend.tty() else {
        return;
    };
    // Nobody can see the screen of a closed laptop. If there is no other one, its windows
    // stay all the same, but it goes dark.
    let is_built_in = |(connector, _): &(connector::Info, _)| is_built_in(connector.interface());
    if tty.is_lid_closed && !plugged.iter().all(is_built_in) {
        plugged.retain(|screen| !is_built_in(screen));
    }

    let stays = |monitor: &mut Monitor| {
        (plugged.iter()).any(|(connector, crtc)| {
            (connector.handle(), *crtc) == (monitor.connector, monitor.surface.crtc())
        })
    };
    let gone: Vec<_> = tty
        .monitors
        .extract_if(.., |monitor| !stays(monitor))
        .collect();
    for monitor in gone {
        withdraw(state, monitor.global);
        state.remove_output(&monitor.output);
    }
    for (connector, crtc) in &plugged {
        if let Err(err) = set_up(state, connector, *crtc) {
            warn!("cannot use the screen {}: {err:#}", name(connector));
        }
    }
    place(state);
    match (
        was_shut,
        state.backend.tty().is_some_and(|tty| tty.is_shut()),
    ) {
        (_, true) => state.darken(),
        // Somebody has plugged in a monitor, to go on there.
        (true, false) => _ = state.on_touch(),
        (false, false) => {}
    }
    if let Some(cursor) = cursor {
        state.keep_cursor(cursor);
    }
    state.needs_redraw = true;
}

/// Tells programs that a screen is gone. One that has asked for it before it heard of that has
/// done nothing wrong, but would be thrown out if nobody knew the screen any more.
fn withdraw(state: &Aura, screen: GlobalId) {
    state.display.disable_global::<Aura>(screen.clone());
    state.after(LATE, move |state| {
        state.display.remove_global::<Aura>(screen);
    });
}

/// Whether a screen is part of a laptop.
fn is_built_in(interface: connector::Interface) -> bool {
    use connector::Interface;
    matches!(
        interface,
        Interface::EmbeddedDisplayPort | Interface::LVDS | Interface::DSI
    )
}

/// Which buffers a program should use for a window that covers all of a screen: those that
/// this screen can show as they are, or else whatever the GPU can draw with.
fn direct_feedback(tty: &mut Tty, surface: &Surface) -> Option<DmabufFeedback> {
    let known = tty.renderer.dmabuf_formats();
    let shown =
        surface.with_compositor(|compositor| compositor.surface().plane_info().formats.clone());
    // Many programs ask for a transparency that they do not use. Most screens know nothing
    // of it, and show such a picture as if it had none.
    let is_shown = |format: &&Format| {
        let code = get_opaque(format.code).unwrap_or(format.code);
        let opaque = Format { code, ..**format };
        shown.contains(format) || shown.contains(&opaque)
    };
    let shown: Vec<_> = known.iter().filter(is_shown).copied().collect();
    let screen = tty.manager.device().device_id();
    DmabufFeedbackBuilder::new(tty.gpu?.dev_id(), known)
        .add_preference_tranche(screen, Some(TrancheFlags::Scanout), shown)
        .build()
        .inspect_err(|err| warn!("fullscreen windows will always be copied: {err}"))
        .ok()
}

fn name(connector: &connector::Info) -> String {
    let kind = connector.interface().as_str();
    format!("{kind}-{}", connector.interface_id())
}

/// Adds a screen, or applies the configuration to one that is there already.
fn set_up(state: &mut Aura, connector: &connector::Info, crtc: crtc::Handle) -> Result<()> {
    let name = name(connector);
    let config = state.output_config(&name);
    let Some(tty) = state.backend.tty() else {
        return Ok(());
    };
    let mode = choose_mode(connector.modes(), config.mode).context("it has no modes")?;
    let known = (tty.monitors.iter()).position(|m| m.connector == connector.handle());
    let nothing = DrmOutputRenderElements::<_, SceneElement>::default();

    let output = match known {
        Some(index) => {
            let monitor = &mut tty.monitors[index];
            if monitor.mode != mode {
                (monitor.surface)
                    .use_mode(mode, &mut tty.renderer, &nothing)
                    .map_err(|err| anyhow!("{err}"))
                    .context("cannot change the mode")?;
                monitor.mode = mode;
            }
            monitor.output.clone()
        }
        None => {
            let (width, height) = connector.size().unwrap_or((0, 0));
            let known = tty.plugged.iter().find(|plugged| plugged.name == name);
            let Identity { make, model, .. } =
                known.map(|it| it.identity.clone()).unwrap_or_default();
            Output::new(
                name.clone(),
                PhysicalProperties {
                    size: (width as i32, height as i32).into(),
                    subpixel: connector.subpixel().into(),
                    make,
                    model,
                },
            )
        }
    };
    let scale = config
        .scale
        .unwrap_or_else(|| natural_scale(mode.size().0, connector.size()));
    output.set_preferred(mode.into());
    output.change_current_state(
        Some(mode.into()),
        Some(config.transform.map_or(Transform::Normal, |turn| turn.0)),
        Some(Scale::Fractional(scale)),
        None,
    );
    if known.is_some() {
        return Ok(());
    }

    let surface = tty
        .manager
        .initialize_output(
            crtc,
            mode,
            &[connector.handle()],
            &output,
            None,
            &mut tty.renderer,
            &nothing,
        )
        .map_err(|err| anyhow!("{err}"))?;
    let direct = direct_feedback(tty, &surface);
    let (width, height) = mode.size();
    info!(
        "{name} shows {width}x{height}@{} at scale {scale}",
        mode.vrefresh()
    );
    tty.monitors.push(Monitor {
        connector: connector.handle(),
        global: output.create_global::<Aura>(&state.display),
        output: output.clone(),
        surface,
        mode,
        frame: Frame::Due,
        refreshed: Duration::ZERO,
        shows_session: false,
        failing: false,
        is_dark: tty.is_dark,
        is_built_in: is_built_in(connector.interface()),
        ramps: None,
        covering: None,
        direct,
        is_direct: false,
        has_to_copy: false,
        feedback: None,
    });
    // Whoever had this screen before may have left other colours behind.
    if let Err(err) = tty.tint(&output, None) {
        warn!("cannot show {name} in its usual colours: {err:#}");
    }
    let is_first = state.outputs.is_empty();
    state.add_output(output);
    if is_first {
        let center = state.shell.screens()[0].area.center().into();
        let under = state.under(center);
        state.point_at(center, &under, 0);
    }
    Ok(())
}

/// The mode that was asked for, or the one the screen likes best.
fn choose_mode(modes: &[DrmMode], wanted: Option<config::Mode>) -> Option<DrmMode> {
    let offers: Vec<_> = (modes.iter())
        .map(|mode| Offer {
            size: mode.size(),
            refresh: f64::from(Mode::from(*mode).refresh) / 1000.0,
            preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
        })
        .collect();
    modes.get(best_offer(&offers, wanted)).copied()
}

/// What matters about a mode for choosing one.
struct Offer {
    size: (u16, u16),
    refresh: f64,
    preferred: bool,
}

fn best_offer(offers: &[Offer], wanted: Option<config::Mode>) -> usize {
    if let Some(wanted) = wanted {
        let fitting = (offers.iter().enumerate()).filter(|(_, offer)| offer.size == wanted.size);
        // Without a refresh rate the highest one is as close as it gets.
        let distance = |offer: &Offer| match wanted.refresh {
            Some(hz) => (offer.refresh - hz).abs(),
            None => -offer.refresh,
        };
        let best = fitting.min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)));
        if let Some((index, _)) = best {
            return index;
        }
        let (width, height) = wanted.size;
        warn!("the screen cannot show {width}x{height}, using what it prefers");
    }
    offers.iter().position(|offer| offer.preferred).unwrap_or(0)
}

/// 2 for screens so dense that everything would be tiny, otherwise 1.
fn natural_scale(pixels: u16, millimeters: Option<(u32, u32)>) -> f64 {
    match millimeters {
        Some((width, _)) if width > 0 => {
            let density = f64::from(pixels) / (f64::from(width) / 25.4);
            if density >= DENSE { 2.0 } else { 1.0 }
        }
        _ => 1.0,
    }
}

/// Puts every screen where it was configured to be, and the others next to
/// each other to the right of those.
fn place(state: &mut Aura) {
    let configured = |output: &Output| state.output_config(&output.name()).position;
    let (fixed, free): (Vec<_>, Vec<_>) = (state.outputs.iter().cloned())
        .map(|output| (configured(&output), output))
        .partition(|(position, _)| position.is_some());
    let mut end = 0;
    for (position, output) in fixed.into_iter().chain(free) {
        let position = position.map_or((end, 0), |[x, y]| (x, y));
        output.change_current_state(None, None, None, Some(position.into()));
        state.arrange_output(&output);
        end = end.max(area(&output).max().x as i32);
    }
}

// --- the session -----------------------------------------------------------

/// Somebody switched to another terminal.
fn pause(state: &mut Aura) {
    state.let_go_of_key();
    state.release_all();
    // Nobody will say when the modifiers come up.
    state.turn(Turn::Leave);
    if let Some(tty) = state.backend.tty() {
        tty.libinput.suspend();
        tty.manager.pause();
    }
}

fn resume(state: &mut Aura) {
    let Some(tty) = state.backend.tty() else {
        return;
    };
    if tty.libinput.resume().is_err() {
        warn!("cannot get the input devices back");
    }
    if let Err(err) = tty.manager.activate(false) {
        warn!("cannot get the screens back: {err}");
    }
    tty.tint_again();
    // If it is closed, that is reported once more together with the input devices.
    tty.is_lid_closed = false;
    connect(state);
    // Whoever has switched back is there.
    state.on_touch();
    if let Some(tty) = state.backend.tty() {
        for monitor in &mut tty.monitors {
            monitor.switch(true);
        }
    }
}

// --- frames ----------------------------------------------------------------

/// Draws on every screen that is ready for something new.
pub fn draw(state: &mut Aura) {
    let now = Duration::from(state.clock.now());
    let Some(tty) = state.backend.tty() else {
        return;
    };
    if !tty.is_active() {
        return;
    }
    let due: Vec<_> = (tty.monitors.iter())
        .filter(|monitor| monitor.frame == Frame::Due && !monitor.is_dark)
        .map(|monitor| monitor.output.clone())
        .collect();
    if due.is_empty() {
        return;
    }
    // Everything moves at the pace of the fastest screen, because time cannot
    // go back for the others.
    let next = tty.monitors.iter().map(|monitor| monitor.next_refresh(now));
    let next = next.min().unwrap_or(now);
    state.advance(next);
    for output in due {
        draw_on(state, &output, now);
    }
}

fn draw_on(state: &mut Aura, output: &Output, now: Duration) {
    let scene = state.scene(output);
    let covered_by = |monitor: &mut Monitor| {
        let before = std::mem::replace(&mut monitor.covering, scene.covering);
        let is_new = before != scene.covering;
        if is_new {
            monitor.is_direct = false;
            monitor.has_to_copy = false;
        }
        is_new.then_some(before)
    };
    let monitor = state.backend.tty().and_then(|tty| tty.monitor(output));
    if let Some(before) = monitor.and_then(covered_by) {
        for id in before.into_iter().chain(scene.covering) {
            state.recommend_buffers(id);
        }
    }
    let background = state.config.theme.background.0;
    let kind = match state.lock {
        Some(_) => FrameKind::Lock,
        None => FrameKind::Session,
    };
    let Some(tty) = state.backend.tty() else {
        return;
    };
    let Some(monitor) = (tty.monitors.iter_mut()).find(|m| m.output == *output) else {
        return;
    };
    let shown = monitor.show(&mut tty.renderer, &scene, background, kind);
    let is_drawn = shown.is_ok();
    monitor.frame = Frame::Shown {
        again: shown.is_err(),
    };
    if shown.is_err() {
        // Otherwise the next frame could count as shown already because it was
        // drawn, and what is on the screen would stay there.
        (monitor.surface).with_compositor(|compositor| compositor.reset_buffer_ages());
    }
    let rest = match &shown {
        // The screen reports when it got there.
        Ok(true) => None,
        // It does not when nothing changed. Whoever is waiting to draw the next
        // frame should still not have to wait for longer than usual.
        Ok(false) => Some(monitor.next_refresh(now) - now),
        // Happens when the session is about to be paused, for example.
        Err(SwapBuffersError::TemporaryFailure(err)) => {
            debug!("cannot draw on {} right now: {err}", output.name());
            Some(monitor.interval())
        }
        Err(err) if monitor.failing => {
            warn!("still cannot draw on {}: {err}", output.name());
            Some(RETRY)
        }
        Err(err) => {
            warn!("cannot draw on {}: {err}", output.name());
            monitor.has_to_copy = monitor.is_direct;
            // Most likely somebody else had the screen in the meantime.
            if let Err(err) = tty.manager.device_mut().reset_state() {
                warn!("cannot reset the screens: {err}");
            }
            Some(monitor.interval())
        }
    };
    monitor.failing = matches!(
        shown,
        Err(SwapBuffersError::ContextLost(_) | SwapBuffersError::AlreadySwapped)
    );
    if let Some(rest) = rest {
        finish_after(state, output, rest);
    }
    if is_drawn {
        let feedback = state.take_feedback(output);
        if let Some(monitor) = state.backend.tty().and_then(|tty| tty.monitor(output)) {
            monitor.feedback = Some(feedback);
        }
    }
    state.take_pictures(output, &scene);
    state.send_frames(output);
}

/// The screen shows the last frame it was given.
fn refreshed(state: &mut Aura, crtc: crtc::Handle, metadata: Option<DrmEventMetadata>) {
    let now = Duration::from(state.clock.now());
    let Some(tty) = state.backend.tty() else {
        return;
    };
    let monitor = tty.monitors.iter_mut().find(|m| m.surface.crtc() == crtc);
    let Some(monitor) = monitor else { return };
    match monitor.surface.frame_submitted() {
        Ok(Some(FrameKind::Lock)) => monitor.shows_session = false,
        Ok(_) => {}
        Err(err) => warn!("cannot finish a frame: {err}"),
    }
    let sequence = metadata.as_ref().map_or(0, |metadata| metadata.sequence);
    let (time, clock) = match metadata.map(|metadata| metadata.time) {
        Some(DrmEventTime::Monotonic(time)) if !time.is_zero() => (time, Kind::HwClock),
        _ => (now, Kind::empty()),
    };
    let interval = monitor.interval();
    if let Some(mut feedback) = monitor.feedback.take() {
        let flags = Kind::Vsync | Kind::HwCompletion | clock;
        let refresh = Refresh::fixed(interval);
        feedback.presented::<_, Monotonic>(time, refresh, sequence.into(), flags);
    }
    let early = (monitor.refreshed + interval).saturating_sub(time);
    if early > interval / 2 {
        // Virtual screens take whatever they are given at once. Without this
        // aura would draw as fast as it can.
        monitor.refreshed += interval;
        let output = monitor.output.clone();
        return finish_after(state, &output, early);
    }
    monitor.refreshed = time;
    monitor.finish();
}

fn finish_after(state: &Aura, output: &Output, delay: Duration) {
    let output = output.clone();
    state.after(delay, move |state| {
        let now = state.clock.now();
        if let Some(monitor) = state.backend.tty().and_then(|tty| tty.monitor(&output)) {
            if let Some(mut feedback) = monitor.feedback.take() {
                let refresh = Refresh::fixed(monitor.interval());
                feedback.presented(now, refresh, 0, Kind::empty());
            }
            monitor.finish();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_the_configured_one_or_the_preferred_one() {
        let offer = |width, height, refresh, preferred| Offer {
            size: (width, height),
            refresh,
            preferred,
        };
        let offers = [
            offer(1920, 1080, 60.0, false),
            offer(2560, 1440, 59.95, true),
            offer(2560, 1440, 143.9, false),
        ];
        let choose = |text: &str| best_offer(&offers, Some(text.parse().unwrap()));
        assert_eq!(best_offer(&offers, None), 1);
        assert_eq!(choose("1920x1080"), 0);
        assert_eq!(choose("2560x1440"), 2);
        assert_eq!(choose("2560x1440@60"), 1);
        assert_eq!(choose("3840x2160"), 1);
        assert_eq!(best_offer(&offers[..1], None), 0);
    }

    #[test]
    fn only_dense_screens_are_scaled() {
        assert_eq!(natural_scale(1600, Some((309, 174))), 1.0);
        assert_eq!(natural_scale(1920, Some((309, 174))), 1.0);
        assert_eq!(natural_scale(2560, Some((597, 336))), 1.0);
        assert_eq!(natural_scale(2880, Some((302, 189))), 2.0);
        assert_eq!(natural_scale(3840, Some((0, 0))), 1.0);
        assert_eq!(natural_scale(3840, None), 1.0);
    }
}
