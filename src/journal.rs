//! Where to read what went wrong.
//!
//! Once aura has the screen, nobody sees the console that it was started from, and a login
//! screen keeps nothing of what is written there. So aura writes to the journal of systemd
//! instead, if there is one: `journalctl -t aura`. That goes for everything that would have
//! been on the console, also for what a crash leaves behind and for what programs complain
//! about that aura starts.

use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::panic;
use std::path::Path;

use tracing::{Event, Level, Subscriber, error};
use tracing_subscriber::fmt::format::{Format, Full, Writer};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

const JOURNAL: &str = "/run/systemd/journal/stdout";

/// What systemd-cat(1) says as well: a name, no service, how much it matters if a line does
/// not say so (6, "info"), that lines may say so, and that nobody else needs to get them.
const GREETING: &str = "aura\n\n6\n1\n0\n0\n0\n";

/// While there is one, everything goes to the journal. After that the console is back, for
/// what aura has to say to whoever started it there when it ends.
pub struct Journal {
    console: OwnedFd,
}

impl Journal {
    /// There is none if somebody has already said where everything goes, as in
    /// `aura 2> aura.log`, or if there is no systemd.
    pub fn open() -> io::Result<Option<Self>> {
        let stderr = io::stderr();
        if !stderr.is_terminal() || !Path::new(JOURNAL).exists() {
            return Ok(None);
        }
        let journal = greet(Path::new(JOURNAL))?;
        let console = stderr.as_fd().try_clone_to_owned()?;
        put_in_place(journal.as_fd())?;
        mark_crashes();
        Ok(Some(Self { console }))
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        // There is nowhere left to say that it did not work.
        let _ = put_in_place(self.console.as_fd());
    }
}

fn greet(path: &Path) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(path)?;
    stream.shutdown(Shutdown::Read)?;
    stream.write_all(GREETING.as_bytes())?;
    Ok(stream)
}

/// What Rust says about a crash does not say how much it matters, so that nobody would find it
/// among the problems.
fn mark_crashes() {
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |crash| {
        // Only the first line of several would be marked.
        error!("{}", crash.to_string().replace('\n', " "));
        usual(crash);
    }));
}

/// Has everything that is meant for people go there, also from programs that are started.
fn put_in_place(new: BorrowedFd) -> io::Result<()> {
    // SAFETY: a system call without memory. Nobody owns the descriptor that it replaces.
    match unsafe { libc::dup2(new.as_raw_fd(), libc::STDERR_FILENO) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// Lines as the journal likes them: each says how much it matters, so that
/// `journalctl -p warning` finds the ones that do, and none says when, which the journal
/// knows itself.
pub struct Lines(Format<Full, ()>);

impl Lines {
    pub fn new() -> Self {
        Self(Format::default().without_time())
    }
}

impl<S, N> FormatEvent<S, N> for Lines
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        context: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        // See sd-daemon(3).
        let matters = match *event.metadata().level() {
            Level::ERROR => 3,
            Level::WARN => 4,
            Level::INFO => 6,
            _ => 7,
        };
        write!(writer, "<{matters}>")?;
        self.0.format_event(context, writer, event)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{Read, Seek};
    use std::os::unix::net::UnixListener;
    use std::sync::Arc;
    use std::{env, fs, process};

    use tracing::{info, warn};

    use super::*;

    #[test]
    fn the_journal_hears_who_it_is() {
        let path = env::temp_dir().join(format!("aura-journal-{}", process::id()));
        let _ = fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let mut stream = greet(&path).unwrap();
        fs::remove_file(&path).unwrap();
        stream.write_all(b"<4>it rains\n").unwrap();
        drop(stream);

        let mut heard = String::new();
        let (mut journal, _) = listener.accept().unwrap();
        journal.read_to_string(&mut heard).unwrap();
        // The name, the service and five settings, and only then what is said.
        let lines: Vec<_> = heard.lines().collect();
        assert_eq!(lines[0], "aura");
        assert_eq!(lines[7..], ["<4>it rains"]);
    }

    #[test]
    fn lines_say_how_much_they_matter() {
        let path = env::temp_dir().join(format!("aura-lines-{}", process::id()));
        let options = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path);
        let mut file = options.unwrap();
        fs::remove_file(&path).unwrap();

        let log = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(Arc::new(file.try_clone().unwrap()))
            .event_format(Lines::new())
            .finish();
        tracing::subscriber::with_default(log, || {
            info!("the sun shines");
            warn!("it rains");
        });

        let mut written = String::new();
        file.rewind().unwrap();
        file.read_to_string(&mut written).unwrap();
        let lines: Vec<_> = written.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("<6>") && lines[0].ends_with("the sun shines"));
        assert!(lines[1].starts_with("<4>") && lines[1].ends_with("it rains"));
    }
}
