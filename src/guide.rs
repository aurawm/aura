//! What all the keys do, on one page. It is made from the configuration, so it is right
//! whatever somebody has changed there.

use crate::config::{Action, Binds, Combination, Config, FullscreenKind, Modifier};
use crate::render::{Entry, Page};
use crate::state::Aura;

#[derive(Default)]
pub struct Guide {
    is_open: bool,
    pub page: Page,
}

impl Guide {
    pub fn toggle(&mut self) {
        self.is_open = !self.is_open;
    }

    /// Lets it come and go by `dt` seconds and returns whether it still does.
    pub fn animate(&mut self, dt: f64) -> bool {
        self.page.animate(self.is_open, dt)
    }

    /// What is on the page, if it is wanted.
    pub fn entries(&self, config: &Config, modifier: Modifier) -> Option<Vec<Entry>> {
        self.is_open.then(|| entries(config, modifier))
    }
}

impl Aura {
    /// Says whether it was open.
    pub fn close_guide(&mut self) -> bool {
        let was_open = std::mem::take(&mut self.guide.is_open);
        self.needs_redraw |= was_open;
        was_open
    }
}

/// What the mouse does together with the modifier. It cannot be configured.
const MOUSE: [(&str, &str); 3] = [
    ("left drag", "carry a window, drop it or throw it"),
    ("right drag", "resize a window"),
    ("scroll", "go to another screen of the workspace"),
];

fn entries(config: &Config, modifier: Modifier) -> Vec<Entry> {
    let mouse = MOUSE.map(|(hand, purpose)| Entry {
        keys: format!("{modifier}+{hand}"),
        purpose: purpose.into(),
    });
    let mut entries = from_keys(&config.binds, config.layout.fullscreen, modifier);
    entries.extend(mouse);
    entries
}

/// Keys that do the same share a line, and so do those that only differ in the direction or
/// the number.
fn from_keys(binds: &Binds, fullscreen: FullscreenKind, modifier: Modifier) -> Vec<Entry> {
    let mut lines: Vec<(u32, String, Vec<Combination>)> = Vec::new();
    for (keys, action) in binds.all(modifier) {
        let Some((place, purpose)) = purpose(action, fullscreen) else {
            continue;
        };
        // The keys of the keyboard that have pictures on them explain themselves.
        if matches!(action, Action::Spawn(_)) && keys.key.starts_with("xf86") {
            continue;
        }
        match lines.iter_mut().find(|(_, other, _)| *other == purpose) {
            Some((.., all)) => all.push(keys),
            None => lines.push((place, purpose, vec![keys])),
        }
    }
    lines.sort_by_key(|(place, ..)| *place);
    let entry = |(_, purpose, keys): (_, _, Vec<_>)| Entry {
        keys: together(&keys),
        purpose,
    };
    lines.into_iter().map(entry).collect()
}

/// Writes down several combinations. Modifiers that they share are only mentioned once.
fn together(all: &[Combination]) -> String {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for Combination { held, key } in all {
        match groups.iter_mut().find(|(other, _)| other == held) {
            Some((_, keys)) => keys.push(key),
            None => groups.push((held, vec![key])),
        }
    }
    let group = |(held, keys): (&str, Vec<&str>)| {
        let has = |wanted: &[&str]| wanted.iter().all(|key| keys.contains(key));
        let mut names = Vec::new();
        let mut covered: Vec<&str> = Vec::new();
        for (wanted, name) in [(&DIGITS[..], "1 to 0"), (&ARROWS[..], "arrows")] {
            if has(wanted) {
                names.push(name);
                covered.extend(wanted);
            }
        }
        let rest = keys.iter().filter(|key| !covered.contains(key));
        let rest: Vec<_> = rest.map(|key| spoken(key)).collect();
        if !rest.is_empty() {
            names.insert(0, "");
        }
        let names: Vec<_> = (names.iter())
            .map(|name| match *name {
                "" => rest.join(" "),
                name => name.to_owned(),
            })
            .collect();
        format!("{held}{}", names.join(" or "))
    };
    let groups: Vec<_> = groups.into_iter().map(group).collect();
    groups.join(", ")
}

const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const ARROWS: [&str; 4] = ["left", "down", "up", "right"];

/// What is printed on a key, if XKB calls it something else.
fn spoken(key: &str) -> &str {
    match key {
        "prior" => "page up",
        "next" => "page down",
        "slash" => "/",
        "comma" => ",",
        "period" => ".",
        "minus" => "-",
        "equal" => "=",
        "grave" => "`",
        key => key,
    }
}

/// Nobody can read the commands that take pictures of the screen.
fn picture(command: &str) -> Option<&'static str> {
    if !command.contains("grim ") {
        return None;
    }
    Some(
        match (command.contains("$AURA_WINDOW"), command.contains("slurp")) {
            (true, _) => "take a picture of the window",
            (_, true) => "take a picture of a part of the screen",
            _ => "take a picture of the screen",
        },
    )
}

