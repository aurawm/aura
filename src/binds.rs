//! What bindings need besides being looked up: modes, in which other keys count for a while,
//! keys that do something when they come up again, and modifiers that are pressed alone.

use smithay::input::keyboard::{Keycode, Keysym, ModifiersState};

use crate::config::{Action, Bound, KeyMode, Trigger};
use crate::guide;
use crate::state::Aura;

/// How long somebody may take to press and let go of a modifier, in s. Whoever holds it for
/// longer had something else in mind.
const TAP_TIME: f64 = 0.5;

/// Something that a hand holds down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Key(Keycode),
    Button(u32),
}

/// What aura remembers from one key to the next.
#[derive(Debug, Default)]
pub struct Bindings {
    /// The name of the mode that is on.
    mode: Option<String>,
    /// What to do when something comes up again.
    releases: Vec<(Held, Action)>,
    /// When the last modifier went down, if nothing else has been touched since.
    tapped: Option<f64>,
}

impl Bindings {
    /// Has to be called when anything but a modifier has been touched.
    pub fn is_no_tap(&mut self) {
        self.tapped = None;
    }
}

impl Aura {
    // --- modes -------------------------------------------------------------

    /// The mode whose keys count now. Nobody can see it behind the lock.
    pub fn mode(&self) -> Option<(&str, &KeyMode)> {
        let name = (self.bindings.mode.as_deref()).filter(|_| self.lock.is_none())?;
        Some((name, self.config.mode.get(name)?))
    }

    /// The same one twice ends it.
    pub fn change_mode(&mut self, name: Option<String>) {
        if let Some(name) = &name
            && !self.config.mode.contains_key(name)
        {
            return self.remark(format!(
                "There is no mode {name}\nIt needs a [mode.{name}] in the configuration."
            ));
        }
        self.bindings.mode = name.filter(|name| self.bindings.mode.as_ref() != Some(name));
        self.show_mode();
    }

    /// Has to be called when a key of the mode has been used.
    pub fn use_up_mode(&mut self) {
        if self.mode().is_some_and(|(_, mode)| mode.once) {
            self.change_mode(None);
        }
    }

    /// Says what the keys do now. Has to be called when that may have changed.
    pub fn show_mode(&mut self) {
        if (self.bindings.mode.as_ref()).is_some_and(|it| !self.config.mode.contains_key(it)) {
            self.bindings.mode = None;
        }
        let text = self.mode().map(|(name, mode)| {
            let entries = guide::entries_of(&mode.binds, &self.config, self.modifier());
            let lines = entries
                .iter()
                .map(|it| format!("{}: {}", it.keys, it.purpose));
            let last = (!mode.pass_keys).then(|| "escape: back to the usual keys".to_owned());
            let lines: Vec<_> = lines.chain(last).collect();
            (format!("{name}\n{}", lines.join("\n")), mode.pass_keys)
        });
        // Whoever has given the keys to a game does not want to read this all the time.
        match text {
            Some((text, true)) => {
                self.show_mode_text(None);
                self.mention(text);
            }
            text => self.show_mode_text(text.map(|(text, _)| text)),
        }
    }

    // --- what is bound -----------------------------------------------------

    /// What something is bound to, if that may happen now.
    pub fn bound(&self, trigger: Trigger, modifiers: &ModifiersState) -> Option<&Bound> {
        self.bound_at_all(trigger, modifiers)
            .filter(|bound| self.may_happen(bound, trigger))
    }

    /// The same, but whether it may happen now or not.
    pub fn bound_at_all(&self, trigger: Trigger, modifiers: &ModifiersState) -> Option<&Bound> {
        let main = self.modifier();
        let usual = self.config.binds.bound_to(trigger, modifiers, main);
        let Some((name, mode)) = self.mode() else {
            return usual;
        };
        let own = mode.binds.bound_to(trigger, modifiers, main);
        own.or(usual.filter(|bound| match trigger {
            // What begins it ends it as well.
            Trigger::Key(_) | Trigger::Tap => {
                bound.action == Action::Mode(Some(name.to_owned())) || is_of_device(bound, trigger)
            }
            _ => true,
        }))
    }

    /// Behind the lock hardly anything happens.
    fn may_happen(&self, bound: &Bound, trigger: Trigger) -> bool {
        self.is_allowed(&bound.action) || bound.while_locked || is_of_device(bound, trigger)
    }

    // --- letting go --------------------------------------------------------

    /// Has to be called when something is held that is bound to this.
    pub fn await_release(&mut self, held: Held, bound: &Bound) {
        if bound.release != Action::None {
            self.bindings.releases.push((held, bound.release.clone()));
        }
    }

    /// Does what there is to do when this comes up.
    pub fn release(&mut self, held: Held) {
        let is_it = |(other, _): &mut (Held, Action)| *other == held;
        let due: Vec<_> = self.bindings.releases.extract_if(.., is_it).collect();
        for (_, action) in due {
            // A microphone that is on for as long as a key is held goes off again, whatever
            // has happened meanwhile.
            if self.is_allowed(&action) || matches!(action, Action::Spawn(_)) {
                self.perform(action);
            }
        }
    }

    /// The same for everything, if nobody will say when it comes up.
    pub fn release_all(&mut self) {
        self.bindings.tapped = None;
        while let Some((held, _)) = self.bindings.releases.first() {
            self.release(*held);
        }
    }

    // --- modifiers alone ---------------------------------------------------

    /// Has to be called for every key, with the modifiers from before one that comes up.
    pub fn watch_for_tap(&mut self, is_modifier: bool, is_pressed: bool, before: &ModifiersState) {
        if !is_modifier {
            // A letter that comes up late does not matter.
            if is_pressed {
                self.bindings.tapped = None;
            }
            return;
        }
        if is_pressed {
            self.bindings.tapped = Some(self.now());
            return;
        }
        let since = self.bindings.tapped.take();
        let is_quick = since.is_some_and(|since| self.now() - since < TAP_TIME);
        if !is_quick || self.gives_all_keys() || self.switcher.is_open() {
            return;
        }
        if let Some(bound) = self.bound(Trigger::Tap, before) {
            let action = bound.action.clone();
            self.use_up_mode();
            self.perform(action);
        }
    }
}

/// Whether something belongs to the computer and not to what is on the screen.
pub fn is_of_device(bound: &Bound, trigger: Trigger) -> bool {
    let Trigger::Key(key) = trigger else {
        return false;
    };
    let is_command = |action: &Action| matches!(action, Action::Spawn(_) | Action::None);
    let is_device_key = crate::input::is_device_key(Keysym::new(key));
    is_device_key && is_command(&bound.action) && is_command(&bound.release)
}
