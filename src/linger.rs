//! Something that is dragged from one program to another, over a tab. If it stays there for a
//! moment, that tab comes to the front, so that it can be dropped into its window.

use std::time::Duration;

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use tracing::warn;

use crate::shell::WindowId;
use crate::state::{Aura, Under};

/// How long that takes, in seconds. On the way to somewhere else nobody stays that long.
const MOMENT: f64 = 0.4;

#[derive(Debug, Default)]
pub struct Linger {
    /// Whether a program lets something be dragged.
    pub is_on: bool,
    /// The tab under the cursor, and since when.
    tab: Option<(WindowId, f64)>,
}

impl Aura {
    /// Has to be called when the cursor has moved, with what is under it.
    pub fn linger(&mut self, under: &Under) {
        // A program that ends in the middle of it does not say so. With a window in the hand
        // the tabs are up to something else.
        let is_dragging =
            self.linger.is_on && self.pointer.is_grabbed() && self.shell.carried().is_none();
        let is_behind = |id: &WindowId| self.shell.window(*id).is_some_and(|w| w.is_covered());
        let tab = under.tab.filter(is_behind).filter(|_| is_dragging);
        if self.linger.tab.map(|(tab, _)| tab) == tab {
            return;
        }
        let there = tab.map(|tab| (tab, self.now()));
        self.linger.tab = there;
        let Some((tab, _)) = there else { return };
        let moment = Timer::from_duration(Duration::from_secs_f64(MOMENT));
        let waits = self.event_loop.insert_source(moment, move |_, _, state| {
            if state.linger.tab == there {
                state.linger.tab = None;
                state.shell.focus(tab);
                state.needs_redraw = true;
            }
            TimeoutAction::Drop
        });
        if let Err(err) = waits {
            warn!("cannot wait for a moment: {err}");
        }
    }
}