/// What a key is there for, and where on the page that belongs.
fn purpose(action: &Action, fullscreen: FullscreenKind) -> Option<(u32, String)> {
    let (place, purpose) = match action {
        Action::Terminal => (0, "open a terminal"),
        Action::Launcher => (1, "open a launcher"),
        Action::Close => (2, "close the window"),
        Action::Focus(_) => (3, "go to the window on that side"),
        Action::Move(_) => (4, "move the window to that side"),
        Action::Resize(_) => (5, "move the edge of the window, while held"),
        Action::ToggleSplit => (6, "put two tiles above or beside each other"),
        Action::ToggleFloating => (7, "let the window float, or make it a tile"),
        Action::ToggleSticky => (7, "keep the window in view everywhere, or not"),
        Action::ToggleFullscreen(kind) => match kind.unwrap_or(fullscreen) {
            FullscreenKind::Pseudo => (8, "fill the screen, except for bars"),
            FullscreenKind::Real => (9, "give the window the whole screen"),
        },
        Action::Join(_) => (10, "make it a tab of the window on that side"),
        Action::NextTab => (11, "show the next tab"),
        Action::PreviousTab => (12, "show the previous tab"),
        Action::SwitchWindow { back: false } => (13, "go back to the last window, or choose one"),
        Action::SwitchWindow { back: true } => (14, "the same, but from the end of the list"),
        Action::ShowUrgent => (15, "go to the window that wants attention"),
        Action::Workspace(_) => (16, "show a workspace"),
        Action::SendTo(_) => (17, "send the window to a workspace"),
        Action::WorkspaceBeside { back: false } => (18, "go to the next workspace in use"),
        Action::WorkspaceBeside { back: true } => (19, "go to the previous workspace in use"),
        Action::LastWorkspace => (20, "go back to the last workspace"),
        Action::MoveWorkspace(_) => (20, "take the workspace to the monitor on that side"),
        Action::Look(_) => (21, "go to another screen of the workspace"),
        Action::Overview => (22, "see all nine screens of the workspace"),
        Action::Scratchpad => (23, "bring the scratchpad, or put it away"),
        Action::Summon { app_id, .. } => {
            let name = app_id.rsplit('.').next().unwrap_or(app_id);
            return Some((23, format!("bring {name}, or put it away")));
        }
        Action::Stow => (24, "put the window into the scratchpad"),
        Action::ShowWindow(number) => return Some((25, format!("go to window {number}"))),
        Action::Spawn(command) => return Some((26, picture(command).unwrap_or(command).into())),
        Action::ShowKeys => (27, "show this page"),
        Action::Lock => (28, "lock the screen"),
        Action::ScreensOff => (29, "switch the screens off"),
        Action::TakeKeys => (30, "take the keys back from a program"),
        Action::Reload => (31, "read the configuration again"),
        Action::Quit => (32, "end aura"),
        Action::None => return None,
    };
    Some((place, purpose.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(own: &str, modifier: Modifier) -> Vec<(String, String)> {
        let config: Config = toml::from_str(own).unwrap();
        let entries = entries(&config, modifier).into_iter();
        entries.map(|entry| (entry.purpose, entry.keys)).collect()
    }

    fn keys<'a>(page: &'a [(String, String)], purpose: &str) -> Option<&'a str> {
        let entry = page.iter().find(|(other, _)| other == purpose)?;
        Some(&entry.1)
    }

    #[test]
    fn keys_that_belong_together_share_a_line() {
        let page = page("", Modifier::Super);
        let keys = |purpose| keys(&page, purpose).unwrap();
        assert_eq!(keys("open a terminal"), "super+return");
        assert_eq!(
            keys("go to the window on that side"),
            "super+h j k l or arrows"
        );
        assert_eq!(keys("show a workspace"), "super+1 to 0");
        assert_eq!(keys("show this page"), "super+shift+/");
        assert_eq!(keys("resize a window"), "super+right drag");
        assert_eq!(keys("go to the next workspace in use"), "super+page down");
        assert_eq!(keys("take a picture of the screen"), "print");
        assert_eq!(keys("take a picture of the window"), "super+print");
        // Nobody has to be told what the key with the loudspeaker does.
        assert!(!page.iter().any(|(purpose, _)| purpose.contains("wpctl")));
    }

    #[test]
    fn the_page_shows_what_the_configuration_says() {
        let page = page(
            "[layout]\nfullscreen = \"real\"\n[binds]\n\"mod+return\" = \"none\"\n\
             \"mod+t\" = \"terminal\"\n\"ctrl+alt+t\" = \"terminal\"\n\"mod+w\" = \"spawn firefox\"",
            Modifier::Super,
        );
        let keys = |purpose| keys(&page, purpose);
        assert_eq!(keys("open a terminal"), Some("ctrl+alt+t, super+t"));
        assert_eq!(keys("firefox"), Some("super+w"));
        let whole = keys("give the window the whole screen");
        assert_eq!(whole, Some("super+f, super+shift+f"));
        assert_eq!(keys("fill the screen, except for bars"), None);
    }

    /// In a window of another desktop alt is the modifier, and alt+tab chooses windows.
    #[test]
    fn a_key_only_has_the_purpose_that_it_really_has() {
        let page = page("", Modifier::Alt);
        let choose = keys(&page, "go back to the last window, or choose one");
        assert_eq!(choose, Some("alt+tab"));
        assert_eq!(keys(&page, "show the next tab"), None);
    }
}
