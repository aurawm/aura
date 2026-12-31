//! What scripts, bars and people at a terminal can ask of aura: `aura do`, `aura state` and
//! `aura watch` ([ADR-0009](../docs/adr/0009-aura-listens-to-its-own-command.md)).
//!
//! These connect to a socket next to that of the Wayland display and named after it, so
//! whoever finds the one finds the other. A request is one line. The answer to "do" is "ok"
//! or what is wrong, and that to the others is a line of JSON, to "watch" a new one
//! whenever something has changed.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use smithay::desktop::layer_map_for_output;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction};
use smithay::wayland::shell::wlr_layer::Layer;
use tracing::warn;

use crate::config::{Action, FullscreenKind, WORKSPACES};
use crate::geom::Rect;
use crate::handlers::is_mapped;
use crate::shell::CellId;
use crate::state::{Aura, names};

/// No request is longer than this, in bytes.
const MAX_REQUEST: usize = 64 * 1024;
const OK: &str = "ok";
const ERROR: &str = "error: ";

fn path(display: &OsStr) -> Result<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("$XDG_RUNTIME_DIR is not set")?;
    // It can be a full path as well.
    let display = PathBuf::from(display);
    let name = display.file_name().context("$WAYLAND_DISPLAY is empty")?;
    let mut file = OsStr::new("aura-").to_owned();
    file.push(name);
    file.push(".sock");
    Ok(PathBuf::from(runtime).join(file))
}

// --- the command -----------------------------------------------------------

/// Sends a request to the aura that this program runs in, and prints the answer.
pub fn ask(request: &str) -> Result<()> {
    ensure!(!request.contains('\n'), "a request is only one line");
    let display = std::env::var_os("WAYLAND_DISPLAY")
        .context("$WAYLAND_DISPLAY is not set, so this does not run in aura")?;
    let path = path(&display)?;
    let mut stream = UnixStream::connect(&path)
        .with_context(|| format!("aura does not answer at {}", path.display()))?;
    writeln!(stream, "{request}")?;
    let mut out = std::io::stdout().lock();
    for line in BufReader::new(stream).lines() {
        let line = line.context("aura has gone away")?;
        if let Some(mistake) = line.strip_prefix(ERROR) {
            bail!("{mistake}");
        }
        if line != OK
            && let Err(err) = writeln!(out, "{line}").and_then(|()| out.flush())
        {
            // Whoever reads this has had enough, such as head.
            ensure!(err.kind() == ErrorKind::BrokenPipe, err);
            break;
        }
    }
    Ok(())
}

// --- aura ------------------------------------------------------------------

/// Somebody who wants to hear about every change.
pub struct Watcher {
    stream: Rc<UnixStream>,
    told: String,
}

/// The socket disappears together with this.
pub struct Listener(PathBuf);

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What is there, for programs. Everything is counted from 1.
#[derive(Serialize)]
struct Report {
    screens: Vec<ScreenReport>,
    workspaces: Vec<WorkspaceReport>,
    windows: Vec<WindowReport>,
    panels: Vec<PanelReport>,
    keyboard: KeyboardReport,
    is_locked: bool,
    is_overview: bool,
}

#[derive(Serialize)]
struct Place {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Serialize)]
struct ScreenReport {
    name: String,
    #[serde(flatten)]
    place: Place,
    workspace: usize,
    is_active: bool,
    /// Whether a program keeps taking pictures of it.
    is_shared: bool,
}

#[derive(Serialize)]
struct WorkspaceReport {
    number: usize,
    screen: Option<String>,
    /// Column and row of the cell that one sees there, or would.
    cell: [usize; 2],
    is_shown: bool,
    /// Whether one of its windows wants attention.
    is_urgent: bool,
    windows: usize,
}

#[derive(Serialize)]
struct WindowReport {
    id: u32,
    app_id: String,
    title: String,
    /// `None` in the scratchpad.
    workspace: Option<usize>,
    cell: [usize; 2],
    /// Where it belongs while its cell is shown, even if it is still on its way there.
    #[serde(flatten)]
    place: Place,
    is_focused: bool,
    is_floating: bool,
    /// Whether it stays in view, whatever its screen shows.
    is_sticky: bool,
    is_urgent: bool,
    /// Whether a program keeps taking pictures of it alone.
    is_shared: bool,
    fullscreen: Option<&'static str>,
}

