//! aura: a tiling Wayland compositor where windows are physical objects.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Error, Result, bail, ensure};
use smithay::reexports::calloop::EventLoop;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use backend::Backend;
use backend::tty::Tty;
use backend::winit::Winit;
use config::Config;
use input::is_installed;
use journal::{Journal, Lines};
use state::Aura;

mod attention;
mod backend;
mod bars;
mod binds;
mod browse;
mod capture;
mod config;
mod convert;
mod dialogs;
mod docks;
mod ending;
mod files;
mod gamma;
mod geom;
mod gestures;
mod grabs;
mod guide;
mod handlers;
mod icons;
mod idle;
mod include;
mod input;
mod journal;
mod keys;
mod layout;
mod layouts;
mod leash;
mod linger;
mod listing;
mod lock;
mod monitors;
mod mouse;
mod notices;
mod origin;
mod pace;
mod panels;
mod pen;
mod physics;
mod power;
mod priority;
mod remote;
mod render;
mod rules;
mod sandbox;
mod shell;
mod signs;
mod sleep;
mod sound;
mod state;
mod switcher;
mod tear_off;
mod touch;
mod wallpaper;
mod watch;
mod x11;

/// What to log unless $AURA_LOG says otherwise. The DRM code of Smithay complains
/// whenever the session was quicker to take or give back the screen. Anything
/// that matters about that reaches aura as an error, too.
const LOG: &str = "warn,aura=info,smithay::backend::drm=error,smithay::backend::drm::device=off";

const HELP: &str = "\
A tiling Wayland compositor where windows are physical objects.

Usage: aura [options]
       aura do <action>
       aura state
       aura watch

Started from another desktop, aura runs in a window. Started from a text
console, it takes over the screen.

  do <action>       have the aura this runs in do what a key can do, for example
                    \"workspace 3\". The configuration lists all actions
  state             print what there is as JSON: screens, workspaces and windows
  watch             print it again whenever it has changed

Options:
  --config <file>   use this instead of ~/.config/aura/config.toml
  --check-config    say whether there is a mistake in it and exit
  --default-config  print the default configuration and exit
  --version         print the version and exit
  --help            print this and exit
";

fn main() -> Result<()> {
    let mut config_path = Config::default_path();
    let mut only_checks = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--config") => {
                config_path = PathBuf::from(args.next().context("--config needs a file")?);
                if !config_path.is_file() {
                    bail!("there is no file {}", config_path.display());
                }
            }
            Some("do") => {
                let action: Vec<_> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
                ensure!(!action.is_empty(), "\"aura do\" needs an action");
                return remote::ask(&format!("do {}", action.join(" ")));
            }
            Some(request @ ("state" | "watch")) => return remote::ask(request),
            Some("--check-config") => only_checks = true,
            Some("--default-config") => {
                print!("{}", config::DEFAULT_CONFIG);
                return Ok(());
            }
            Some("--version") => {
                println!("aura {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--help" | "-h") => {
                print!("{HELP}");
                return Ok(());
            }
            _ => bail!("unknown option {}\n\n{HELP}", arg.display()),
        }
    }

    if only_checks {
        return include::check(&config_path);
    }

    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let in_window = set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") || set("DISPLAY");
    // It has to stay for as long as aura runs.
    let journal = match in_window {
        true => Ok(None),
        false => Journal::open(),
    };
    let filter = EnvFilter::try_from_env("AURA_LOG").unwrap_or_else(|_| EnvFilter::new(LOG));
    let log = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        // Colours are for people, and only get in the way in a file.
        .with_ansi(std::io::stderr().is_terminal())
        // It would complain about a full disk in the same place, and end aura because that
        // fails as well.
        .log_internal_errors(false);
    match journal {
        Ok(Some(_)) => log.event_format(Lines::new()).init(),
        _ => log.init(),
    }
    if let Err(err) = &journal {
        warn!("nothing of this will be in the journal: {err}");
    }

    let (config, mistake) = match Config::load(&config_path) {
        Ok(config) => (config, None),
        Err(err) => {
            error!("starting with the default configuration: {err:#}");
            (Config::default(), Some(err))
        }
    };
    files::make_room();
    let result = run(config, config_path, mistake, in_window);
    if let (Err(err), Ok(Some(_))) = (&result, &journal) {
        // The console gets to know as well, but only once the journal is closed.
        error!("aura ends: {err:#}");
    }
    result
}

