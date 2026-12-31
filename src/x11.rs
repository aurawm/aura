//! A place for X11 programs.
//!
//! aura only speaks Wayland. If xwayland-satellite is installed, it runs an X
//! server and passes the windows there on as those of a Wayland client. aura
//! claims a display number and listens on it from the start, but does not start
//! the satellite before somebody connects.
//!
//! The socket that programs connect to is a file in `/tmp`, where somebody may tidy up. No
//! X server notices that, and nobody could connect any more. So aura makes a new one, and
//! the next program gets a satellite of its own: there is no way to give the socket to one
//! that already runs.

use std::env;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{self, Child};

use anyhow::{Context, Result};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction, RegistrationToken};
use smithay::reexports::rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use smithay::reexports::rustix::io::{Errno, dup};
use smithay::reexports::rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with,
};
use smithay::reexports::rustix::process::{Pid, getpid, test_kill_process};
use tracing::{info, warn};

use crate::input::{is_installed, when_ended};
use crate::state::Aura;

const SATELLITE: &str = "xwayland-satellite";

/// Where all X servers leave their locks and sockets.
const DIRECTORY: &str = "/tmp";

/// Nobody runs more X servers than this.
const NUMBERS: std::ops::Range<u32> = 0..64;

pub struct X11 {
    display: Display,
    /// Waits for programs to connect while there is no satellite.
    waiting: RegistrationToken,
    satellite: Option<Satellite>,
    /// Those that lost their socket. Programs that they already serve do not notice, but
    /// nobody else gets to them.
    cut_off: Vec<Satellite>,
}

/// The running satellite. It ends when this is dropped, and does not get to
/// complain about aura being gone.
struct Satellite(Child);

impl Satellite {
    fn id(&self) -> Pid {
        Pid::from_child(&self.0)
    }
}

