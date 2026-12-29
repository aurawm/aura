//! Notices when the configuration file, or one that it includes, has been saved.
//!
//! It is the directory that is watched, because most editors do not change a file but put
//! another one in its place. What happened there does not matter: whoever is called looks
//! at the file and finds out whether that has changed.

use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Interest, Mode, PostAction, RegistrationToken};
use smithay::reexports::rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use smithay::reexports::rustix::io::{Errno, read};
use tracing::{info, warn};

use crate::include::sources;
use crate::state::Aura;

/// How long to wait for the rest of what an editor does when it saves.
const SETTLING_TIME: Duration = Duration::from_millis(100);

#[derive(Debug, Default)]
pub struct Watch {
    source: Option<RegistrationToken>,
    is_settling: bool,
    /// The files of the configuration as they were when they were read last, even if there
    /// is a mistake in them.
    seen: Vec<(PathBuf, Option<String>)>,
}

impl Aura {
    /// Applies the configuration whenever it is saved from now on. Has to be called again
    /// when it is read, because it may be a link to another file by then.
    pub fn watch_config(&mut self) {
        self.watch.seen = sources(self.config_path());
        if let Some(source) = self.watch.source.take() {
            self.event_loop.remove(source);
        }
        let files = self.watch.seen.iter();
        let places: Vec<_> = files.flat_map(|(path, _)| directories(path)).collect();
        let changes = match open(&places) {
            Ok(changes) => changes,
            Err(err) => return warn!("cannot tell when the configuration is saved: {err}"),
        };
        let Some(changes) = changes else {
            return info!("there is no configuration to watch");
        };
        let changes = Generic::new(changes, Interest::READ, Mode::Level);
        let source = self.event_loop.insert_source(changes, |_, changes, state| {
            let mut buffer = [0; 4096];
            loop {
                match read(&**changes, &mut buffer) {
                    Ok(1..) => {}
                    Err(Errno::INTR) => {}
                    _ => break,
                }
            }
            state.settle_config();
            Ok(PostAction::Continue)
        });
        match source {
            Ok(source) => self.watch.source = Some(source),
            Err(err) => warn!("cannot tell when the configuration is saved: {err}"),
        }
    }

    fn settle_config(&mut self) {
        if self.watch.is_settling {
            return;
        }
        let timer = Timer::from_duration(SETTLING_TIME);
        let timer = self.event_loop.insert_source(timer, |_, _, state| {
            state.watch.is_settling = false;
            // Without a file nothing happens, because there will soon be another one.
            let files = sources(state.config_path());
            let is_there = files.first().is_some_and(|(_, text)| text.is_some());
            if is_there && files != state.watch.seen {
                state.reload_config();
            }
            TimeoutAction::Drop
        });
        self.watch.is_settling = timer.is_ok();
    }
}

/// Where something happens when the file is saved. A link to a file changes in one place,
/// and what is in it in another one.
fn directories(path: &Path) -> Vec<PathBuf> {
    let parent = |path: &Path| match path.parent() {
        Some(parent) if parent.as_os_str().is_empty() => PathBuf::from("."),
        Some(parent) => parent.to_owned(),
        None => PathBuf::from("/"),
    };
    let mut directories = vec![parent(path)];
    if let Ok(target) = path.canonicalize() {
        directories.push(parent(&target));
    }
    directories
}

/// Nothing if none of the directories is there.
fn open(directories: &[PathBuf]) -> Result<Option<OwnedFd>> {
    let changes = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
    let kinds = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::CREATE;
    let mut is_any_there = false;
    for directory in directories {
        match inotify::add_watch(&changes, directory, kinds) {
            Ok(_) => is_any_there = true,
            Err(Errno::NOENT | Errno::NOTDIR) => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(is_any_there.then_some(changes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_watched_at_both_ends() {
        let base = std::env::temp_dir().join(format!("aura-watch-{}", std::process::id()));
        let (here, there) = (base.join("here"), base.join("there"));
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        let there = there.canonicalize().unwrap();
        std::fs::write(there.join("file"), "").unwrap();
        std::os::unix::fs::symlink(there.join("file"), here.join("config.toml")).unwrap();
        let found = directories(&here.join("config.toml"));
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(found, [here, there]);
    }

    #[test]
    fn a_directory_may_be_missing() {
        assert_eq!(directories(Path::new("config.toml"))[0], Path::new("."));
        let nowhere = [PathBuf::from("/nowhere/at/all")];
        assert!(open(&nowhere).unwrap().is_none());
        assert!(open(&[std::env::temp_dir()]).unwrap().is_some());
    }
}
