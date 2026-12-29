//! What all the keys do, on one page. It is made from the configuration, so it is right
//! whatever somebody has changed there.

use crate::config::{Action, Binds, Combination, Config, FullscreenKind, Modifier, Trigger, Zoom};
use crate::input::{BUTTON_LEFT, BUTTON_RIGHT};
use crate::layout::Side;
use crate::layouts::LayoutChoice;
use crate::render::{Entry, Page};
use crate::state::Aura;

#[derive(Default)]
pub struct Guide {
    is_open: bool,
    pub page: Page,
}

impl Guide {
    pub fn is_open(&self) -> bool {
        self.is_open
    }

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

/// What the mouse does together with the modifier, unless something else is bound to that.
const MOUSE: [(&str, &str, Trigger); 3] = [
    (
        "left drag",
        "carry a window, drop it or throw it",
        Trigger::Button(BUTTON_LEFT),
    ),
    (
        "right drag",
        "resize a window",
        Trigger::Button(BUTTON_RIGHT),
    ),
    (
        "scroll",
        "go to another screen of the workspace",
        Trigger::Wheel(Side::Bottom),
    ),
];

fn entries(config: &Config, modifier: Modifier) -> Vec<Entry> {
    let binds = &config.binds;
    let is_free = |(.., trigger): &(_, _, Trigger)| !binds.is_taken(*trigger, modifier);
    let mouse = MOUSE.into_iter().filter(is_free);
    let mut entries = entries_of(binds, config, modifier);
    entries.extend(mouse.map(|(hand, purpose, _)| Entry {
        keys: format!("{modifier}+{hand}"),
        purpose: purpose.into(),
    }));
    entries
}

/// Keys that do the same share a line, and so do those that only differ in the direction or
/// the number.
pub fn entries_of(binds: &Binds, config: &Config, modifier: Modifier) -> Vec<Entry> {
    let mut lines: Vec<(u32, String, Vec<Combination>)> = Vec::new();
    for (keys, bound) in binds.all(modifier) {
        let (action, about) = (bound.purpose(), &bound.about);
        let Some((place, purpose)) = purpose(action, config.layout.fullscreen) else {
            continue;
        };
        // The keys of the keyboard that have pictures on them explain themselves.
        if matches!(action, Action::Spawn(_)) && keys.key.starts_with("xf86") && about.is_none() {
            continue;
        }
        let purpose = about.clone().unwrap_or(purpose);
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
        let rows = [(&DIGITS[..], "1 to 0"), (&ARROWS[..], "arrows")];
        let rows: Vec<_> = rows.into_iter().filter(|(row, _)| has(row)).collect();
        let is_alone = |key: &&&str| !rows.iter().any(|(row, _)| row.contains(*key));
        let alone = keys.iter().filter(is_alone).map(|key| spoken(key));
        // Some take more than one word.
        let (long, short): (Vec<_>, Vec<_>) = alone.partition(|key| key.contains(' '));
        let mut names = vec![short.join(" ")];
        names.retain(|name| !name.is_empty());
        names.extend(long);
        names.extend(rows.iter().map(|(_, name)| (*name).to_owned()));
        // Modifiers can do something by themselves.
        match names[..] {
            [] => format!("{} alone", held.trim_end_matches('+')),
            _ => format!("{held}{}", names.join(" or ")),
        }
    };
    let groups: Vec<_> = groups.into_iter().map(group).collect();
    groups.join(", ")
}

const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const ARROWS: [&str; 4] = ["left", "down", "up", "right"];

/// What is printed on a key, if XKB calls it something else, and what one does with a hand.
fn spoken(key: &str) -> String {
    let fingers = |rest: &str| {
        let (fingers, way) = rest.split_once('-').unwrap_or((rest, ""));
        (fingers.to_owned(), way.to_owned())
    };
    if let Some((fingers, way)) = key.strip_prefix("swipe-").map(fingers) {
        return format!("{fingers} fingers {way}");
    }
    if let Some((fingers, way)) = key.strip_prefix("pinch-").map(fingers) {
        return format!(
            "{fingers} fingers {}",
            if way == "in" { "together" } else { "apart" }
        );
    }
    let name = match key {
        "prior" => "page up",
        "next" => "page down",
        "slash" => "/",
        "comma" => ",",
        "period" => ".",
        "minus" => "-",
        "equal" => "=",
        "grave" => "`",
        "mouse-left" => "left click",
        "mouse-right" => "right click",
        "mouse-middle" => "middle click",
        "mouse-back" => "back button",
        "mouse-forward" => "forward button",
        "wheel-up" => "scroll up",
        "wheel-down" => "scroll down",
        "wheel-left" => "scroll left",
        "wheel-right" => "scroll right",
        key => key,
    };
    name.into()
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
        Action::GoTo { app_id, .. } => {
            let name = app_id.rsplit('.').next().unwrap_or(app_id);
            return Some((23, format!("go to {name}")));
        }
        Action::Stow => (24, "put the window into the scratchpad"),
        Action::ShowWindow(number) => return Some((25, format!("go to window {number}"))),
        Action::Spawn(command) => return Some((26, picture(command).unwrap_or(command).into())),
        Action::ShowKeys => (27, "show this page"),
        Action::Lock => (28, "lock the screen"),
        Action::ScreensOff => (29, "switch the screens off"),
        Action::TakeKeys => (30, "take the keys back from a program"),
        Action::ToggleTouchpad => (31, "switch the touchpad off or on"),
        Action::Zoom(Zoom::In) => (22, "look closer"),
        Action::Zoom(Zoom::Out) => (22, "look from further away"),
        Action::Zoom(Zoom::Off) => (22, "see everything as large as usual"),
        Action::SwitchLayout(LayoutChoice::Next) => (31, "use the next keyboard layout"),
        Action::SwitchLayout(LayoutChoice::Previous) => (31, "use the previous keyboard layout"),
        Action::SwitchLayout(LayoutChoice::Number(number)) => {
            return Some((31, format!("use keyboard layout {}", number + 1)));
        }
        Action::Mode(Some(name)) => return Some((32, format!("use the keys of \"{name}\""))),
        Action::Mode(None) => (32, "go back to the usual keys"),
        Action::Reload => (32, "read the configuration again"),
        Action::Quit => (33, "end aura"),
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
    fn a_mode_and_a_modifier_alone_are_on_the_page() {
        let own = "[binds]\n\"mod\" = \"launcher\"\n\"mod+d\" = \"none\"\n\
                   \"mod+x\" = \"mode size\"\n[mode.size.binds]\nh = \"resize left\"";
        let config: Config = toml::from_str(own).unwrap();
        let page = page(own, Modifier::Super);
        assert_eq!(keys(&page, "open a launcher"), Some("super alone"));
        assert_eq!(keys(&page, "use the keys of \"size\""), Some("super+x"));
        let own = entries_of(&config.mode["size"].binds, &config, Modifier::Super);
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].keys, "h");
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