fn run(
    config: Config,
    config_path: PathBuf,
    mistake: Option<Error>,
    in_window: bool,
) -> Result<()> {
    let mut event_loop = EventLoop::<Aura>::try_new().context("cannot create an event loop")?;
    let mut state = if in_window {
        let (winit, events) = Winit::new()?;
        let backend = Backend::Winit(winit);
        let mut state = Aura::new(&mut event_loop, config, config_path, backend)?;
        Winit::start(&mut state, events)?;
        state
    } else {
        let (tty, events) = Tty::new()?;
        priority::go_first();
        let backend = Backend::Tty(tty);
        let mut state = Aura::new(&mut event_loop, config, config_path, backend)?;
        Tty::start(&mut state, events)?;
        state
    };

    if let Err(err) = ending::listen(&state) {
        warn!("aura cannot end properly if it is asked to by a signal: {err:#}");
    }
    state.watch_config();
    if let Some(mistake) = mistake {
        state.show_mistake(Some(format!(
            "{}\nUntil that is put right, aura uses its default settings.",
            config::explain(&mistake, state.config_path())
        )));
    }
    // It has to stay for as long as aura runs.
    let _listener = remote::listen(&mut state)
        .inspect_err(|err| warn!("\"aura do\" and the like will not work: {err:#}"));
    x11::start(&mut state);
    if matches!(state.backend, Backend::Tty(_)) {
        introduce(&state);
        // In a window, that is up to the desktop around it.
        if let Err(err) = sleep::listen(&mut state) {
            warn!("the screen will not be locked before the computer sleeps: {err:#}");
        }
    }
    for command in state.config.autostart.clone() {
        state.run(&command, &[]);
    }
    // The first frame, which nothing else would ask for.
    state.settle();
    event_loop
        .run(None, &mut state, Aura::settle)
        .context("the event loop failed")
}

/// Tells D-Bus and systemd how to reach aura, for the sake of the services they
/// start, such as notifications and what programs need to share the screen. In a
/// window aura must not do that: the services belong to the desktop around it.
fn introduce(state: &Aura) {
    let mut program = state.program(INTRODUCE);
    program.args(["--systemd", "WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP"]);
    program.arg("XDG_SESSION_TYPE");
    // The desktop before this one may have left its own.
    program.arg(match state.x11 {
        Some(_) => "DISPLAY",
        None => "DISPLAY=",
    });
    if let Err(err) = carry_out(program) {
        return info!("services may not find aura: {INTRODUCE} {err:#}");
    }
    if is_installed(SYSTEMCTL) {
        // It outlives a session if somebody logs in again soon, but what shares the screen
        // for it does not. It only looks for that when it starts, so it would tell every
        // program that there is no screen to share. aura cannot wait until it is done,
        // because it waits for something that waits for aura.
        let mut program = state.program(SYSTEMCTL);
        program.args(["--user", "--quiet", "--no-block", "try-restart", PORTAL]);
        if let Err(err) = carry_out(program) {
            info!("programs may not be able to share the screen: {SYSTEMCTL} {err:#}");
        }
    }
}

/// Runs a program that has to be done before anything else is started.
fn carry_out(mut program: Command) -> Result<()> {
    let mut child = program.spawn().context("cannot be run")?;
    let (sender, result) = mpsc::channel();
    thread::spawn(move || sender.send(child.wait()));
    let status = (result.recv_timeout(PATIENCE).context("does not answer")?)
        .context("cannot be waited for")?;
    ensure!(status.success(), "ended with {status}");
    Ok(())
}

const INTRODUCE: &str = "dbus-update-activation-environment";
const SYSTEMCTL: &str = "systemctl";
/// What programs ask for the screen, unless they do without a portal.
const PORTAL: &str = "xdg-desktop-portal.service";
/// How long D-Bus and systemd may each hold up the start.
const PATIENCE: Duration = Duration::from_secs(2);
