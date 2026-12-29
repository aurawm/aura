//! Keyboard layouts, if there is more than one.
//!
//! Keys of the layouts themselves can change it, such as both shift keys together if
//! `options` says so, and so can an action. Whoever types should not have to find out by
//! typing, so aura says which one it is now.

use smithay::input::keyboard::{Layout, xkb};

use crate::state::Aura;

/// Which layout to go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutChoice {
    Next,
    Previous,
    /// Counted from zero.
    Number(u32),
}

impl LayoutChoice {
    /// The one it stands for, if there is such a one.
    fn among(self, count: u32, now: u32) -> Option<u32> {
        let count = count.max(1);
        match self {
            Self::Next => Some((now + 1) % count),
            Self::Previous => Some((now + count - 1) % count),
            Self::Number(number) => (number < count).then_some(number),
        }
    }
}

/// What is known about them. Asking the keyboard takes more than looking.
#[derive(Debug, Default)]
pub struct Layouts {
    /// The one that stays when no key is held, counted from zero.
    pub now: u32,
    /// What people call them.
    pub names: Vec<String>,
}

impl Aura {
    pub fn switch_layout(&mut self, to: LayoutChoice) {
        let count = self.layouts.names.len() as u32;
        match to.among(count, self.layouts.now) {
            _ if count < 2 => self.mention("There is only one keyboard layout".into()),
            None => self.mention(format!("There are only {count} keyboard layouts")),
            Some(to) => {
                self.use_layout(to);
                self.mention_layout();
            }
        }
    }

    fn use_layout(&mut self, number: u32) {
        let keyboard = self.keyboard.clone();
        keyboard.with_xkb_state(self, |mut context| context.set_layout(Layout(number)));
        self.look_at_layouts();
        self.keep_layout();
    }

    /// Has the focused window remember the layout that is used now.
    pub fn keep_layout(&mut self) {
        let now = self.layouts.now;
        if let Some(app) = self.shell.focused().and_then(|id| self.apps.get_mut(&id)) {
            app.layout = now;
        }
    }

    /// Has to be called when there are others.
    pub fn look_at_layouts(&mut self) {
        let keyboard = self.keyboard.clone();
        self.layouts = keyboard.with_xkb_state(self, |context| {
            let xkb = context.xkb().lock().unwrap();
            let names = xkb
                .layouts()
                .map(|layout| xkb.layout_name(layout).to_owned());
            Layouts {
                // SAFETY: nothing keeps the state for longer than this.
                now: unsafe { xkb.state() }.serialize_layout(xkb::STATE_LAYOUT_LOCKED),
                names: names.collect(),
            }
        });
    }

    /// Has to be called after keys, because some of them may be there to change it.
    pub fn check_layout(&mut self) {
        if self.layouts.names.len() < 2 {
            return;
        }
        let before = self.layouts.now;
        self.look_at_layouts();
        // Otherwise the key may have been one that goes to another window, which has a layout
        // of its own.
        if self.layouts.now != before {
            self.keep_layout();
            self.mention_layout();
        }
    }

    fn mention_layout(&mut self) {
        if let Some(name) = self.layouts.names.get(self.layouts.now as usize) {
            self.show_briefly(name.clone());
        }
    }

    /// Has to be called when another window has got the focus. Every one starts with the
    /// first layout.
    pub fn recall_layout(&mut self) {
        let app = (self.shell.focused()).and_then(|id| self.apps.get(&id));
        let wanted = app.map(|app| app.layout);
        // There may have been more of them when the window was used last.
        let is_there = |wanted: &u32| (*wanted as usize) < self.layouts.names.len();
        if let Some(wanted) = wanted.filter(is_there)
            && self.config.input.keyboard.layout_per_window
            && wanted != self.layouts.now
        {
            self.use_layout(wanted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_go_around() {
        let from = |to: LayoutChoice, now| to.among(3, now);
        assert_eq!(from(LayoutChoice::Next, 0), Some(1));
        assert_eq!(from(LayoutChoice::Next, 2), Some(0));
        assert_eq!(from(LayoutChoice::Previous, 0), Some(2));
        assert_eq!(from(LayoutChoice::Number(2), 0), Some(2));
        assert_eq!(from(LayoutChoice::Number(3), 0), None);
    }
}
