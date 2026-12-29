//! Getting a processor in time.
//!
//! While a large program is being built or starts, more wants to run than there are
//! processors, and a compositor that has to queue for one is late with its picture. So aura
//! asks to go before ordinary programs. It takes the lowest priority that does that, and
//! sound, which cannot wait at all, still goes before it. The system only allows this to
//! programs that it trusts; the README says how.

use std::io;

use tracing::info;

/// Has the thread that calls this go before ordinary programs, but nothing that it starts.
pub fn go_first() {
    match raise() {
        Ok(()) => info!("goes before other programs when the processors are busy"),
        Err(err) => info!("has to queue like other programs when the processors are busy: {err}"),
    }
}

fn raise() -> io::Result<()> {
    // SAFETY: two system calls that only look at `param`, which outlives them.
    let result = unsafe {
        let param = libc::sched_param {
            sched_priority: libc::sched_get_priority_min(libc::SCHED_RR),
        };
        libc::sched_setscheduler(
            0,
            libc::SCHED_RR | libc::SCHED_RESET_ON_FORK,
            &raw const param,
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::thread;

    use super::*;

    #[test]
    fn what_is_started_is_not_raised_as_well() {
        // The other tests go on as they are.
        let test = || {
            let _ = raise();
            // SAFETY: a system call without memory.
            let policy = || unsafe { libc::sched_getscheduler(0) };
            assert_eq!(thread::spawn(policy).join().unwrap(), libc::SCHED_OTHER);
            let cat = Command::new("cat").arg("/proc/self/stat").output().unwrap();
            let said = String::from_utf8(cat.stdout).unwrap();
            // Its 41st field is the policy, and the name before the third may have spaces.
            let after_name = said.rsplit(')').next().unwrap();
            assert_eq!(after_name.split_whitespace().nth(38), Some("0"));
        };
        thread::spawn(test).join().unwrap();
    }
}
