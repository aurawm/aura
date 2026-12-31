//! Which window a program has been started from, such as a terminal.

use smithay::reexports::wayland_server::Resource;
use smithay::wayland::shell::xdg::ToplevelSurface;

use crate::shell::WindowId;
use crate::state::Aura;

/// How many programs there can be in between, such as shells and scripts.
const GENERATIONS: usize = 32;

impl Aura {
    /// The window of the program that has started the one of this window, or that of the
    /// program before that. If that one has several, it is the one that was used last.
    pub fn origin_of(&self, toplevel: &ToplevelSurface) -> Option<WindowId> {
        let own = self.pid_of(toplevel)?;
        let owners: Vec<_> = (self.apps.iter())
            .filter_map(|(id, app)| Some((*id, self.pid_of(app.toplevel()?)?)))
            .collect();
        let mut ancestors = std::iter::successors(parent_of(own), |pid| parent_of(*pid));
        let origin = (ancestors.by_ref().take(GENERATIONS))
            .find(|pid| *pid != own && owners.iter().any(|(_, owner)| owner == pid))?;
        let ids = owners.iter().filter(|(_, owner)| *owner == origin);
        let ids: Vec<_> = ids.map(|(id, _)| *id).collect();
        let focused = self.shell.focused();
        (focused.filter(|id| ids.contains(id))).or(ids.last().copied())
    }

    /// The program that a window belongs to.
    pub fn pid_of(&self, toplevel: &ToplevelSurface) -> Option<i32> {
        let client = toplevel.wl_surface().client()?;
        Some(client.get_credentials(&self.display).ok()?.pid)
    }
}

/// Who has started a program.
fn parent_of(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parent_in(&stat).filter(|parent| *parent > 1)
}

/// The name of the program is in brackets and can have anything in it, even brackets.
fn parent_in(stat: &str) -> Option<i32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_know_who_has_started_them() {
        assert_eq!(parent_in("12 (a) R) S 7 12 12 0"), Some(7));
        assert_eq!(parent_in("nonsense"), None);
        let own = std::process::id().cast_signed();
        assert_eq!(
            parent_of(own),
            Some(std::os::unix::process::parent_id().cast_signed())
        );
    }
}