    #[test]
    fn commands_are_called_what_the_user_calls_them() {
        let page = page(
            "[binds]\n\"mod+w\" = { action = \"spawn firefox --private\", about = \"browse\" }\n\
             \"mod+mouse-back\" = { action = \"spawn firefox --private\", about = \"browse\" }\n\
             XF86AudioPlay = { action = \"spawn mpc toggle\", about = \"play or pause\" }\n\
             \"mod+wheel-down\" = \"workspace next\"",
            Modifier::Super,
        );
        let keys = |purpose| keys(&page, purpose);
        assert_eq!(keys("browse"), Some("super+w or back button"));
        assert_eq!(keys("play or pause"), Some("xf86audioplay"));
        let next = keys("go to the next workspace in use");
        assert_eq!(next, Some("super+page down or scroll down"));
        // The wheel does something else now.
        assert_eq!(
            keys("go to another screen of the workspace"),
            Some("super+ctrl+arrows")
        );
        assert!(keys("resize a window").is_some());
    }

    #[test]
    fn what_fingers_do_is_put_into_words() {
        let page = page(
            "[binds]\n\"swipe-3-up\" = \"overview\"\n\"mod+pinch-4-in\" = \"close\"",
            Modifier::Super,
        );
        let overview = keys(&page, "see all nine screens of the workspace");
        assert_eq!(overview, Some("3 fingers up, super+o"));
        let close = keys(&page, "close the window");
        assert_eq!(close, Some("super+q or 4 fingers together"));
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