impl Drop for Satellite {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl X11 {
    /// What X11 programs find in `$DISPLAY`.
    pub fn name(&self) -> String {
        format!(":{}", self.display.number)
    }
}

/// Makes X11 programs welcome if that is possible.
pub fn start(state: &mut Aura) {
    if !is_installed(SATELLITE) {
        return info!("X11 programs cannot run, because {SATELLITE} is not installed");
    }
    match wait_for_programs(state) {
        Ok(x11) => {
            info!("X11 programs can connect to {}", x11.name());
            state.x11 = Some(x11);
            keep_watch(state);
        }
        Err(err) => warn!("X11 programs cannot run: {err:#}"),
    }
}

fn wait_for_programs(state: &Aura) -> Result<X11> {
    let display = Display::claim(Path::new(DIRECTORY)).context("there is no display for them")?;
    Ok(X11 {
        waiting: wait_at(state, &display)?,
        display,
        satellite: None,
        cut_off: Vec::new(),
    })
}

/// Starts a satellite as soon as somebody connects.
fn wait_at(state: &Aura, display: &Display) -> Result<RegistrationToken> {
    let listener = Generic::new(display.listener.try_clone()?, Interest::READ, Mode::Level);
    let waiting = state
        .event_loop
        .insert_source(listener, |_, _, state| {
            Ok(match start_satellite(state) {
                // From here on the X server answers.
                Ok(()) => PostAction::Disable,
                Err(err) => {
                    warn!("cannot start {SATELLITE}: {err:#}");
                    turn_away(state);
                    PostAction::Continue
                }
            })
        })
        .map_err(|err| err.error)?;
    Ok(waiting)
}

/// Notices from now on when somebody deletes the socket.
fn keep_watch(state: &Aura) {
    let Some(x11) = &state.x11 else { return };
    let result = x11.display.watch().and_then(|changes| {
        let changes = Generic::new(changes, Interest::READ, Mode::Level);
        let source = state.event_loop.insert_source(changes, |_, _, state| {
            // The directory may be another one by now, so this watch has done its duty. The
            // new one has to be there before anybody looks at the socket.
            keep_watch(state);
            mend(state);
            Ok(PostAction::Remove)
        });
        source.map(drop).map_err(|err| io::Error::other(err.error))
    });
    if let Err(err) = result {
        warn!("aura will not notice if the display of X11 programs is deleted: {err}");
    }
}

/// Has the next X11 program find a display again if somebody has deleted it.
fn mend(state: &mut Aura) {
    let Some(x11) = &mut state.x11 else { return };
    let name = x11.name();
    match x11.display.mend() {
        Ok(false) => return,
        Ok(true) => {}
        Err(err) => return warn!("{name} was deleted, and X11 programs cannot start: {err}"),
    }
    x11.cut_off.extend(x11.satellite.take());
    let Some(x11) = &state.x11 else { return };
    match wait_at(state, &x11.display) {
        Ok(waiting) => {
            state.event_loop.remove(x11.waiting);
            if let Some(x11) = &mut state.x11 {
                x11.waiting = waiting;
            }
            warn!("{name} was deleted. It is back, and X11 programs can start again");
        }
        Err(err) => warn!("{name} was deleted, and X11 programs cannot start: {err:#}"),
    }
}

fn start_satellite(state: &mut Aura) -> Result<()> {
    let mut command = state.program(SATELLITE);
    let toplevels = state.apps.values().filter_map(|app| app.toplevel());
    let owners: Vec<_> = toplevels.filter_map(|it| state.pid_of(it)).collect();
    let x11 = state.x11.as_mut().context("there is no display")?;
    // Now that there will be another one, those without a window are of no use any more.
    (x11.cut_off).retain(|satellite| owners.contains(&satellite.id().as_raw_nonzero().get()));
    // Unlike the original this duplicate stays open in the new process.
    let socket = dup(&x11.display.listener)?;
    command
        .arg(x11.name())
        .args(["-listenfd", &socket.as_raw_fd().to_string()])
        .env_remove("DISPLAY");
    if env::var_os("RUST_LOG").is_none() {
        // Its warnings are about things that happen all the time.
        command.env("RUST_LOG", "error");
    }
    let satellite = Satellite(command.spawn()?);
    let id = satellite.id();
    when_ended(&state.event_loop, id, move |state| {
        satellite_ended(state, id);
    })?;
    x11.satellite = Some(satellite);
    Ok(())
}

/// Usually because it crashed, and all X11 programs with it.
fn satellite_ended(state: &mut Aura, id: Pid) {
    let Some(x11) = &mut state.x11 else { return };
    x11.cut_off.retain(|satellite| satellite.id() != id);
    if (x11.satellite.as_ref()).is_none_or(|satellite| satellite.id() != id) {
        // It had no socket any more, so whoever connects next does not depend on it.
        return;
    }
    let status = x11.satellite.take().map(|mut satellite| satellite.0.wait());
    match status {
        Some(Ok(status)) if status.code().is_some() => {
            warn!("{SATELLITE} has ended ({status}). It has to be version 0.7 or newer");
        }
        Some(Ok(status)) => warn!("{SATELLITE} has ended ({status})"),
        Some(Err(err)) => warn!("lost track of {SATELLITE}: {err}"),
        None => {}
    }
    // Whoever connects next gets a new one. If that was in vain for those who
    // wait already, it would be in vain again, and again.
    turn_away(state);
    if let Some(x11) = &state.x11
        && let Err(err) = state.event_loop.enable(&x11.waiting)
    {
        warn!("X11 programs cannot run any more: {err}");
    }
}

fn turn_away(state: &Aura) {
    if let Some(x11) = &state.x11
        && let Err(err) = x11.display.turn_away()
    {
        warn!("cannot turn X11 programs away: {err}");
    }
}

/// A display number that belongs to aura for as long as this exists.
struct Display {
    number: u32,
    lock: PathBuf,
    socket: PathBuf,
    listener: UnixListener,
    /// What tells the socket from another one in the same place.
    identity: Identity,
}

/// The device and the number that a file has there.
type Identity = (u64, u64);

impl Display {
    /// Takes the first number no X server uses.
    fn claim(directory: &Path) -> io::Result<Self> {
        let sockets = directory.join(".X11-unix");
        make_directory(&sockets)?;
        let mut result = Err(ErrorKind::AddrInUse.into());
        for number in NUMBERS {
            let lock = directory.join(format!(".X{number}-lock"));
            let socket = sockets.join(format!("X{number}"));
            result = take_lock(&lock).and_then(|()| {
                let listener = listen(&socket).inspect_err(|_| drop(fs::remove_file(&lock)))?;
                Ok(Self {
                    number,
                    identity: identity(&socket)?,
                    lock,
                    socket,
                    listener,
                })
            });
            if result.is_ok() {
                break;
            }
        }
        result
    }

