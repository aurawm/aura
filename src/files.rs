//! How many files may be open at once.
//!
//! Every program costs aura some: its connection, and each picture that they share. A
//! session starts with room for 1024, and aura could not go on if there was none left. So it
//! takes as much as it may get. Programs that it starts have what aura had, because some of
//! them use `select`, which cannot deal with more.

use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::OnceLock;

use smithay::reexports::rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use tracing::warn;

/// What aura was started with, if it has more now.
static BEFORE: OnceLock<Rlimit> = OnceLock::new();

/// Has to be called before anything is started.
pub fn make_room() {
    let before = getrlimit(Resource::Nofile);
    let most = Rlimit {
        current: before.maximum,
        maximum: before.maximum,
    };
    match setrlimit(Resource::Nofile, most) {
        Ok(()) => _ = BEFORE.set(before),
        Err(err) => warn!("aura cannot have more files open than usual: {err}"),
    }
}

/// Has a program start with as much room as if aura had not started it.
pub fn leave_as_usual(program: &mut Command) {
    let Some(before) = BEFORE.get().copied() else {
        return;
    };
    // SAFETY: between fork and exec this makes one system call and nothing else.
    unsafe {
        program.pre_exec(move || Ok(setrlimit(Resource::Nofile, before)?));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_aura_itself_has_more_room() {
        let before = getrlimit(Resource::Nofile);
        make_room();
        assert_eq!(getrlimit(Resource::Nofile).current, before.maximum);

        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", "ulimit -Sn; ulimit -Hn"]);
        leave_as_usual(&mut shell);
        let said = String::from_utf8(shell.output().unwrap().stdout).unwrap();
        let name = |limit: Option<u64>| limit.map_or("unlimited".into(), |it| it.to_string());
        let expected = [before.current, before.maximum].map(name);
        assert_eq!(said.lines().collect::<Vec<_>>(), expected);
    }
}