#[derive(Serialize)]
struct KeyboardReport {
    /// The name of the layout that is used, and its number.
    layout: Option<String>,
    number: u32,
    layouts: Vec<String>,
    /// The name of the one that is on.
    mode: Option<String>,
}

/// A bar, a notification or something like that.
#[derive(Serialize)]
struct PanelReport {
    /// What it calls itself, which rules go by.
    name: String,
    screen: String,
    layer: &'static str,
    /// On its screen.
    #[serde(flatten)]
    place: Place,
}

impl From<Rect> for Place {
    fn from(rect: Rect) -> Self {
        let [x, y, width, height] = [rect.x, rect.y, rect.w, rect.h].map(f64::round);
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Lets programs ask. aura works without that as well.
pub fn listen(state: &mut Aura) -> Result<Listener> {
    let path = path(&state.socket)?;
    // The display is ours alone, so this was left by an aura that has crashed.
    if let Err(err) = std::fs::remove_file(&path) {
        ensure!(err.kind() == ErrorKind::NotFound, err);
    }
    let listener = UnixListener::bind(&path)?;
    listener.set_nonblocking(true)?;
    let source = Generic::new(listener, Interest::READ, Mode::Level);
    state
        .event_loop
        .insert_source(source, |_, listener, state| {
            while let Ok((stream, _)) = listener.accept() {
                if let Err(err) = state.receive(stream) {
                    warn!("cannot listen to a program: {err:#}");
                }
            }
            Ok(PostAction::Continue)
        })
        .map_err(|err| err.error)?;
    Ok(Listener(path))
}

impl Aura {
    fn receive(&mut self, stream: UnixStream) -> Result<()> {
        stream.set_nonblocking(true)?;
        let stream = Rc::new(stream);
        let source = Generic::new(stream.clone(), Interest::READ, Mode::Level);
        let mut request = Vec::new();
        self.event_loop
            .insert_source(source, move |_, _, state| {
                let goes_on = state.hear(&stream, &mut request);
                if !goes_on {
                    (state.watchers).retain(|watcher| !Rc::ptr_eq(&watcher.stream, &stream));
                }
                Ok(match goes_on {
                    true => PostAction::Continue,
                    false => PostAction::Remove,
                })
            })
            .map_err(|err| err.error)?;
        Ok(())
    }

    /// Reads what is there, and says whether there may be more.
    fn hear(&mut self, stream: &Rc<UnixStream>, request: &mut Vec<u8>) -> bool {
        let mut part = [0; 1024];
        match (&**stream).read(&mut part) {
            Ok(0) => return false,
            Ok(length) => request.extend_from_slice(&part[..length]),
            Err(err) => {
                return matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted);
            }
        }
        let is_watching = (self.watchers.iter()).any(|w| Rc::ptr_eq(&w.stream, stream));
        if is_watching {
            // It has nothing more to say, but goes on listening.
            request.clear();
            return true;
        }
        let Some(end) = request.iter().position(|byte| *byte == b'\n') else {
            return request.len() < MAX_REQUEST;
        };
        let request = String::from_utf8_lossy(&request[..end]).into_owned();
        if request.trim() == "watch" {
            self.watchers.push(Watcher {
                stream: stream.clone(),
                told: String::new(),
            });
            self.update_watchers();
            return true;
        }
        let answer = (self.answer(request.trim())).unwrap_or_else(|err| format!("{ERROR}{err:#}"));
        // Nobody may be there any more.
        let _ = say(stream, &answer);
        false
    }

    fn answer(&mut self, request: &str) -> Result<String> {
        if request == "state" {
            return self.report();
        }
        let Some(action) = request.strip_prefix("do ") else {
            bail!("\"{request}\" is neither \"do\" with an action, nor \"state\" or \"watch\"");
        };
        let action: Action = action.parse()?;
        ensure!(self.is_allowed(&action), "the screen is locked");
        if let Action::ShowWindow(number) = action {
            let is_there = self.apps.keys().any(|id| id.number() == number);
            ensure!(is_there, "there is no window {number}");
        }
        self.perform(action);
        Ok(OK.into())
    }

    /// Tells everybody who wants to know what has changed since the last time. Runs after
    /// every batch of events.
    pub fn update_watchers(&mut self) {
        if self.watchers.is_empty() {
            return;
        }
        let report = match self.report() {
            Ok(report) => report,
            Err(err) => return warn!("cannot say what there is: {err:#}"),
        };
        self.watchers.retain_mut(|watcher| {
            if watcher.told == report {
                return true;
            }
            watcher.told.clone_from(&report);
            // aura waits for nobody. One that does not read what it has asked for is let go,
            // which its source hears of as well.
            let is_heard = say(&watcher.stream, &report).is_ok();
            if !is_heard {
                let _ = watcher.stream.shutdown(Shutdown::Both);
            }
            is_heard
        });
    }

    fn report(&self) -> Result<String> {
        let shell = &self.shell;
        let screens = shell.screens().iter().enumerate();
        let screens = screens.map(|(index, screen)| ScreenReport {
            name: screen.name.clone(),
            place: screen.area.into(),
            workspace: screen.workspace + 1,
            is_active: index == shell.active_screen(),
            is_shared: (self.output_named(&screen.name))
                .is_some_and(|output| self.captures.is_screen_seen(output)),
        });
        let count = |workspace| {
            // Of one that has closed, only the picture is left for a moment.
            let apps = (self.apps.iter()).filter(|(_, app)| app.toplevel().is_some());
            let windows = apps.filter_map(|(id, _)| shell.window(*id));
            windows.filter(|w| w.cell().workspace == workspace).count()
        };
        let workspaces = (0..WORKSPACES).map(|index| {
            let summary = shell.workspace(index);
            WorkspaceReport {
                number: index + 1,
                screen: (shell.screens().get(summary.screen)).map(|screen| screen.name.clone()),
                cell: shell.view(index).position(),
                is_shown: summary.is_shown,
                is_urgent: self.calls_from(index),
                windows: count(index),
            }
        });
        let windows = self.apps.iter().filter_map(|(id, app)| {
            let [app_id, title] = names(app.toplevel()?);
            let window = shell.window(*id)?;
            let cell: CellId = window.cell();
            Some(WindowReport {
                id: id.number(),
                app_id,
                title,
                workspace: (!shell.is_stowed(*id)).then_some(cell.workspace + 1),
                cell: cell.position(),
                place: shell.place_in_cell(*id).into(),
                is_focused: shell.focused() == Some(*id),
                is_floating: window.is_floating(),
                is_sticky: shell.is_sticky(*id),
                is_urgent: app.is_urgent(),
                is_shared: self.captures.is_window_seen(*id),
                fullscreen: shell.fullscreen_kind(*id).map(|kind| match kind {
                    FullscreenKind::Pseudo => "pseudo",
                    FullscreenKind::Real => "real",
                }),
            })
        });
        let panels = self.outputs.iter().flat_map(|output| {
            let panels = layer_map_for_output(output);
            let shown = (panels.layers()).filter(|panel| is_mapped(panel.wl_surface()));
            let reports = shown.filter_map(|panel| {
                Some(PanelReport {
                    name: panel.namespace().into(),
                    screen: output.name(),
                    layer: match panel.layer() {
                        Layer::Background => "background",
                        Layer::Bottom => "bottom",
                        Layer::Top => "top",
                        Layer::Overlay => "overlay",
                    },
                    place: Rect::from(panels.layer_geometry(panel)?).into(),
                })
            });
            reports.collect::<Vec<_>>()
        });
        Ok(serde_json::to_string(&Report {
            screens: screens.collect(),
            workspaces: workspaces.collect(),
            windows: windows.collect(),
            panels: panels.collect(),
            keyboard: KeyboardReport {
                layout: (self.layouts.names.get(self.layouts.now as usize)).cloned(),
                number: self.layouts.now + 1,
                layouts: self.layouts.names.clone(),
                mode: self.mode().map(|(name, _)| name.to_owned()),
            },
            is_locked: self.lock.is_some(),
            is_overview: shell.is_overview(),
        })?)
    }
}

/// Fails if the other side has not read what it was told before.
fn say(mut stream: &UnixStream, line: &str) -> std::io::Result<()> {
    stream.write_all(format!("{line}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_is_named_after_the_display() {
        let name = |display: &str| {
            let path = path(OsStr::new(display)).unwrap();
            path.file_name().unwrap().to_str().unwrap().to_owned()
        };
        if std::env::var_os("XDG_RUNTIME_DIR").is_some() {
            assert_eq!(name("wayland-1"), "aura-wayland-1.sock");
            assert_eq!(name("/run/user/1000/wayland-1"), "aura-wayland-1.sock");
        }
    }
}