    /// Can be read from as soon as the lock is gone, or a socket, or the directory for them.
    /// What is not there cannot be watched, so the lock and the directory are put back.
    fn watch(&self) -> io::Result<OwnedFd> {
        let directory = self.socket.parent().ok_or(ErrorKind::NotFound)?;
        make_directory(directory)?;
        self.keep_lock()?;
        let changes = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        let itself = WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
        let in_there = WatchFlags::DELETE | WatchFlags::MOVED_FROM;
        inotify::add_watch(&changes, directory, itself | in_there)?;
        inotify::add_watch(&changes, &self.lock, itself)?;
        Ok(changes)
    }

    /// Puts back a socket that somebody has deleted, unless another X server has the number
    /// now. Says whether that was necessary, because whoever has the socket from before does
    /// not hear from anybody any more.
    fn mend(&mut self) -> io::Result<bool> {
        if self.has_socket() {
            return Ok(false);
        }
        self.keep_lock()?;
        self.listener = listen(&self.socket)?;
        self.identity = identity(&self.socket)?;
        Ok(true)
    }

    fn keep_lock(&self) -> io::Result<()> {
        match self.has_lock() {
            true => Ok(()),
            false => take_lock(&self.lock),
        }
    }

    fn has_socket(&self) -> bool {
        identity(&self.socket).is_ok_and(|it| it == self.identity)
    }

    fn has_lock(&self) -> bool {
        owner_of(&self.lock).is_some_and(|owner| owner == getpid())
    }

    /// Hangs up on everybody nobody has talked to yet.
    fn turn_away(&self) -> io::Result<()> {
        self.listener.set_nonblocking(true)?;
        while self.listener.accept().is_ok() {}
        self.listener.set_nonblocking(false)
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // Another X server may have taken the number if somebody has deleted them.
        if self.has_socket() {
            let _ = fs::remove_file(&self.socket);
        }
        if self.has_lock() {
            let _ = fs::remove_file(&self.lock);
        }
    }
}

fn make_directory(sockets: &Path) -> io::Result<()> {
    match fs::create_dir(sockets) {
        // Every user has to be able to add a socket, but not to remove one.
        Ok(()) => fs::set_permissions(sockets, Permissions::from_mode(0o1777)),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(err),
    }
}

fn identity(path: &Path) -> io::Result<Identity> {
    let file = fs::symlink_metadata(path)?;
    Ok((file.dev(), file.ino()))
}

/// Writes down who has the display, the way all X servers do it.
fn take_lock(path: &Path) -> io::Result<()> {
    if is_left_behind(path) {
        fs::remove_file(path)?;
    }
    let mut lock = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o444)
        .open(path)?;
    writeln!(lock, "{:>10}", process::id())
}

fn owner_of(lock: &Path) -> Option<Pid> {
    Pid::from_raw(fs::read_to_string(lock).ok()?.trim().parse().ok()?)
}

/// Whether the owner of a lock is gone.
fn is_left_behind(lock: &Path) -> bool {
    owner_of(lock).is_some_and(|owner| test_kill_process(owner) == Err(Errno::SRCH))
}

fn listen(path: &Path) -> io::Result<UnixListener> {
    // Not everybody who listens has a lock, so ask before taking a socket away.
    if is_abandoned(path) {
        fs::remove_file(path)?;
    }
    UnixListener::bind(path)
}

