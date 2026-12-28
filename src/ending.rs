//! Signals that ask aura to end, such as those of a session that is over. Without this they
//! would end it on the spot: a screen would keep the colours that a program has given it, and
//! programs would not hear that they have to go.

use std::io::{self, PipeReader, Read, pipe};
use std::os::fd::IntoRawFd;
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};

use anyhow::Result;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction};
use tracing::info;

use crate::state::Aura;

const SIGNALS: [(libc::c_int, &str); 3] = [
    (libc::SIGTERM, "SIGTERM"),
    (libc::SIGINT, "SIGINT"),
    (libc::SIGHUP, "SIGHUP"),
];

/// Where the event loop hears of a signal. It stays open for as long as aura runs.
static DOOR: AtomicI32 = AtomicI32::new(-1);

/// Runs in the middle of anything else, so all it may do is to leave a note.
extern "C" fn on_signal(signal: libc::c_int) {
    let note = signal as u8;
    // SAFETY: both are allowed here, and whoever was interrupted finds its last error again.
    unsafe {
        let error = libc::__errno_location();
        let before = *error;
        libc::write(DOOR.load(Ordering::Relaxed), ptr::from_ref(&note).cast(), 1);
        *error = before;
    }
}

/// From now on signals only leave a note. The second one of a kind is not that polite any
/// more, in case the first one had no effect. Programs that aura starts are not concerned.
fn catch() -> io::Result<PipeReader> {
    let (reader, writer) = pipe()?;
    DOOR.store(writer.into_raw_fd(), Ordering::Relaxed);
    for (signal, _) in SIGNALS {
        // SAFETY: everything that is not set here may be zero, and nothing else is changed.
        let result = unsafe {
            let mut before: libc::sigaction = std::mem::zeroed();
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
            action.sa_flags = libc::SA_RESTART | libc::SA_RESETHAND;
            match libc::sigaction(signal, ptr::null(), &mut before) {
                // Whoever has started aura with nohup, for example, does not want it to end.
                0 if before.sa_sigaction == libc::SIG_IGN => 0,
                0 => libc::sigaction(signal, &action, ptr::null_mut()),
                failed => failed,
            }
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(reader)
}

/// Has aura end properly when it gets one of them.
pub fn listen(state: &Aura) -> Result<()> {
    let notes = Generic::new(catch()?, Interest::READ, Mode::Level);
    let source = state.event_loop.insert_source(notes, |_, notes, state| {
        let mut note = [0];
        (&**notes).read_exact(&mut note)?;
        let is_it = |(signal, _): &&(libc::c_int, _)| *signal == libc::c_int::from(note[0]);
        let name = SIGNALS
            .iter()
            .find(is_it)
            .map_or("a signal", |(_, name)| name);
        info!("ending because of {name}");
        state.stop.stop();
        Ok(PostAction::Continue)
    });
    source.map_err(|err| err.error)?;
    Ok(())
}
