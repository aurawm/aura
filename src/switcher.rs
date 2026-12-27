//! Going back to a window that was used before, wherever it is.
//!
//! Going there takes a tap. For as long as the modifiers of the key stay down, a list shows
//! all windows, the last used one first, and nothing else happens until one is chosen.

use smithay::input::keyboard::{Keysym, ModifiersState};

use crate::render::{List, Row};
use crate::shell::WindowId;
use crate::state::{Aura, names};

/// How long a window has to have the focus to count as used, in seconds. The mouse and the
/// keys pass others on their way.
const GLANCE: f64 = 0.5;
/// How long the list takes to appear, in seconds. A tap is over by then.
const DELAY: f64 = 0.12;

#[derive(Default)]
pub struct Switcher {
    /// The last used one first. Some of them may be gone.
    used: Vec<WindowId>,
    /// What has the focus, and since when.
    current: Option<(WindowId, f64)>,
    choice: Option<Choice>,
    pub list: List,
}

struct Choice {
    windows: Vec<WindowId>,
    chosen: usize,
    since: f64,
    held: Held,
}

/// The modifiers that belong to the key, without shift, which only changes the direction.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    ctrl: bool,
    alt: bool,
    logo: bool,
}

impl Held {
    fn of(modifiers: &ModifiersState) -> Self {
        Self {
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            logo: modifiers.logo,
        }
    }

    fn is_any(self) -> bool {
        self.ctrl || self.alt || self.logo
    }

    /// Whether all of them are down.
    fn is_still(self, now: Self) -> bool {
        (now.ctrl || !self.ctrl) && (now.alt || !self.alt) && (now.logo || !self.logo)
    }
}

/// What a key does while the list is there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn {
    Next,
    Back,
    Choose,
    Leave,
}

impl Turn {
    pub fn from_key(symbol: Keysym) -> Option<Self> {
        Some(match symbol {
            Keysym::Down | Keysym::Right => Self::Next,
            Keysym::Up | Keysym::Left => Self::Back,
            Keysym::Return | Keysym::KP_Enter => Self::Choose,
            Keysym::Escape => Self::Leave,
            _ => return None,
        })
    }
}

impl Switcher {
    pub fn is_open(&self) -> bool {
        self.choice.is_some()
    }

    fn use_now(&mut self, id: WindowId) {
        self.used.retain(|other| *other != id);
        self.used.insert(0, id);
    }

    /// Follows the focus. A window that had it only for a moment was not used.
    fn follow(&mut self, focused: Option<WindowId>, now: f64) {
        if self.current.map(|(id, _)| id) == focused {
            return;
        }
        if let Some((id, since)) = self.current.take()
            && now - since >= GLANCE
        {
            self.use_now(id);
        }
        self.current = focused.map(|id| (id, now));
    }

    /// Puts all windows in order. `others` are those that nobody may have used yet, and come
    /// last.
    fn order(&mut self, all: &[WindowId]) -> Vec<WindowId> {
        if let Some((id, _)) = self.current {
            self.use_now(id);
        }
        self.used.retain(|id| all.contains(id));
        let unused = all.iter().rev().filter(|id| !self.used.contains(id));
        self.used.iter().chain(unused).copied().collect()
    }

    /// Lets the list come and go by `dt` seconds and returns whether that goes on.
    pub fn animate(&mut self, dt: f64, now: f64) -> bool {
        let is_late = |choice: &Choice| now - choice.since >= DELAY;
        let is_wanted = self.choice.as_ref().is_some_and(is_late);
        // Until it is late enough, somebody has to look again.
        self.list.animate(is_wanted, dt) || self.is_open() != is_wanted
    }
}

impl Aura {
    /// Goes on to the window used before, or the other way round.
    pub fn switch_window(&mut self, back: bool) {
        if self.switcher.is_open() {
            return self.turn(if back { Turn::Back } else { Turn::Next });
        }
        let is_open = |id: &WindowId| self.apps[id].window.is_some();
        let all: Vec<_> = self.apps.keys().copied().filter(is_open).collect();
        let focused = self.shell.focused();
        self.switcher.follow(focused, self.now());
        let windows = self.switcher.order(&all);
        if windows.is_empty() {
            return;
        }
        // The first one is where the user is already, unless nothing has the focus.
        let chosen = match (back, focused) {
            (true, _) => windows.len() - 1,
            (false, Some(_)) => 1 % windows.len(),
            (false, None) => 0,
        };
        let held = Held::of(&self.keyboard.modifier_state());
        self.switcher.choice = Some(Choice {
            windows,
            chosen,
            since: self.now(),
            held,
        });
        if !held.is_any() {
            return self.turn(Turn::Choose);
        }
        self.show_list();
        // Or a program would hear that alt went down and up, and open its menu.
        self.update_keyboard_focus();
    }

