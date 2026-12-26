//! aura: a tiling Wayland compositor where windows are physical objects.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use smithay::reexports::calloop::EventLoop;
use tracing::error;
use tracing_subscriber::EnvFilter;

use backend::Backend;
use backend::tty::Tty;
use backend::winit::Winit;
use config::Config;
use state::Aura;

mod backend;
mod bars;
mod capture;
mod config;
mod convert;
mod geom;
mod grabs;
mod handlers;
mod input;
mod layout;
mod lock;
mod physics;
mod render;
mod rules;
mod shell;
mod sound;
mod state;
mod x11;

/// What to log unless $AURA_LOG says otherwise. The DRM code of Smithay complains
/// whenever the session was quicker to take or give back the screen. Anything
/// that matters about that reaches aura as an error, too.
const LOG: &str = "warn,aura=info,smithay::backend::drm=error,smithay::backend::drm::device=off";

const HELP: &str = "\
A tiling Wayland compositor where windows are physical objects.

Usage: aura [options]

Started from another desktop, aura runs in a window. Started from a text
console, it takes over the screen.

Options:
  --config <file>   use this instead of ~/.config/aura/config.toml
  --default-config  print the default configuration and exit
  --version         print the version and exit
  --help            print this and exit
";

fn main() -> Result<()> {
    let mut config_path = Config::default_path();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--config") => {
                config_path = PathBuf::from(args.next().context("--config needs a file")?);
                if !config_path.is_file() {
                    bail!("there is no file {}", config_path.display());
                }
            }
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

    let filter = EnvFilter::try_from_env("AURA_LOG").unwrap_or_else(|_| EnvFilter::new(LOG));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let config = Config::load(&config_path).unwrap_or_else(|err| {
        error!("starting with the default configuration: {err:#}");
        Config::default()
    });
    run(config, config_path)
}

fn run(config: Config, config_path: PathBuf) -> Result<()> {
    let mut event_loop = EventLoop::<Aura>::try_new().context("cannot create an event loop")?;
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let mut state = if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") || set("DISPLAY") {
        let (winit, events) = Winit::new()?;
        let backend = Backend::Winit(winit);
        let mut state = Aura::new(&mut event_loop, config, config_path, backend)?;
        Winit::start(&mut state, events)?;
        state
    } else {
        let (tty, events) = Tty::new()?;
        let backend = Backend::Tty(tty);
        let mut state = Aura::new(&mut event_loop, config, config_path, backend)?;
        Tty::start(&mut state, events)?;
        state
    };

    x11::start(&mut state);
    for command in state.config.autostart.clone() {
        state.run(&command, &[]);
    }
    // The first frame, which nothing else would ask for.
    state.settle();
    event_loop
        .run(None, &mut state, Aura::settle)
        .context("the event loop failed")
}