/// Whether there is a socket on which nobody listens any more.
fn is_abandoned(path: &Path) -> bool {
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let call = || {
        let socket = socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)?;
        connect(&socket, &SocketAddrUnix::new(path)?)
    };
    call() == Err(Errno::CONNREFUSED)
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::process::Command;
    use std::time::Duration;

    use smithay::reexports::rustix::io::read;

    use super::*;

    /// An empty directory in place of `/tmp`.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("aura-{name}-{}", process::id()));
            fs::create_dir_all(path.join(".X11-unix")).unwrap();
            Self(path)
        }

        fn lock(&self, number: u32) -> PathBuf {
            self.0.join(format!(".X{number}-lock"))
        }

        fn socket(&self, number: u32) -> PathBuf {
            self.0.join(format!(".X11-unix/X{number}"))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_display_is_only_taken_from_the_dead() {
        let scratch = Scratch::new("displays");
        // Somebody listens on the first one without having a lock.
        let _alive = UnixListener::bind(scratch.socket(0)).unwrap();
        // The owner of the second one is alive and well: this test.
        let locked = format!("{:>10}\n", process::id());
        fs::write(scratch.lock(1), &locked).unwrap();
        // The third one was left behind by a crash.
        let mut dead = Command::new("true").spawn().unwrap();
        dead.wait().unwrap();
        fs::write(scratch.lock(2), format!("{:>10}\n", dead.id())).unwrap();
        drop(UnixListener::bind(scratch.socket(2)).unwrap());

        let display = Display::claim(&scratch.0).unwrap();
        assert_eq!(display.number, 2);
        assert_eq!(fs::read_to_string(scratch.lock(2)).unwrap(), locked);
        UnixStream::connect(scratch.socket(2)).unwrap();
        assert_eq!(Display::claim(&scratch.0).unwrap().number, 3);

        drop(display);
        assert!(!scratch.lock(2).exists() && !scratch.socket(2).exists());
        UnixStream::connect(scratch.socket(0)).unwrap();
        assert!(!scratch.lock(0).exists());
        assert_eq!(fs::read_to_string(scratch.lock(1)).unwrap(), locked);
    }

    #[test]
    fn what_somebody_deletes_is_put_back() {
        let scratch = Scratch::new("tidied");
        let mut display = Display::claim(&scratch.0).unwrap();
        assert!(!display.mend().unwrap());

        // Only the socket, or the whole directory and the lock as well.
        fs::remove_file(scratch.socket(0)).unwrap();
        assert!(display.mend().unwrap());
        UnixStream::connect(scratch.socket(0)).unwrap();
        fs::remove_dir_all(scratch.0.join(".X11-unix")).unwrap();
        fs::remove_file(scratch.lock(0)).unwrap();
        let _changes = display.watch().unwrap();
        assert!(display.has_lock());
        assert!(display.mend().unwrap() && !display.mend().unwrap());

        // Those who connect now get to the new socket.
        let _visitor = UnixStream::connect(scratch.socket(0)).unwrap();
        display.listener.set_nonblocking(true).unwrap();
        display.listener.accept().unwrap();
    }

    #[test]
    fn a_number_that_somebody_else_took_is_theirs() {
        let scratch = Scratch::new("taken");
        let mut display = Display::claim(&scratch.0).unwrap();
        fs::remove_file(scratch.socket(0)).unwrap();
        fs::remove_file(scratch.lock(0)).unwrap();
        // Process 1 is always there.
        fs::write(scratch.lock(0), "         1\n").unwrap();
        let _theirs = UnixListener::bind(scratch.socket(0)).unwrap();
        display.mend().unwrap_err();
        drop(display);
        assert!(scratch.lock(0).exists());
        UnixStream::connect(scratch.socket(0)).unwrap();
    }

    #[test]
    fn it_does_not_go_unnoticed() {
        let scratch = Scratch::new("noticed");
        let display = Display::claim(&scratch.0).unwrap();
        for file in [scratch.socket(0), scratch.lock(0)] {
            let changes = display.watch().unwrap();
            let mut heard = [0; 1024];
            assert_eq!(read(&changes, &mut heard), Err(Errno::AGAIN));
            fs::remove_file(file).unwrap();
            assert!(read(&changes, &mut heard).unwrap() > 0);
        }
    }

    #[test]
    fn only_those_who_already_wait_are_turned_away() {
        let scratch = Scratch::new("visitors");
        let display = Display::claim(&scratch.0).unwrap();
        let visit = || {
            let visitor = UnixStream::connect(scratch.socket(0)).unwrap();
            let patience = Duration::from_millis(50);
            visitor.set_read_timeout(Some(patience)).unwrap();
            visitor
        };
        let mut early = visit();
        display.turn_away().unwrap();
        let mut late = visit();
        assert_eq!(early.read(&mut [0]).unwrap(), 0);
        let still_waiting = late.read(&mut [0]).unwrap_err();
        assert_eq!(still_waiting.kind(), ErrorKind::WouldBlock);
    }
}
