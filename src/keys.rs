//! Programs that want all keys for themselves, such as games, remote desktops and virtual
//! machines. They get them while they are typed into, until the user takes them back.

use std::collections::HashSet;

use smithay::wayland::keyboard_shortcuts_inhibit::{
    KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
};

use crate::config::Action;
use crate::state::{Aura, names};

pub struct Keys {
    state: KeyboardShortcutsInhibitState,
    /// An active one gets all keys.
    wishes: Vec<KeyboardShortcutsInhibitor>,
    /// The programs of which the user knows it by now, by what they call themselves.
    explained: HashSet<String>,
}

impl Keys {
    pub fn new(state: KeyboardShortcutsInhibitState) -> Self {
        Self {
            state,
            wishes: Vec::new(),
            explained: HashSet::new(),
        }
    }
}

impl Aura {
    /// What the program wants that is typed into right now.
    fn wish(&self) -> Option<&KeyboardShortcutsInhibitor> {
        let focus = self.keyboard.current_focus()?;
        let is_free = self.lock.is_none() && !self.shell.is_overview();
        (self.keys.wishes.iter()).find(|wish| is_free && *wish.wl_surface() == focus)
    }

    /// Whether the program that is typed into gets the keys that something is bound to. If
    /// a mode is on, somebody wants that right now.
    pub fn gives_all_keys(&self) -> bool {
        let is_active = (self.wish()).is_some_and(KeyboardShortcutsInhibitor::is_active);
        is_active && self.mode().is_none()
    }

    /// Takes the keys from the program that is typed into, or gives them back.
    pub fn take_keys(&mut self) {
        match self.wish() {
            Some(wish) if wish.is_active() => wish.inactivate(),
            Some(wish) => wish.activate(),
            None => {}
        }
    }
}

impl KeyboardShortcutsInhibitHandler for Aura {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.keys.state
    }

    fn new_inhibitor(&mut self, wish: KeyboardShortcutsInhibitor) {
        wish.activate();
        let app = (self.window_of(wish.wl_surface())).and_then(|id| self.apps.get(&id));
        let [app_id, title] = (app.and_then(|app| app.toplevel()).map(names)).unwrap_or_default();
        let name = if title.is_empty() { &app_id } else { &title };
        let key = self.config.binds.key_for(&Action::TakeKeys);
        let text = match key {
            Some(key) => format!("All keys go to {name}\nTake them back with {key}."),
            None => format!("All keys go to {name}\nNothing is bound to \"take-keys\"."),
        };
        self.keys.wishes.push(wish);
        if self.keys.explained.insert(app_id) {
            self.mention(text);
        }
    }

    fn inhibitor_destroyed(&mut self, wish: KeyboardShortcutsInhibitor) {
        (self.keys.wishes).retain(|other| other.wl_surface() != wish.wl_surface());
    }
}

smithay::delegate_keyboard_shortcuts_inhibit!(Aura);
