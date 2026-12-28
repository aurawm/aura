//! wlr-output-management. Programs such as kanshi and wdisplays see every monitor that is
//! plugged in, and arrange them.
//!
//! What they want counts instead of what the configuration says about a monitor, until
//! somebody changes that or aura ends. They cannot switch off the last one.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use smithay::output::{Mode as OutputMode, Output};
use smithay::reexports::wayland_protocols_wlr::output_management::v1::server::{
    zwlr_output_configuration_head_v1::{self, Error as WishError, ZwlrOutputConfigurationHeadV1},
    zwlr_output_configuration_v1::{self, Error as DraftError, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::{self, AdaptiveSyncState, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use smithay::utils::Transform;
use tracing::info;

use crate::backend::tty::{self, Plugged};
use crate::config::{self, SCALES, Turn};
use crate::sandbox::is_trusted;
use crate::state::Aura;

/// Who arranges the monitors, and how.
#[derive(Default)]
pub struct Arrangement {
    /// What programs want, by the name of the monitor.
    wanted: BTreeMap<String, config::Output>,
    arrangers: Vec<Arranger>,
    /// Counts how often something has changed.
    serial: u32,
}

/// A program that knows about the monitors.
struct Arranger {
    manager: ZwlrOutputManagerV1,
    heads: Vec<Head>,
}

/// What a program knows about one of them.
struct Head {
    object: ZwlrOutputHeadV1,
    modes: Vec<ZwlrOutputModeV1>,
    monitor: Plugged,
    told: Option<Shown>,
}

/// How a monitor is used, if it is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    mode: Mode,
    position: (i32, i32),
    transform: Transform,
    scale: f64,
}

/// Width, height, and how often it shows a new picture, in mHz.
type Mode = (i32, i32, i32);

/// What a program puts together before it asks for all of it at once.
pub struct Draft {
    manager: ZwlrOutputManagerV1,
    serial: u32,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    /// By the name of the monitor. `None` switches it off.
    wishes: BTreeMap<String, Option<Arc<Wish>>>,
    is_used: bool,
}

/// What a program wants of one monitor.
pub struct Wish {
    monitor: String,
    wanted: Mutex<Wanted>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Wanted {
    mode: Option<Mode>,
    position: Option<(i32, i32)>,
    transform: Option<Transform>,
    scale: Option<f64>,
    adapts: Option<bool>,
}

fn open<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ZwlrOutputManagerV1, _>(4, ());
}

fn mode_of(mode: OutputMode) -> Mode {
    (mode.size.w, mode.size.h, mode.refresh)
}

impl Shown {
    fn of(output: &Output) -> Option<Self> {
        Some(Self {
            mode: mode_of(output.current_mode()?),
            position: output.current_location().into(),
            transform: output.current_transform(),
            scale: output.current_scale().fractional_scale(),
        })
    }
}

impl Arranger {
    /// Tells the program about a monitor that it does not know yet.
    fn introduce(&mut self, monitor: &Plugged, display: &DisplayHandle) {
        let Some(client) = self.manager.client() else {
            return;
        };
        let version = self.manager.version();
        let head = client.create_resource::<ZwlrOutputHeadV1, _, Aura>(
            display,
            version,
            monitor.name.clone(),
        );
        let Ok(object) = head else { return };
        self.manager.head(&object);
        object.name(monitor.name.clone());
        object.description(monitor.description());
        if let Some((width, height)) = monitor.size {
            object.physical_size(width, height);
        }
        if version >= 2 {
            let about = &monitor.identity;
            object.make(about.make.clone());
            object.model(about.model.clone());
            object.serial_number(about.serial.clone());
        }
        let mode = |mode: &(OutputMode, bool)| {
            let (mode, is_preferred) = (mode_of(mode.0), mode.1);
            let new = client.create_resource::<ZwlrOutputModeV1, _, Aura>(
                display,
                version.min(3),
                (monitor.name.clone(), mode),
            );
            let new = new.ok()?;
            object.mode(&new);
            new.size(mode.0, mode.1);
            new.refresh(mode.2);
            if is_preferred {
                new.preferred();
            }
            Some(new)
        };
        let modes = monitor.modes.iter().filter_map(mode).collect();
        object.enabled(0);
        if version >= 4 {
            object.adaptive_sync(AdaptiveSyncState::Disabled);
        }
        self.heads.push(Head {
            object,
            modes,
            monitor: monitor.clone(),
            told: None,
        });
    }

    /// Says what is new. Returns whether anything is.
    fn update(&mut self, now: &[(&Plugged, Option<Shown>)], display: &DisplayHandle) -> bool {
        let is_there = |head: &mut Head| now.iter().any(|(monitor, _)| **monitor == head.monitor);
        let gone: Vec<_> = (self.heads)
            .extract_if(.., |head| !is_there(head))
            .collect();
        let mut is_new = !gone.is_empty();
        for head in gone {
            head.modes.iter().for_each(ZwlrOutputModeV1::finished);
            head.object.finished();
        }
        for (monitor, shown) in now {
            if !self.heads.iter().any(|head| head.monitor == **monitor) {
                self.introduce(monitor, display);
                is_new = true;
            }
            let head = self.heads.iter_mut().find(|head| head.monitor == **monitor);
            if let Some(head) = head.filter(|head| head.told != *shown) {
                head.tell(*shown);
                is_new = true;
            }
        }
        is_new
    }
}

impl Head {
    fn tell(&mut self, shown: Option<Shown>) {
        let (before, object) = (std::mem::replace(&mut self.told, shown), &self.object);
        if before.is_some() != shown.is_some() {
            object.enabled(shown.is_some().into());
        }
        let Some(shown) = shown else { return };
        if before.is_none_or(|before| before.mode != shown.mode) {
            let is_it = |mode: &&ZwlrOutputModeV1| {
                (mode.data::<(String, Mode)>()).is_some_and(|(_, mode)| *mode == shown.mode)
            };
            if let Some(mode) = self.modes.iter().find(is_it) {
                object.current_mode(mode);
            }
        }
        if before.is_none_or(|before| before.position != shown.position) {
            object.position(shown.position.0, shown.position.1);
        }
        if before.is_none_or(|before| before.transform != shown.transform) {
            object.transform(shown.transform.into());
        }
        if before.is_none_or(|before| before.scale != shown.scale) {
            object.scale(shown.scale);
        }
    }
}

impl Arrangement {
    /// Forgets what programs wanted.
    pub fn clear(&mut self) {
        self.wanted.clear();
    }

    /// Switches everything on again that programs have switched off.
    pub fn light_up(&mut self) {
        self.wanted.retain(|_, output| !output.off);
    }
}

impl Aura {
    /// How a monitor is to be used: as a program wants, or else as configured.
    pub fn output_config(&self, name: &str) -> config::Output {
        let wanted = self.arrangement.wanted.get(name);
        (wanted.or(self.config.output.get(name)).cloned()).unwrap_or_default()
    }

    /// Runs after every batch of events.
    pub fn update_arrangers(&mut self) {
        if self.arrangement.arrangers.is_empty() {
            return;
        }
        let Some(tty) = self.backend.tty() else {
            return;
        };
        let shown = |monitor: &Plugged| {
            let mut outputs = self.outputs.iter();
            Shown::of(outputs.find(|output| output.name() == monitor.name)?)
        };
        let now: Vec<_> = (tty.plugged().iter())
            .map(|monitor| (monitor, shown(monitor)))
            .collect();
        let Arrangement {
            arrangers, serial, ..
        } = &mut self.arrangement;
        let display = &self.display;
        let mut outdated: Vec<_> = (arrangers.iter_mut())
            .filter_map(|arranger| arranger.update(&now, display).then_some(arranger))
            .collect();
        if outdated.is_empty() {
            return;
        }
        *serial = serial.wrapping_add(1);
        for arranger in &mut outdated {
            arranger.manager.done(*serial);
        }
    }

    /// What the configuration would have to say so that a wish comes true. Nothing if that
    /// cannot be.
    fn granted(&self, monitor: &Plugged, wish: Option<Wanted>) -> Result<config::Output, String> {
        let name = &monitor.name;
        let mut output = self.output_config(name);
        let Some(wish) = wish else {
            output.off = true;
            return Ok(output);
        };
        // What it does not mention stays as it is.
        let output_on = self.outputs.iter().find(|output| output.name() == *name);
        let shown = output_on.and_then(Shown::of);
        output.off = false;
        if let Some((width, height, refresh)) = wish.mode.or(shown.map(|shown| shown.mode)) {
            let modes = monitor.modes.iter().map(|(mode, _)| mode);
            let fitting = modes.filter(|mode| (mode.size.w, mode.size.h) == (width, height));
            let best = match refresh {
                0 => fitting.max_by_key(|mode| mode.refresh),
                refresh => (fitting.filter(|mode| (mode.refresh - refresh).abs() < 1000))
                    .min_by_key(|mode| (mode.refresh - refresh).abs()),
            };
            let Some(mode) = best else {
                return Err(format!("{name} cannot show {width}x{height}@{refresh}"));
            };
            output.mode = Some(config::Mode {
                size: (mode.size.w as u16, mode.size.h as u16),
                refresh: Some(f64::from(mode.refresh) / 1000.0),
            });
        }
        let position = wish.position.or(shown.map(|shown| shown.position));
        output.position = position.map_or(output.position, |(x, y)| Some([x, y]));
        let transform = wish.transform.or(shown.map(|shown| shown.transform));
        output.transform = transform.map_or(output.transform, |it| Some(Turn(it)));
        output.scale = (wish.scale)
            .or(shown.map(|shown| shown.scale))
            .or(output.scale);
        if !output.scale.is_none_or(|scale| SCALES.contains(&scale)) {
            return Err(format!("{name} cannot have this scale"));
        }
        if wish.adapts == Some(true) {
            return Err(format!("{name} always keeps its pace"));
        }
        Ok(output)
    }

    /// Does what a program has put together, or only says whether it could.
    fn arrange_monitors(&mut self, draft: &Progress, is_test: bool) -> Result<(), String> {
        let plugged = (self.backend.tty()).map_or(Vec::new(), |tty| tty.plugged().to_vec());
        let mut wanted = self.arrangement.wanted.clone();
        for monitor in &plugged {
            let wish = draft.wishes.get(&monitor.name).ok_or("a monitor is new")?;
            let wish = wish.as_ref().map(|wish| *open(&wish.wanted));
            wanted.insert(monitor.name.clone(), self.granted(monitor, wish)?);
        }
        if plugged.iter().all(|monitor| wanted[&monitor.name].off) {
            return Err("nobody could see anything any more".into());
        }
        if is_test {
            return Ok(());
        }
        if !self.backend.tty().is_some_and(|tty| tty.is_active()) {
            return Err("another terminal is in front".into());
        }
        let before = std::mem::replace(&mut self.arrangement.wanted, wanted);
        tty::connect(self);
        let is_closed = self.backend.tty().is_some_and(|tty| tty.is_lid_closed());
        let is_done = |monitor: &Plugged| {
            let Some(wanted) = self.arrangement.wanted.get(&monitor.name) else {
                return true;
            };
            let output = self.outputs.iter().find(|it| it.name() == monitor.name);
            let shown = output.and_then(Output::current_mode);
            match (shown, wanted.mode) {
                (Some(shown), Some(wanted)) => {
                    let (width, height) = wanted.size;
                    (shown.size.w, shown.size.h) == (width.into(), height.into())
                }
                (Some(_), None) => true,
                // The screen of a closed laptop stays dark, but it will do as told.
                (None, _) => wanted.off || (is_closed && monitor.is_built_in),
            }
        };
        if !plugged.iter().all(is_done) {
            self.arrangement.wanted = before;
            tty::connect(self);
            return Err("a monitor does not go along with it".into());
        }
        Ok(())
    }
}

impl GlobalDispatch<ZwlrOutputManagerV1, ()> for Aura {
    fn bind(
        state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrOutputManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(manager, ());
        state.arrangement.arrangers.push(Arranger {
            manager,
            heads: Vec::new(),
        });
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        manager: &ZwlrOutputManagerV1,
        request: zwlr_output_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_output_manager_v1::Request as Asked;
        match request {
            Asked::CreateConfiguration { id, serial } => {
                let draft = Draft {
                    manager: manager.clone(),
                    serial,
                    progress: Mutex::default(),
                };
                data_init.init(id, draft);
            }
            Asked::Stop => {
                (state.arrangement.arrangers).retain(|arranger| arranger.manager != *manager);
                manager.finished();
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, manager: &ZwlrOutputManagerV1, _data: &()) {
        (state.arrangement.arrangers).retain(|arranger| arranger.manager != *manager);
    }
}

impl Dispatch<ZwlrOutputHeadV1, String> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _head: &ZwlrOutputHeadV1,
        _request: zwlr_output_head_v1::Request,
        _name: &String,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwlrOutputModeV1, (String, Mode)> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _mode: &ZwlrOutputModeV1,
        _request: zwlr_output_mode_v1::Request,
        _data: &(String, Mode),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, Draft> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        object: &ZwlrOutputConfigurationV1,
        request: zwlr_output_configuration_v1::Request,
        draft: &Draft,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_output_configuration_v1::Request as Asked;
        let mut progress = open(&draft.progress);
        let name = |head: &ZwlrOutputHeadV1| head.data::<String>().cloned().unwrap_or_default();
        let is_twice = match request {
            Asked::EnableHead { id, head } => {
                let wish = Arc::new(Wish {
                    monitor: name(&head),
                    wanted: Mutex::default(),
                });
                data_init.init(id, wish.clone());
                let before = progress.wishes.insert(name(&head), Some(wish));
                before.is_some()
            }
            Asked::DisableHead { head } => progress.wishes.insert(name(&head), None).is_some(),
            Asked::Apply | Asked::Test => {
                if std::mem::replace(&mut progress.is_used, true) {
                    let text = "this was asked for already";
                    return object.post_error(DraftError::AlreadyUsed, text);
                }
                // Something has changed since, so it may no longer fit.
                if draft.serial != state.arrangement.serial {
                    return object.cancelled();
                }
                let mut arrangers = state.arrangement.arrangers.iter();
                let own = arrangers.find(|arranger| arranger.manager == draft.manager);
                let is_left_out = |head: &Head| !progress.wishes.contains_key(&head.monitor.name);
                if own.is_some_and(|arranger| arranger.heads.iter().any(is_left_out)) {
                    let text = "this has to say something about every monitor";
                    return object.post_error(DraftError::UnconfiguredHead, text);
                }
                let is_test = matches!(request, Asked::Test);
                return match state.arrange_monitors(&progress, is_test) {
                    Ok(()) => object.succeeded(),
                    Err(reason) => {
                        info!("a program cannot arrange the monitors like that: {reason}");
                        object.failed();
                    }
                };
            }
            _ => return,
        };
        if is_twice {
            object.post_error(DraftError::AlreadyConfiguredHead, "one monitor came twice");
        }
    }
}

impl Dispatch<ZwlrOutputConfigurationHeadV1, Arc<Wish>> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        object: &ZwlrOutputConfigurationHeadV1,
        request: zwlr_output_configuration_head_v1::Request,
        wish: &Arc<Wish>,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_output_configuration_head_v1::Request as Asked;
        let mut wanted = open(&wish.wanted);
        let before = *wanted;
        let is_twice = match request {
            Asked::SetMode { mode } => match mode.data::<(String, Mode)>() {
                Some((monitor, mode)) if *monitor == wish.monitor => {
                    wanted.mode = Some(*mode);
                    before.mode.is_some()
                }
                _ => {
                    let text = "this mode belongs to another monitor";
                    return object.post_error(WishError::InvalidMode, text);
                }
            },
            Asked::SetCustomMode {
                width,
                height,
                refresh,
            } => {
                if width <= 0 || height <= 0 || refresh < 0 {
                    let text = "a mode has to be larger than nothing";
                    return object.post_error(WishError::InvalidCustomMode, text);
                }
                wanted.mode = Some((width, height, refresh));
                before.mode.is_some()
            }
            Asked::SetPosition { x, y } => {
                wanted.position = Some((x, y));
                before.position.is_some()
            }
            Asked::SetTransform { transform } => {
                let WEnum::Value(transform) = transform else {
                    let text = "nothing can be turned like that";
                    return object.post_error(WishError::InvalidTransform, text);
                };
                wanted.transform = Some(transform.into());
                before.transform.is_some()
            }
            Asked::SetScale { scale } => {
                if scale <= 0.0 {
                    let text = "a scale has to be more than 0";
                    return object.post_error(WishError::InvalidScale, text);
                }
                wanted.scale = Some(scale);
                before.scale.is_some()
            }
            Asked::SetAdaptiveSync { state } => {
                let WEnum::Value(state) = state else {
                    let text = "this is either on or off";
                    return object.post_error(WishError::InvalidAdaptiveSyncState, text);
                };
                wanted.adapts = Some(state == AdaptiveSyncState::Enabled);
                before.adapts.is_some()
            }
            _ => return,
        };
        if is_twice {
            object.post_error(WishError::AlreadySet, "one of these came twice");
        }
    }
}