    pub fn turn(&mut self, turn: Turn) {
        let Some(choice) = &mut self.switcher.choice else {
            return;
        };
        self.needs_redraw = true;
        let count = choice.windows.len();
        match turn {
            Turn::Next => choice.chosen = (choice.chosen + 1) % count,
            Turn::Back => choice.chosen = (choice.chosen + count - 1) % count,
            Turn::Leave => {
                self.switcher.choice = None;
                return;
            }
            Turn::Choose => {
                let id = choice.windows[choice.chosen];
                self.switcher.choice = None;
                self.pick(id);
                self.switcher.follow(self.shell.focused(), self.now());
                self.switcher.use_now(id);
                return;
            }
        }
        self.show_list();
    }

    /// Runs after every key. The choice is made as soon as the modifiers come up.
    pub fn check_choice(&mut self) {
        let now = Held::of(&self.keyboard.modifier_state());
        if (self.switcher.choice.as_ref()).is_some_and(|choice| !choice.held.is_still(now)) {
            self.turn(Turn::Choose);
        }
    }

    /// Runs after every batch of events.
    pub fn check_switcher(&mut self) {
        self.switcher.follow(self.shell.focused(), self.now());
        let is_locked = self.lock.is_some();
        let Some(choice) = &mut self.switcher.choice else {
            return;
        };
        let before = choice.windows.len();
        let chosen = choice.windows[choice.chosen];
        (choice.windows).retain(|id| self.apps.get(id).is_some_and(|app| app.window.is_some()));
        if is_locked || choice.windows.is_empty() {
            return self.turn(Turn::Leave);
        }
        if choice.windows.len() != before {
            let index = choice.windows.iter().position(|id| *id == chosen);
            choice.chosen = index.unwrap_or(choice.chosen.min(choice.windows.len() - 1));
            self.show_list();
        }
    }

    fn show_list(&mut self) {
        let Some(choice) = &self.switcher.choice else {
            return;
        };
        let row = |id: &WindowId| {
            let toplevel = self.apps.get(id).and_then(|app| app.toplevel());
            let [app_id, title] = toplevel.map(names).unwrap_or_default();
            let window = self.shell.window(*id);
            let place = match window.filter(|_| !self.shell.is_stowed(*id)) {
                Some(window) => (window.cell().workspace + 1).to_string(),
                None => "scratchpad".into(),
            };
            Row {
                aside: match app_id.as_str() {
                    "" => place,
                    name => format!("{name} · {place}"),
                },
                title: if title.is_empty() { app_id } else { title },
            }
        };
        let rows = choice.windows.iter().map(row).collect();
        let chosen = choice.chosen;
        self.switcher.list.show(rows, chosen);
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::geom::Rect;
    use crate::shell::{CellId, Shell};

    fn windows<const N: usize>() -> [WindowId; N] {
        let mut shell = Shell::new(&Config::default());
        shell.add_screen("one".into(), Rect::new(0.0, 0.0, 1600.0, 900.0));
        std::array::from_fn(|_| shell.open(CellId::middle_of(0), None))
    }

    #[test]
    fn the_last_used_window_comes_first() {
        let all @ [a, b, c, d] = windows();
        let mut switcher = Switcher::default();
        switcher.follow(Some(a), 0.0);
        switcher.follow(Some(b), 5.0);
        // On the way past it.
        switcher.follow(Some(c), 10.0);
        switcher.follow(Some(a), 10.2);
        // Nobody has used d yet either, but it is newer.
        assert_eq!(switcher.order(&all), [a, b, d, c]);
        // Asking twice at once goes back to where one was.
        switcher.follow(Some(b), 10.3);
        switcher.use_now(b);
        assert_eq!(switcher.order(&all), [b, a, d, c]);
        // One of them is gone, and nothing has the focus.
        switcher.follow(None, 20.0);
        assert_eq!(switcher.order(&[a, c, d]), [a, d, c]);
    }

    #[test]
    fn the_choice_is_made_when_the_modifiers_come_up() {
        let alt = ModifiersState {
            alt: true,
            ..Default::default()
        };
        let held = Held::of(&alt);
        let shifted = ModifiersState { shift: true, ..alt };
        assert!(held.is_any() && held.is_still(Held::of(&shifted)));
        assert!(!held.is_still(Held::of(&ModifiersState::default())));
        assert!(!Held::of(&ModifiersState::default()).is_any());
    }
}
