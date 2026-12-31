//! The configuration file.
//!
//! `resources/config.toml` documents every option and is the only place the
//! default key bindings are written down. All other defaults live next to the
//! fields they belong to; a test keeps the file and the code in agreement.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Error, Result, bail, ensure};
use serde::de::IntoDeserializer;
use serde::{Deserialize, Deserializer, de};
use smithay::input::keyboard::{Keysym, ModifiersState, keysyms, xkb};
use smithay::utils::Transform;

use crate::include::{self, In};
use crate::layout::Side;
use crate::layouts::LayoutChoice;
use crate::physics;
use crate::rules::{self, Rule};

pub const DEFAULT_CONFIG: &str = include_str!("../resources/config.toml");

pub const WORKSPACES: usize = 10;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    /// Other files that this one builds on.
    pub include: Vec<String>,
    pub modifier: Modifier,
    pub nested_modifier: Modifier,
    pub terminal: String,
    pub launcher: String,
    pub locker: String,
    pub idle: Idle,
    pub autostart: Vec<String>,
    pub environment: Environment,
    pub layout: Layout,
    pub switcher: Switcher,
    pub theme: Theme,
    pub cursor: Cursor,
    pub sound: Sound,
    pub input: Input,
    /// Screens by name.
    pub output: BTreeMap<String, Output>,
    #[serde(deserialize_with = "rules::deserialize")]
    pub rule: Vec<Rule>,
    pub physics: physics::Params,
    pub binds: Binds,
    /// Other keys for a while, by name.
    pub mode: BTreeMap<String, KeyMode>,
}

/// Keys that count instead of the usual ones for as long as it is on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct KeyMode {
    /// Whether it ends with the first key.
    pub once: bool,
    /// Whether programs get the keys that nothing is bound to in it.
    pub pass_keys: bool,
    #[serde(deserialize_with = "Binds::alone")]
    pub binds: Binds,
}

impl Default for KeyMode {
    fn default() -> Self {
        Self {
            once: false,
            pass_keys: false,
            binds: Binds(BTreeMap::new()),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            include: Vec::new(),
            modifier: Modifier::Super,
            nested_modifier: Modifier::Alt,
            terminal: String::new(),
            launcher: String::new(),
            locker: String::new(),
            idle: Idle::default(),
            autostart: Vec::new(),
            environment: Environment::default(),
            layout: Layout::default(),
            switcher: Switcher::default(),
            theme: Theme::default(),
            cursor: Cursor::default(),
            sound: Sound::default(),
            input: Input::default(),
            output: BTreeMap::new(),
            rule: Vec::new(),
            physics: physics::Params::default(),
            binds: Binds::default(),
            mode: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Idle {
    /// In seconds, 0 for never.
    pub lock_after: u32,
    /// The same.
    pub screens_off_after: u32,
    pub lock_before_sleep: bool,
}

impl Default for Idle {
    fn default() -> Self {
        Self {
            lock_after: 0,
            screens_off_after: 0,
            lock_before_sleep: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Layout {
    pub gap: u16,
    pub margin: u16,
    /// Whether the other tiles show where a carried one would land.
    pub drop_preview: bool,
    pub fullscreen: FullscreenKind,
}

/// What fullscreen means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FullscreenKind {
    /// A window is as large as if it was the only tile. Its border, the margin and
    /// bars stay.
    Pseudo,
    /// A window has the whole screen to itself.
    Real,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            gap: 10,
            margin: 10,
            drop_preview: false,
            fullscreen: FullscreenKind::Pseudo,
        }
    }
}

/// The list of windows to choose from.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Switcher {
    /// Whether it has a live picture of each window, and not only the titles.
    pub previews: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Theme {
    pub background: Color,
    /// A file, or empty for none.
    pub wallpaper: String,
    pub wallpaper_mode: WallpaperMode,
    pub border_width: u16,
    pub corner_radius: u16,
    pub border_focused: [Color; 2],
    pub border_unfocused: [Color; 2],
    pub border_impact: Color,
    pub shadow: Color,
    pub shadow_size: u16,
    /// How strongly the border shines on what is around the window, from 0 to 1.
    pub glow: f64,
    /// How far what is behind a window gets smeared, in px, where one can see through it.
    pub blur: u16,
    /// Whether that goes for bars, launchers, notifications and menus as well.
    pub frosted_panels: bool,
    /// Opacity of what is in a window, from 0 to 1.
    pub focused_opacity: f64,
    pub unfocused_opacity: f64,
    pub carried_opacity: f64,
    /// How much darker a window without the focus is, from 0 to 1.
    pub unfocused_dim: f64,
    /// How strongly a tilted window reflects the light, from 0 to 1.
    pub glare: f64,
    pub tab_height: u16,
    pub tab: Color,
    pub text: Color,
    pub font: String,
    /// Of icons, by the name of its directory, or empty for the one that GTK programs have.
    pub icon_theme: String,
    /// What is around a message from aura.
    pub alert: Color,
    /// What is around something that a program keeps taking pictures of.
    pub shared: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Color::rgb(0x14, 0x15, 0x1f),
            wallpaper: String::new(),
            wallpaper_mode: WallpaperMode::Fill,
            border_width: 2,
            corner_radius: 12,
            border_focused: [Color::rgb(0x7d, 0xcf, 0xff), Color::rgb(0xbb, 0x9a, 0xf7)],
            border_unfocused: [Color::rgb(0x2f, 0x33, 0x48); 2],
            border_impact: Color::rgba(0xff, 0xff, 0xff, 0xe0),
            shadow: Color::rgba(0, 0, 0, 0x99),
            shadow_size: 28,
            glow: 0.6,
            blur: 24,
            frosted_panels: true,
            focused_opacity: 1.0,
            unfocused_opacity: 0.75,
            carried_opacity: 0.93,
            unfocused_dim: 0.1,
            glare: 0.3,
            tab_height: 26,
            tab: Color::rgb(0x2f, 0x33, 0x48),
            text: Color::rgb(0xc0, 0xca, 0xf5),
            font: "sans 10".into(),
            icon_theme: String::new(),
            alert: Color::rgb(0xf7, 0x76, 0x8e),
            shared: Color::rgb(0xe0, 0xaf, 0x68),
        }
    }
}

/// What happens to a wallpaper that does not have the size of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WallpaperMode {
    /// It covers the screen, and what is too much gets cut off.
    Fill,
    /// All of it can be seen.
    Fit,
    /// It keeps its size.
    Center,
    /// It keeps its size and repeats.
    Tile,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Cursor {
    pub theme: String,
    pub size: u8,
    pub hide_while_typing: bool,
    /// Seconds. 0 for never.
    pub hide_after: u32,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            theme: String::new(),
            size: 0,
            hide_while_typing: true,
            hide_after: 0,
        }
    }
}

/// What it sounds like when a window hits something.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Sound {
    /// From 0 to 1.
    pub volume: f64,
    /// The deepest tone of a window that fills the screen, in Hz.
    pub pitch: f64,
    /// How long it rings, in seconds.
    pub length: f64,
    /// From 0 to 1.
    pub hardness: f64,
    /// Whether programs can ring.
    pub bell: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: 0.5,
            pitch: 90.0,
            length: 0.3,
            hardness: 0.4,
            bell: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Input {
    pub focus_follows_mouse: bool,
    pub cursor_follows_focus: bool,
    pub middle_click_paste: bool,
    pub keyboard: Keyboard,
    pub mouse: Mouse,
    pub touchpad: Touchpad,
    pub touchscreen: Touchscreen,
    pub tablet: Tablet,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            focus_follows_mouse: true,
            cursor_follows_focus: true,
            middle_click_paste: true,
            keyboard: Keyboard::default(),
            mouse: Mouse::default(),
            touchpad: Touchpad::default(),
            touchscreen: Touchscreen::default(),
            tablet: Tablet::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Touchscreen {
    pub off: bool,
    /// The screen it lies on, or empty for the one that is part of the computer.
    pub output: String,
}

/// One that is drawn on with a pen.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Tablet {
    pub off: bool,
    /// The screen it stands for, or empty for the one with the focus.
    pub output: String,
    /// Whether circles stay circles if it has another shape than the screen.
    pub keep_ratio: bool,
    pub left_handed: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub model: String,
    pub options: String,
    /// Whether every window keeps the layout that was used in it.
    pub layout_per_window: bool,
    pub num_lock: bool,
    pub repeat_rate: u16,
    pub repeat_delay: u16,
}

impl Default for Keyboard {
    fn default() -> Self {
        Self {
            layout: String::new(),
            variant: String::new(),
            model: String::new(),
            options: String::new(),
            layout_per_window: false,
            num_lock: false,
            repeat_rate: 30,
            repeat_delay: 300,
        }
    }
}

/// Where systemd keeps the keyboard layout of the whole system.
const SYSTEM_KEYBOARD: &str = "/etc/vconsole.conf";

impl Keyboard {
    /// Without a layout this is the one the system is set to.
    pub fn or_system(&self) -> Self {
        let own = self.or_environment(|name| std::env::var(name).ok());
        own.or(&std::fs::read_to_string(SYSTEM_KEYBOARD).unwrap_or_default())
    }

    /// XKB would look at these by itself, but not in a program that may do more than others,
    /// as aura may if it goes before them.
    fn or_environment(&self, get: impl Fn(&str) -> Option<String>) -> Self {
        let mut keyboard = self.clone();
        let or = |setting: &mut String, name| {
            if setting.is_empty() {
                *setting = get(name).unwrap_or_default();
            }
        };
        or(&mut keyboard.layout, "XKB_DEFAULT_LAYOUT");
        // It only makes sense with its layout.
        if self.layout.is_empty() && !keyboard.layout.is_empty() {
            or(&mut keyboard.variant, "XKB_DEFAULT_VARIANT");
        }
        or(&mut keyboard.model, "XKB_DEFAULT_MODEL");
        or(&mut keyboard.options, "XKB_DEFAULT_OPTIONS");
        keyboard
    }

    fn or(&self, system: &str) -> Self {
        let mut keyboard = self.clone();
        // The rest of the system's settings only makes sense with its layout.
        if !self.layout.is_empty() {
            return keyboard;
        }
        for (name, value) in system.lines().filter_map(|line| line.split_once('=')) {
            let setting = match name.trim() {
                "XKBLAYOUT" => &mut keyboard.layout,
                "XKBVARIANT" => &mut keyboard.variant,
                "XKBMODEL" => &mut keyboard.model,
                "XKBOPTIONS" => &mut keyboard.options,
                _ => continue,
            };
            if setting.is_empty() {
                *setting = value.trim().trim_matches(['"', '\'']).into();
            }
        }
        keyboard
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Mouse {
    pub speed: f64,
    pub acceleration: bool,
    pub natural_scroll: bool,
    pub scroll_speed: f64,
    pub left_handed: bool,
    pub middle_emulation: bool,
    /// While it is held, moving the mouse scrolls.
    #[serde(deserialize_with = "unless_empty")]
    pub scroll_button: Option<MouseButton>,
}

impl Default for Mouse {
    fn default() -> Self {
        Self {
            speed: 0.0,
            acceleration: true,
            natural_scroll: false,
            scroll_speed: 1.0,
            left_handed: false,
            middle_emulation: false,
            scroll_button: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Touchpad {
    pub off: bool,
    pub off_with_mouse: bool,
    pub speed: f64,
    pub acceleration: bool,
    pub natural_scroll: bool,
    pub scroll_speed: f64,
    /// Without one, it is up to the touchpad.
    #[serde(deserialize_with = "unless_empty")]
    pub scroll: Option<Scroll>,
    pub tap: bool,
    pub tap_buttons: TapButtons,
    pub tap_and_drag: bool,
    pub drag_lock: bool,
    /// Without one, it is up to the touchpad.
    #[serde(deserialize_with = "unless_empty")]
    pub click: Option<Click>,
    pub left_handed: bool,
    pub middle_emulation: bool,
    pub disable_while_typing: bool,
    /// How many fingers carry a window. 0 for never.
    #[serde(deserialize_with = "fingers")]
    pub carry_fingers: u32,
    /// How many fingers go to other workspaces and to the overview. 0 for never.
    #[serde(deserialize_with = "fingers")]
    pub workspace_fingers: u32,
}

impl Default for Touchpad {
    fn default() -> Self {
        Self {
            off: false,
            off_with_mouse: false,
            speed: 0.0,
            acceleration: true,
            natural_scroll: true,
            scroll_speed: 1.0,
            scroll: None,
            tap: true,
            tap_buttons: TapButtons::LeftRightMiddle,
            tap_and_drag: true,
            drag_lock: false,
            click: None,
            left_handed: false,
            middle_emulation: false,
            disable_while_typing: true,
            carry_fingers: 3,
            workspace_fingers: 4,
        }
    }
}

/// How one scrolls on a touchpad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scroll {
    TwoFingers,
    Edge,
    None,
}

/// Which buttons tapping with one, two and three fingers is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TapButtons {
    LeftRightMiddle,
    LeftMiddleRight,
}

/// What decides which button it is if the whole touchpad is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Click {
    /// The place where it is pressed.
    Areas,
    /// The number of fingers on it.
    Fingers,
}

/// As the kernel counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseButton(pub u32);

impl FromStr for MouseButton {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let button = BUTTONS.iter().find(|(name, _)| *name == s);
        button.map(|(_, code)| Self(*code)).with_context(|| {
            let names = BUTTONS.map(|(name, _)| name).join(", ");
            format!("\"{s}\" is not one of {names}")
        })
    }
}

/// Text that says nothing leaves something open.
fn unless_empty<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let text = String::deserialize(deserializer)?;
    let has_said = !text.is_empty();
    has_said
        .then(|| T::deserialize(text.into_deserializer()))
        .transpose()
}

/// Fewer than three move the cursor and scroll.
fn fingers<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    match u32::deserialize(deserializer)? {
        number @ (0 | 3 | 4) => Ok(number),
        number => Err(de::Error::custom(format!(
            "it takes 3 or 4 fingers, or 0 for never, but not {number}"
        ))),
    }
}

/// What programs find in their environment, besides what aura has in its own. `None` is for
/// what should not be there.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Environment(pub BTreeMap<String, Option<String>>);

impl<'de> Deserialize<'de> for Environment {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged, expecting = "expected a text, a number, or false")]
        enum Value {
            Text(String),
            Number(i64),
            Is(bool),
        }
        let table = BTreeMap::<String, Value>::deserialize(deserializer)?;
        let read = |(name, value): (String, Value)| {
            let value = match value {
                Value::Text(text) => Some(text),
                Value::Number(number) => Some(number.to_string()),
                Value::Is(false) => None,
                Value::Is(true) => return Err(format!("{name} needs a text, such as \"1\"")),
            };
            let is_text = !(value.as_ref()).is_some_and(|text| text.contains('\0'));
            match name.is_empty() || name.contains(['=', '\0']) || !is_text {
                true => Err(format!("\"{name}\" cannot be in the environment")),
                false => Ok((name, value)),
            }
        };
        let table: Result<_, _> = table.into_iter().map(read).collect();
        table.map(Self).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Output {
    pub off: bool,
    pub mode: Option<Mode>,
    pub scale: Option<f64>,
    pub position: Option<[i32; 2]>,
    pub transform: Option<Turn>,
    /// Instead of the one in the theme.
    pub wallpaper: Option<String>,
    /// Those that belong there, counted from zero.
    #[serde(deserialize_with = "crate::rules::workspaces")]
    pub workspaces: Vec<usize>,
}

/// How much larger than 1:1 everything on a screen can be.
pub const SCALES: RangeInclusive<f64> = 0.5..=8.0;

/// How a picture is turned, against the clock, and whether it is seen in a mirror first.
/// These are the names that other compositors and programs use as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn(pub Transform);

const TURNS: [(&str, Transform); 8] = [
    ("normal", Transform::Normal),
    ("90", Transform::_90),
    ("180", Transform::_180),
    ("270", Transform::_270),
    ("flipped", Transform::Flipped),
    ("flipped-90", Transform::Flipped90),
    ("flipped-180", Transform::Flipped180),
    ("flipped-270", Transform::Flipped270),
];

impl FromStr for Turn {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let turn = TURNS.iter().find(|(name, _)| *name == s);
        turn.map(|(_, transform)| Self(*transform))
            .with_context(|| {
                format!(
                    "\"{s}\" is not one of {}",
                    TURNS.map(|(name, _)| name).join(", ")
                )
            })
    }
}

/// What a screen can be asked to show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
    pub size: (u16, u16),
    /// In Hz.
    pub refresh: Option<f64>,
}

impl FromStr for Mode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let parse = || {
            let (size, refresh) = match s.split_once('@') {
                Some((size, refresh)) => (size, Some(refresh.parse().ok()?)),
                None => (s, None),
            };
            let (width, height) = size.split_once('x')?;
            let size = (width.parse().ok()?, height.parse().ok()?);
            Some(Self { size, refresh })
        };
        parse().with_context(|| format!("\"{s}\" is not a mode like \"1920x1080@60\""))
    }
}

/// A colour with premultiplied alpha, as the renderer wants it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color(pub [f32; 4]);

impl Color {
    const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 0xff)
    }

    const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        let a = a as f32 / 255.0;
        Self([
            r as f32 / 255.0 * a,
            g as f32 / 255.0 * a,
            b as f32 / 255.0 * a,
            a,
        ])
    }

    /// Red, green and blue as they show in front of nothing.
    pub fn on_black(self) -> [u8; 3] {
        [0, 1, 2].map(|i| (self.0[i] * 255.0).round() as u8)
    }
}

impl FromStr for Color {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let digits = s.strip_prefix('#').unwrap_or(s);
        let value = u32::from_str_radix(digits, 16).ok();
        let [a, b, c, d] = match (digits.len(), value) {
            (6, Some(value)) => ((value << 8) | 0xff).to_be_bytes(),
            (8, Some(value)) => value.to_be_bytes(),
            _ => bail!("\"{s}\" is not a colour like \"#7dcfff\" or \"#00000080\""),
        };
        Ok(Self::rgba(a, b, c, d))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    Super,
    Alt,
    Ctrl,
    Shift,
}

impl Modifier {
    pub fn is_pressed(self, state: &ModifiersState) -> bool {
        match self {
            Modifier::Super => state.logo,
            Modifier::Alt => state.alt,
            Modifier::Ctrl => state.ctrl,
            Modifier::Shift => state.shift,
        }
    }
}

impl fmt::Display for Modifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Super => "super",
            Self::Alt => "alt",
            Self::Ctrl => "ctrl",
            Self::Shift => "shift",
        })
    }
}

impl FromStr for Modifier {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "super" => Self::Super,
            "alt" => Self::Alt,
            "ctrl" => Self::Ctrl,
            "shift" => Self::Shift,
            _ => bail!("\"{s}\" is not one of super, alt, ctrl, shift"),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Terminal,
    Launcher,
    Lock,
    Spawn(String),
    Close,
    ToggleFloating,
    /// Has the focused window stay in view, or not any more.
    ToggleSticky,
    /// As configured, unless it says which kind.
    ToggleFullscreen(Option<FullscreenKind>),
    ToggleSplit,
    NextTab,
    PreviousTab,
    Focus(Side),
    Move(Side),
    Join(Side),
    Resize(Side),
    /// Workspaces are counted from zero internally.
    Workspace(usize),
    /// The next one that is in use, or the previous one.
    WorkspaceBeside {
        back: bool,
    },
    /// The one that was used before this one.
    LastWorkspace,
    /// Takes the one that is shown to the monitor on that side.
    MoveWorkspace(Side),
    SendTo(usize),
    /// Brings the windows of the scratchpad, or puts them away.
    Scratchpad,
    /// The same for the one window that has this app id. The command is for when there is
    /// none.
    Summon {
        app_id: String,
        command: Option<String>,
    },
    /// Sends the focused window there.
    Stow,
    /// Goes to a window of the program with this app id, wherever that is. The command is
    /// for when there is none.
    GoTo {
        app_id: String,
        command: Option<String>,
    },
    /// Shows the next cell of the workspace on that side.
    Look(Side),
    Overview,
    /// Goes to the window that was used before this one, and on from there while the
    /// modifiers of the key are held. Or the other way round.
    SwitchWindow {
        back: bool,
    },
    /// By the number that programs hear.
    ShowWindow(u32),
    /// Goes to the window that has asked for attention.
    ShowUrgent,
    /// Shows what all the keys do.
    ShowKeys,
    /// Takes the keys from a program that has asked for all of them, or gives them back.
    TakeKeys,
    ToggleTouchpad,
    /// Shows everything larger or smaller, or as usual.
    Zoom(Zoom),
    /// Uses another one of the keyboard layouts.
    SwitchLayout(LayoutChoice),
    ScreensOff,
    /// Uses the keys of the mode that has this name, or the usual ones again.
    Mode(Option<String>),
    Reload,
    Quit,
    None,
}

impl Action {
    /// Whether it is about windows or where they are. Whoever does that has finished typing
    /// into a panel, but not whoever makes it louder or takes another keyboard layout.
    pub fn is_about_windows(&self) -> bool {
        match self {
            Self::Terminal
            | Self::Launcher
            | Self::Lock
            | Self::Spawn(_)
            | Self::ShowKeys
            | Self::TakeKeys
            | Self::ToggleTouchpad
            | Self::Zoom(_)
            | Self::SwitchLayout(_)
            | Self::ScreensOff
            | Self::Mode(_)
            | Self::Reload
            | Self::Quit
            | Self::None => false,
            Self::Close
            | Self::ToggleFloating
            | Self::ToggleSticky
            | Self::ToggleFullscreen(_)
            | Self::ToggleSplit
            | Self::NextTab
            | Self::PreviousTab
            | Self::Focus(_)
            | Self::Move(_)
            | Self::Join(_)
            | Self::Resize(_)
            | Self::Workspace(_)
            | Self::WorkspaceBeside { .. }
            | Self::LastWorkspace
            | Self::MoveWorkspace(_)
            | Self::SendTo(_)
            | Self::Scratchpad
            | Self::Summon { .. }
            | Self::Stow
            | Self::GoTo { .. }
            | Self::Look(_)
            | Self::Overview
            | Self::SwitchWindow { .. }
            | Self::ShowWindow(_)
            | Self::ShowUrgent => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    Off,
}

impl FromStr for Action {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let (name, argument) = match s.trim().split_once(char::is_whitespace) {
            Some((name, argument)) => (name, Some(argument.trim())),
            None => (s.trim(), None),
        };
        let side = || {
            Ok(match argument {
                Some("left") => Side::Left,
                Some("right") => Side::Right,
                Some("up") => Side::Top,
                Some("down") => Side::Bottom,
                _ => bail!("\"{name}\" needs a side: left, right, up or down"),
            })
        };
        let workspace = || match argument.and_then(|a| a.parse::<usize>().ok()) {
            Some(number @ 1..=WORKSPACES) => Ok(number - 1),
            _ => bail!("\"{name}\" needs a workspace number from 1 to {WORKSPACES}"),
        };
        let fullscreen = || {
            Ok(match argument {
                None => None,
                Some("pseudo") => Some(FullscreenKind::Pseudo),
                Some("real") => Some(FullscreenKind::Real),
                Some(other) => bail!("\"{name}\" is either pseudo or real, not \"{other}\""),
            })
        };
        let action = match name {
            "spawn" => match argument {
                Some(command) => return Ok(Self::Spawn(command.to_owned())),
                None => bail!("\"spawn\" needs a command"),
            },
            "focus" => return Ok(Self::Focus(side()?)),
            "move" => return Ok(Self::Move(side()?)),
            "join" => return Ok(Self::Join(side()?)),
            "resize" => return Ok(Self::Resize(side()?)),
            "look" => return Ok(Self::Look(side()?)),
            "zoom" => {
                return Ok(Self::Zoom(match argument {
                    Some("in") => Zoom::In,
                    Some("out") => Zoom::Out,
                    Some("off") => Zoom::Off,
                    _ => bail!("\"zoom\" is either in, out or off"),
                }));
            }
            "mode" => {
                return Ok(Self::Mode(match argument {
                    Some("off") => None,
                    Some(name) => Some(name.to_owned()),
                    None => bail!("\"mode\" needs the name of one, or off"),
                }));
            }
            "layout" => {
                return Ok(Self::SwitchLayout(match argument {
                    Some("next") => LayoutChoice::Next,
                    Some("previous") => LayoutChoice::Previous,
                    _ => match argument.and_then(|a| a.parse::<u32>().ok()) {
                        Some(number @ 1..) => LayoutChoice::Number(number - 1),
                        _ => bail!("\"layout\" needs next, previous or the number of one"),
                    },
                }));
            }
            "move-workspace" => return Ok(Self::MoveWorkspace(side()?)),
            "workspace" => {
                return Ok(match argument {
                    Some("next") => Self::WorkspaceBeside { back: false },
                    Some("previous") => Self::WorkspaceBeside { back: true },
                    Some("last") => Self::LastWorkspace,
                    _ => Self::Workspace(
                        workspace().context("next, previous and last work as well")?,
                    ),
                });
            }
            "scratchpad" | "go-to" => {
                let Some(argument) = argument else {
                    ensure!(
                        name == "scratchpad",
                        "\"{name}\" needs the app id of a program"
                    );
                    return Ok(Self::Scratchpad);
                };
                let (app_id, command) = match argument.split_once(char::is_whitespace) {
                    Some((app_id, command)) => (app_id, Some(command.trim().to_owned())),
                    None => (argument, None),
                };
                let app_id = app_id.to_owned();
                return Ok(match name {
                    "scratchpad" => Self::Summon { app_id, command },
                    _ => Self::GoTo { app_id, command },
                });
            }
            "send-to" if argument == Some("scratchpad") => return Ok(Self::Stow),
            "send-to" => return Ok(Self::SendTo(workspace()?)),
            "toggle-fullscreen" => return Ok(Self::ToggleFullscreen(fullscreen()?)),
            "show-window" => match argument.and_then(|a| a.parse().ok()) {
                Some(number) => return Ok(Self::ShowWindow(number)),
                None => bail!("\"show-window\" needs the number of a window"),
            },
            "switch-window" if argument == Some("back") => {
                return Ok(Self::SwitchWindow { back: true });
            }
            "switch-window" => Self::SwitchWindow { back: false },
            "terminal" => Self::Terminal,
            "launcher" => Self::Launcher,
            "lock" => Self::Lock,
            "close" => Self::Close,
            "toggle-floating" => Self::ToggleFloating,
            "toggle-sticky" => Self::ToggleSticky,
            "toggle-split" => Self::ToggleSplit,
            "next-tab" => Self::NextTab,
            "previous-tab" => Self::PreviousTab,
            "overview" => Self::Overview,
            "show-urgent" => Self::ShowUrgent,
            "show-keys" => Self::ShowKeys,
            "take-keys" => Self::TakeKeys,
            "toggle-touchpad" => Self::ToggleTouchpad,
            "screens-off" => Self::ScreensOff,
            "reload" => Self::Reload,
            "quit" => Self::Quit,
            "none" => Self::None,
            _ => bail!("\"{name}\" is not an action"),
        };
        match argument {
            Some(argument) => bail!("\"{name}\" takes no argument, but got \"{argument}\""),
            None => Ok(action),
        }
    }
}

/// What somebody does with a hand so that something happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trigger {
    /// As XKB counts them.
    Key(u32),
    /// As the kernel counts them.
    Button(u32),
    /// Turning the wheel by a notch.
    Wheel(Side),
    /// Moving so many fingers on a touchpad together.
    Swipe(u32, Side),
    /// Moving them towards each other, or apart.
    Pinch(u32, Pinch),
    /// Pressing the modifiers and letting them go, and nothing else meanwhile.
    Tap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pinch {
    In,
    Out,
}

/// Mice call the two at the side one or the other.
const BUTTONS: [(&str, u32); 5] = [
    ("mouse-left", 0x110),
    ("mouse-right", 0x111),
    ("mouse-middle", 0x112),
    ("mouse-back", 0x113),
    ("mouse-forward", 0x114),
];
const OTHER_BUTTONS: [(u32, u32); 2] = [(0x115, 0x114), (0x116, 0x113)];
const WHEEL: [(&str, Side); 4] = [
    ("wheel-up", Side::Top),
    ("wheel-down", Side::Bottom),
    ("wheel-left", Side::Left),
    ("wheel-right", Side::Right),
];

const SIDES: [(&str, Side); 4] = [
    ("up", Side::Top),
    ("down", Side::Bottom),
    ("left", Side::Left),
    ("right", Side::Right),
];
const PINCHES: [(&str, Pinch); 2] = [("in", Pinch::In), ("out", Pinch::Out)];

impl Trigger {
    /// What fingers on a touchpad do, such as "swipe-3-left".
    fn from_fingers(name: &str) -> Option<Self> {
        fn find<T: Copy>(names: &[(&str, T)], name: &str) -> Option<T> {
            names.iter().find(|(it, _)| *it == name).map(|(_, it)| *it)
        }
        let (kind, rest) = name.split_once('-')?;
        let (fingers, way) = rest.split_once('-')?;
        match (kind, fingers.parse().ok()?) {
            ("swipe", fingers @ 3..=4) => Some(Self::Swipe(fingers, find(&SIDES, way)?)),
            ("pinch", fingers @ 2..=4) => Some(Self::Pinch(fingers, find(&PINCHES, way)?)),
            _ => None,
        }
    }

    pub fn button(code: u32) -> Self {
        let other = OTHER_BUTTONS.iter().find(|(other, _)| *other == code);
        Self::Button(other.map_or(code, |(_, code)| *code))
    }

    fn name(self) -> String {
        fn find<T: PartialEq>(names: &[(&str, T)], wanted: T) -> String {
            let name = names.iter().find(|(_, other)| *other == wanted);
            name.map_or_else(String::new, |(name, _)| (*name).into())
        }
        match self {
            Self::Key(key) => xkb::keysym_get_name(key.into()).to_lowercase(),
            Self::Button(code) => find(&BUTTONS, code),
            Self::Wheel(side) => find(&WHEEL, side),
            Self::Swipe(fingers, side) => format!("swipe-{fingers}-{}", find(&SIDES, side)),
            Self::Pinch(fingers, way) => format!("pinch-{fingers}-{}", find(&PINCHES, way)),
            Self::Tap => String::new(),
        }
    }

    /// Whether programs cannot do without it.
    fn is_needed(self) -> bool {
        matches!(
            self,
            Self::Button(0x110 | 0x111) | Self::Wheel(_) | Self::Pinch(2, _)
        )
    }

    /// Whether it lasts until somebody lets go.
    fn can_be_held(self) -> bool {
        matches!(self, Self::Key(_) | Self::Button(_))
    }
}

impl FromStr for Trigger {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let name = s.to_ascii_lowercase();
        if let Some((_, code)) = BUTTONS.iter().find(|(other, _)| *other == name) {
            return Ok(Self::Button(*code));
        }
        if let Some((_, side)) = WHEEL.iter().find(|(other, _)| *other == name) {
            return Ok(Self::Wheel(*side));
        }
        if name.starts_with("swipe-") || name.starts_with("pinch-") {
            return Self::from_fingers(&name).with_context(|| {
                format!(
                    "\"{s}\" is not like \"swipe-3-left\", with 3 or 4 fingers and left, right, \
                     up or down, or like \"pinch-4-in\", with 2 to 4 fingers and in or out"
                )
            });
        }
        match xkb::keysym_from_name(s, xkb::KEYSYM_CASE_INSENSITIVE).raw() {
            keysyms::KEY_NoSymbol => bail!("\"{s}\" is not a key name"),
            key => Ok(Self::Key(key)),
        }
    }
}

/// A key combination. `main` is the configured modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Keys {
    main: bool,
    logo: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    trigger: Trigger,
}

impl FromStr for Keys {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let mut keys = Self {
            main: false,
            logo: false,
            ctrl: false,
            alt: false,
            shift: false,
            trigger: Trigger::Key(keysyms::KEY_NoSymbol),
        };
        let mut hold = |modifier: &str| {
            let place = match modifier.trim().to_ascii_lowercase().as_str() {
                "mod" => &mut keys.main,
                "super" => &mut keys.logo,
                "ctrl" => &mut keys.ctrl,
                "alt" => &mut keys.alt,
                "shift" => &mut keys.shift,
                other => bail!("\"{other}\" is not one of mod, super, ctrl, alt, shift"),
            };
            *place = true;
            Ok(())
        };
        let (modifiers, key) = match s.rsplit_once('+') {
            Some((modifiers, key)) => (modifiers.split('+').collect(), key),
            None => (Vec::new(), s),
        };
        for modifier in modifiers {
            hold(modifier)?;
        }
        if hold(key).is_ok() {
            keys.trigger = Trigger::Tap;
            return Ok(keys);
        }
        let key = key.trim();
        keys.trigger = key.parse()?;
        let has_modifier = keys.main || keys.logo || keys.ctrl || keys.alt;
        if keys.trigger.is_needed() && !has_modifier {
            bail!("programs need \"{key}\", so it takes one of mod, super, ctrl, alt as well");
        }
        Ok(keys)
    }
}

impl Keys {
    /// Which modifiers have to be held, and which must not be.
    fn held(&self, main: Modifier) -> [(Modifier, bool); 4] {
        [
            (Modifier::Super, self.logo),
            (Modifier::Ctrl, self.ctrl),
            (Modifier::Alt, self.alt),
            (Modifier::Shift, self.shift),
        ]
        .map(|(modifier, wanted)| (modifier, wanted || (self.main && modifier == main)))
    }
}

/// A key together with those that have to be held, as people say it.
#[derive(Debug, Clone, PartialEq)]
pub struct Combination {
    /// Ends with a "+" if there is any.
    pub held: String,
    pub key: String,
}

/// How the configuration would write it.
impl fmt::Display for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let held = [
            (self.main, "mod"),
            (self.logo, "super"),
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
        ];
        let held = held.into_iter().filter(|(is_held, _)| *is_held);
        let mut names: Vec<_> = held.map(|(_, name)| name.to_owned()).collect();
        names.push(self.trigger.name());
        names.retain(|name| !name.is_empty());
        f.write_str(&names.join("+"))
    }
}

/// What happens, and what the user calls that.
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    pub action: Action,
    /// What happens when the key comes up again.
    pub release: Action,
    /// Whether it happens again and again while the key is held, if that has been said.
    pub repeat: Option<bool>,
    /// Whether it happens while the screen is locked as well.
    pub while_locked: bool,
    pub about: Option<String>,
}

impl Bound {
    pub fn to(action: Action) -> Self {
        Self {
            action,
            release: Action::None,
            repeat: None,
            while_locked: false,
            about: None,
        }
    }

    fn is_empty(&self) -> bool {
        self.action == Action::None && self.release == Action::None
    }

    /// The one that says what it is there for.
    pub fn purpose(&self) -> &Action {
        match self.action {
            Action::None => &self.release,
            _ => &self.action,
        }
    }

    fn check(&self, trigger: Trigger) -> Result<()> {
        let is_command = |action: &Action| matches!(action, Action::Spawn(_) | Action::None);
        if self.while_locked && !(is_command(&self.action) && is_command(&self.release)) {
            bail!("nothing but \"spawn\" can happen while the screen is locked");
        }
        if !trigger.can_be_held() && (self.release != Action::None || self.repeat.is_some()) {
            bail!("only a key or a button can be held, so there is no \"release\" or \"repeat\"");
        }
        Ok(())
    }
}

/// The same as somebody writes it: an action, or a table if there is more to say.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct Written {
    action: Option<String>,
    release: Option<String>,
    repeat: Option<bool>,
    while_locked: bool,
    about: Option<String>,
}

impl Written {
    fn read(self, trigger: Trigger) -> Result<Bound> {
        if self.action.is_none() && self.release.is_none() {
            bail!("there is neither an \"action\" nor a \"release\"");
        }
        let read = |action: Option<String>| action.map_or(Ok(Action::None), |it| it.parse());
        let bound = Bound {
            action: read(self.action)?,
            release: read(self.release)?,
            repeat: self.repeat,
            while_locked: self.while_locked,
            about: self.about,
        };
        bound.check(trigger)?;
        Ok(bound)
    }
}

/// A binding in the configuration.
struct Binding(Written);

impl<'de> Deserialize<'de> for Binding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Either;
        impl<'de> de::Visitor<'de> for Either {
            type Value = Binding;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an action, or { action = \"...\", about = \"...\" }")
            }

            fn visit_str<E: de::Error>(self, action: &str) -> Result<Binding, E> {
                Ok(Binding(Written {
                    action: Some(action.to_owned()),
                    ..Written::default()
                }))
            }

            fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Binding, A::Error> {
                let table = de::value::MapAccessDeserializer::new(map);
                Written::deserialize(table).map(Binding)
            }
        }
        deserializer.deserialize_any(Either)
    }
}

/// Key bindings: the defaults with the user's own on top.
#[derive(Debug, Clone, PartialEq)]
pub struct Binds(BTreeMap<Keys, Bound>);

impl Binds {
    pub fn action(
        &self,
        key: Keysym,
        pressed: &ModifiersState,
        modifier: Modifier,
    ) -> Option<&Action> {
        let bound = self.bound_to(Trigger::Key(key.raw()), pressed, modifier);
        bound.map(|bound| &bound.action)
    }

    /// The same for anything that a hand can do.
    pub fn bound_to(
        &self,
        trigger: Trigger,
        pressed: &ModifiersState,
        modifier: Modifier,
    ) -> Option<&Bound> {
        self.0
            .iter()
            .find(|(keys, _)| {
                let is_right = |(m, wanted): (Modifier, bool)| wanted == m.is_pressed(pressed);
                keys.trigger == trigger && keys.held(modifier).into_iter().all(is_right)
            })
            .map(|(_, bound)| bound)
            .filter(|bound| !bound.is_empty())
    }

    /// Everything that a key does. If two of them are the same key after all, only the first
    /// one counts, as when it is pressed.
    pub fn all(&self, modifier: Modifier) -> Vec<(Combination, &Bound)> {
        let mut all: Vec<(Combination, &Bound)> = Vec::new();
        for (keys, bound) in &self.0 {
            let held = keys.held(modifier).into_iter();
            let held = held.filter(|(_, is_held)| *is_held);
            let combination = Combination {
                held: held.map(|(modifier, _)| format!("{modifier}+")).collect(),
                key: keys.trigger.name(),
            };
            if !all.iter().any(|(other, _)| *other == combination) {
                all.push((combination, bound));
            }
        }
        all.retain(|(_, bound)| !bound.is_empty());
        all
    }

    /// Whether something is bound to what a hand does together with nothing but the
    /// modifier.
    pub fn is_taken(&self, trigger: Trigger, modifier: Modifier) -> bool {
        let mut own = self.0.iter().filter(|(keys, _)| keys.trigger == trigger);
        own.any(|(keys, bound)| {
            let is_right = |(held, wanted): (Modifier, bool)| wanted == (held == modifier);
            !bound.is_empty() && keys.held(modifier).into_iter().all(is_right)
        })
    }

    /// A key that does something, as the configuration calls it.
    pub fn key_for(&self, wanted: &Action) -> Option<String> {
        let mut keys = (self.0.iter()).filter(|(_, bound)| bound.action == *wanted);
        keys.next().map(|(keys, _)| keys.to_string())
    }

    /// Every mode that something in here changes to.
    fn modes(&self) -> impl Iterator<Item = &str> {
        let actions = (self.0.values()).flat_map(|bound| [&bound.action, &bound.release]);
        actions.filter_map(|action| match action {
            Action::Mode(name) => name.as_deref(),
            _ => None,
        })
    }

    fn parse(table: BTreeMap<String, Binding>) -> Result<BTreeMap<Keys, Bound>> {
        table
            .into_iter()
            .map(|(name, Binding(written))| {
                let context = || format!("in the binding \"{name}\"");
                let keys: Keys = name.parse().with_context(context)?;
                let bound = written.read(keys.trigger).with_context(context)?;
                Ok((keys, bound))
            })
            .collect()
    }

    /// Reads them without the defaults.
    fn alone<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let own = Self::parse(BTreeMap::deserialize(deserializer)?);
        own.map(Self)
            .map_err(|err| de::Error::custom(format!("{err:#}")))
    }
}

impl Default for Binds {
    fn default() -> Self {
        #[derive(Deserialize)]
        struct OnlyBinds {
            binds: BTreeMap<String, Binding>,
        }
        let file: OnlyBinds = toml::from_str(DEFAULT_CONFIG).expect("built-in config is valid");
        Self(Self::parse(file.binds).expect("built-in bindings are valid"))
    }
}

impl<'de> Deserialize<'de> for Binds {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let own = Self::alone(deserializer)?;
        let mut binds = Self::default();
        binds.0.extend(own.0);
        Ok(binds)
    }
}

macro_rules! deserialize_from_str {
    ($($type:ty),*) => {$(
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer)?.parse().map_err(de::Error::custom)
            }
        }
    )*};
}
deserialize_from_str!(Color, Mode, Modifier, MouseButton, Turn);

impl Config {
    /// Reads the file at `path`, or the defaults if there is none.
    pub fn load(path: &Path) -> Result<Self> {
        match path.try_exists() {
            Ok(false) => Ok(Self::default()),
            _ => {
                let config: Self = include::gather(path, &mut Vec::new())?.try_into()?;
                config.check()?;
                Ok(config)
            }
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        config.check()?;
        Ok(config)
    }

    /// Looks for numbers that make no sense. Whoever uses them later relies on this.
    fn check(&self) -> Result<()> {
        let Self {
            theme,
            cursor,
            sound,
            input,
            ..
        } = self;
        let all = std::iter::once(&self.binds).chain(self.mode.values().map(|mode| &mode.binds));
        if let Some(name) = (all.flat_map(Binds::modes)).find(|it| !self.mode.contains_key(*it)) {
            bail!("something is bound to \"mode {name}\", but there is no [mode.{name}]");
        }
        if self.mode.contains_key("off") {
            bail!("a mode cannot have the name \"off\", which is what ends the others");
        }
        let mut limits: Vec<_> = [
            ("theme.blur", theme.blur.into(), 0.0, 100.0),
            ("theme.focused-opacity", theme.focused_opacity, 0.0, 1.0),
            ("theme.unfocused-opacity", theme.unfocused_opacity, 0.0, 1.0),
            ("theme.carried-opacity", theme.carried_opacity, 0.0, 1.0),
            ("theme.unfocused-dim", theme.unfocused_dim, 0.0, 1.0),
            ("theme.glare", theme.glare, 0.0, 1.0),
            ("theme.glow", theme.glow, 0.0, 1.0),
            ("sound.volume", sound.volume, 0.0, 1.0),
            ("sound.pitch", sound.pitch, 20.0, 2_000.0),
            ("sound.length", sound.length, 0.02, 3.0),
            ("sound.hardness", sound.hardness, 0.0, 1.0),
            ("input.mouse.speed", input.mouse.speed, -1.0, 1.0),
            ("input.touchpad.speed", input.touchpad.speed, -1.0, 1.0),
            (
                "input.mouse.scroll-speed",
                input.mouse.scroll_speed,
                0.1,
                10.0,
            ),
            (
                "input.touchpad.scroll-speed",
                input.touchpad.scroll_speed,
                0.1,
                10.0,
            ),
        ]
        .map(|(name, value, min, max)| (name.to_owned(), value, min, max))
        .into();
        if cursor.size != 0 {
            limits.push(("cursor.size".into(), cursor.size.into(), 8.0, 255.0));
        }
        for (name, output) in &self.output {
            if let Some(scale) = output.scale {
                let (min, max) = (*SCALES.start(), *SCALES.end());
                limits.push((format!("output.{name}.scale"), scale, min, max));
            }
        }
        for (name, value, min, max) in self.physics.clone().limits() {
            limits.push((format!("physics.{name}"), *value, min, max));
        }
        for (name, value, min, max) in limits {
            ensure!(
                (min..=max).contains(&value),
                "{name} has to be from {min} to {max}, not {value}"
            );
        }
        Ok(())
    }

    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
            .unwrap_or_default();
        base.join("aura").join("config.toml")
    }
}

/// Where a path from the configuration leads. `base` is the directory of the file.
pub fn locate(path: &str, base: &Path) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => base.join(path),
    }
}

/// Says what is wrong with a configuration in few words, for somebody who has to put it
/// right. The first line is a title.
pub fn explain(err: &Error, path: &Path) -> String {
    let path = err.downcast_ref().map_or(path, |In(path)| path);
    let file = path.file_name().unwrap_or(path.as_os_str()).display();
    let Some(err) = err.downcast_ref::<toml::de::Error>() else {
        return format!("There is a mistake in {file}\n{}", err.root_cause());
    };
    // It only gives away the line together with a picture of that.
    let whole = err.to_string();
    let place = (whole.lines().next())
        .and_then(|line| line.strip_prefix("TOML parse error"))
        .unwrap_or_default();
    format!("There is a mistake in {file}{place}\n{}", err.message())
}

/// Reads one of the examples that are commented out in the documentation.
#[cfg(test)]
pub fn example(start: &str) -> Config {
    let lines = DEFAULT_CONFIG.lines().skip_while(|line| *line != start);
    let lines = lines.map_while(|line| line.strip_prefix("# "));
    Config::parse(&lines.collect::<Vec<_>>().join("\n")).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(ctrl: bool, alt: bool, shift: bool, logo: bool) -> ModifiersState {
        ModifiersState {
            ctrl,
            alt,
            shift,
            logo,
            ..Default::default()
        }
    }

    #[test]
    fn the_documented_defaults_are_the_real_defaults() {
        let documented = Config::parse(DEFAULT_CONFIG).unwrap();
        assert_eq!(documented, Config::default());
        assert_eq!(toml::from_str::<Config>("").unwrap(), Config::default());
    }

    #[test]
    fn buttons_and_the_wheel_can_be_bound_like_keys() {
        let own = r#"
            [binds]
            "mouse-back" = "workspace previous"
            "Mod+Mouse-Middle" = "close"
            "mod+wheel-down" = "workspace next"
            "mod+ctrl+mouse-left" = { action = "spawn firefox", about = "browse" }
        "#;
        let binds = Config::parse(own).unwrap().binds;
        let (none, logo) = (
            ModifiersState::default(),
            pressed(false, false, false, true),
        );
        let action = |code: u32, mods| {
            let bound = binds.bound_to(Trigger::button(code), mods, Modifier::Super);
            bound.map(|bound| &bound.action)
        };
        // The one at the side has two names.
        for code in [0x113, 0x116] {
            let back = Action::WorkspaceBeside { back: true };
            assert_eq!(action(code, &none), Some(&back));
            assert_eq!(action(code, &logo), None);
        }
        assert_eq!(action(0x112, &logo), Some(&Action::Close));
        let wheel = |side| binds.bound_to(Trigger::Wheel(side), &logo, Modifier::Super);
        assert_eq!(wheel(Side::Top), None);
        assert!(wheel(Side::Bottom).is_some());
        assert!(binds.is_taken(Trigger::Wheel(Side::Bottom), Modifier::Super));
        assert!(!binds.is_taken(Trigger::Button(0x110), Modifier::Super));

        // What programs need, they keep.
        let explain = |own: &str| format!("{:#}", Config::parse(own).unwrap_err());
        for name in ["mouse-left", "shift+mouse-right", "wheel-up"] {
            let text = explain(&format!("[binds]\n\"{name}\" = \"close\""));
            assert!(text.contains("programs need"), "{text}");
        }
        for (own, expected) in [
            ("{ action = \"explode\" }", "explode"),
            ("{ action = \"close\", abuot = \"it\" }", "abuot"),
            ("{ about = \"nothing\" }", "neither an \"action\""),
            (
                "{ action = \"close\", while-locked = true }",
                "but \"spawn\"",
            ),
            ("3", "an action, or { action"),
        ] {
            let text = explain(&format!("[binds]\n\"mod+x\" = {own}"));
            assert!(text.contains(expected), "{own}: {text}");
        }
    }

    #[test]
    fn keys_can_do_something_when_they_come_up() {
        let own = r#"
            [binds]
            "mod+v" = { action = "spawn on", release = "spawn off", while-locked = true }
            "mouse-back" = { release = "close" }
            "mod+x" = { action = "focus left", repeat = true }
            "mod" = "overview"
            "alt+shift" = "layout next"
        "#;
        let binds = Config::parse(own).unwrap().binds;
        let find = |trigger, mods| binds.bound_to(trigger, mods, Modifier::Super);
        let (none, logo) = (
            ModifiersState::default(),
            pressed(false, false, false, true),
        );
        let bound = find(Trigger::Key(keysyms::KEY_v), &logo).unwrap();
        assert_eq!(bound.release, Action::Spawn("off".into()));
        assert!(bound.while_locked);
        let bound = find(Trigger::Button(0x113), &none).unwrap();
        assert_eq!(bound.purpose(), &Action::Close);
        let bound = find(Trigger::Key(keysyms::KEY_x), &logo).unwrap();
        assert_eq!(bound.repeat, Some(true));

        let bound = find(Trigger::Tap, &logo).unwrap();
        assert_eq!(bound.action, Action::Overview);
        let both = pressed(false, true, true, false);
        let bound = find(Trigger::Tap, &both).unwrap();
        assert_eq!(bound.action, Action::SwitchLayout(LayoutChoice::Next));
        for name in ["mod", "alt+shift", "mod+ctrl+x"] {
            assert_eq!(name.parse::<Keys>().unwrap().to_string(), name);
        }

        for (own, expected) in [
            (
                "\"mod+swipe-3-up\" = { release = \"close\" }",
                "can be held",
            ),
            (
                "\"mod\" = { action = \"close\", repeat = true }",
                "can be held",
            ),
        ] {
            let err = Config::parse(&format!("[binds]\n{own}")).unwrap_err();
            assert!(format!("{err:#}").contains(expected), "{own}: {err:#}");
        }
    }

    #[test]
    fn a_mode_has_keys_of_its_own() {
        let mode = &example("# [mode.resize]").mode["resize"];
        assert!(!mode.once && !mode.pass_keys);
        let none = ModifiersState::default();
        let action = |key| mode.binds.action(key, &none, Modifier::Super);
        assert_eq!(action(Keysym::h), Some(&Action::Resize(Side::Left)));
        assert_eq!(action(Keysym::x), None);
        // None of the usual ones is in there.
        assert_eq!(
            mode.binds.action(
                Keysym::q,
                &pressed(false, false, false, true),
                Modifier::Super
            ),
            None
        );

        for (own, expected) in [
            (
                "[binds]\n\"mod+r\" = \"mode resize\"",
                "there is no [mode.resize]",
            ),
            ("[mode.off]\nonce = true", "the name \"off\""),
            ("[mode.x.binds]\ny = \"mode z\"", "there is no [mode.z]"),
        ] {
            let err = Config::parse(own).unwrap_err();
            assert!(format!("{err:#}").contains(expected), "{own}: {err:#}");
        }
    }

    #[test]
    fn the_examples_in_the_documentation_work() {
        assert_eq!(example("# [[rule]]").rule.len(), 1);
        assert_eq!(example("# [output.eDP-1]").output.len(), 1);
        // Whether windows are soft with this is up to the tests of the physics.
        assert_ne!(example("# [physics]").physics, physics::Params::default());
    }

    #[test]
    fn fingers_can_be_bound_like_keys() {
        let binds = |own: &str| Config::parse(&format!("[binds]\n{own}")).map(|it| it.binds);
        let own = "\"swipe-3-up\" = \"overview\"\n\"mod+pinch-2-in\" = \"close\"";
        let binds_of_both = binds(own).unwrap();
        let action = |trigger, mods| {
            let bound = binds_of_both.bound_to(trigger, mods, Modifier::Super);
            bound.map(|bound| &bound.action)
        };
        let (none, logo) = (
            ModifiersState::default(),
            pressed(false, false, false, true),
        );
        let up = Trigger::Swipe(3, Side::Top);
        assert_eq!(action(up, &none), Some(&Action::Overview));
        assert_eq!(action(up, &logo), None);
        assert_eq!(action(Trigger::Swipe(4, Side::Top), &none), None);
        let pinch = Trigger::Pinch(2, Pinch::In);
        assert_eq!(action(pinch, &logo), Some(&Action::Close));
        for (own, expected) in [
            ("swipe-2-up", "is not like"),
            ("swipe-3-in", "is not like"),
            ("swipe-3", "is not like"),
            ("pinch-5-in", "is not like"),
            // Browsers make a page larger with it.
            ("pinch-2-out", "programs need"),
        ] {
            let mistake = binds(&format!("\"{own}\" = \"close\"")).unwrap_err();
            let text = format!("{mistake:#}");
            assert!(text.contains(expected), "{own}: {text}");
        }
    }

    #[test]
    fn a_screen_can_be_turned() {
        let transform = |text: &str| {
            let text = format!("[output.DP-1]\ntransform = \"{text}\"");
            let config: Result<Config, _> = toml::from_str(&text);
            config.map(|config| config.output["DP-1"].transform.unwrap().0)
        };
        assert_eq!(transform("90").unwrap(), Transform::_90);
        assert_eq!(transform("flipped-270").unwrap(), Transform::Flipped270);
        let mistake = transform("45").unwrap_err().to_string();
        assert!(
            mistake.contains("normal, 90, 180, 270, flipped"),
            "{mistake}"
        );
    }

    #[test]
    fn a_partial_file_only_changes_what_it_mentions() {
        let config: Config = toml::from_str(
            r##"
            [theme]
            shadow = "#ffffff80"
            [physics.jelly]
            frequency = 9.0
            [binds]
            "mod+q" = "none"
            "Mod+Shift+Return" = "spawn kitty --title 'a b'"
            "##,
        )
        .unwrap();
        assert_eq!(config.theme.shadow.0, [128.0 / 255.0; 4]);
        assert_eq!(config.theme.corner_radius, Theme::default().corner_radius);
        assert_eq!(config.physics.jelly.frequency, 9.0);
        assert_eq!(config.physics.hold, physics::Params::default().hold);

        let logo = pressed(false, false, false, true);
        let logo_shift = pressed(false, false, true, true);
        let action = |key, mods| config.binds.action(key, mods, Modifier::Super);
        assert_eq!(action(Keysym::q, &logo), None);
        assert_eq!(
            action(Keysym::f, &logo),
            Some(&Action::ToggleFullscreen(None))
        );
        assert_eq!(
            action(Keysym::f, &logo_shift),
            Some(&Action::ToggleFullscreen(Some(FullscreenKind::Real)))
        );
        assert_eq!(
            action(Keysym::Return, &logo_shift),
            Some(&Action::Spawn("kitty --title 'a b'".into()))
        );
    }

    #[test]
    fn the_environment_says_what_the_configuration_leaves_open() {
        let get = |name: &str| match name {
            "XKB_DEFAULT_LAYOUT" => Some("de".into()),
            "XKB_DEFAULT_VARIANT" => Some("neo".into()),
            "XKB_DEFAULT_OPTIONS" => Some("ctrl:nocaps".into()),
            _ => None,
        };
        let says = |keyboard: Keyboard| [keyboard.layout, keyboard.variant, keyboard.options];
        let keyboard = Keyboard::default().or_environment(get);
        assert_eq!(says(keyboard), ["de", "neo", "ctrl:nocaps"]);
        let keyboard = Keyboard {
            layout: "jp".into(),
            ..Keyboard::default()
        };
        let keyboard = keyboard.or_environment(get);
        assert_eq!(says(keyboard), ["jp", "", "ctrl:nocaps"]);
    }

    #[test]
    fn the_keyboard_is_the_one_of_the_system_unless_configured() {
        let system = "# XKBLAYOUT=de\nKEYMAP=jp106\nXKBLAYOUT=jp\nXKBMODEL=\"jp106\"\n\
                      XKBOPTIONS=terminate:ctrl_alt_bksp\n";
        let keyboard = |layout: &str, options: &str| {
            let keyboard = Keyboard {
                layout: layout.into(),
                options: options.into(),
                ..Keyboard::default()
            };
            let used = keyboard.or(system);
            [used.layout, used.variant, used.model, used.options]
        };
        assert_eq!(
            keyboard("", ""),
            ["jp", "", "jp106", "terminate:ctrl_alt_bksp"]
        );
        assert_eq!(
            keyboard("", "ctrl:nocaps"),
            ["jp", "", "jp106", "ctrl:nocaps"]
        );
        assert_eq!(keyboard("us", ""), ["us", "", "", ""]);
        assert_eq!(Keyboard::default().or(""), Keyboard::default());
    }

    #[test]
    fn bindings_need_exactly_their_modifiers() {
        let binds = Binds::default();
        let alt = pressed(false, true, false, false);
        let logo = pressed(false, false, false, true);
        let both = pressed(false, true, false, true);
        let action = |mods, modifier| binds.action(Keysym::_3, mods, modifier);
        assert_eq!(action(&alt, Modifier::Alt), Some(&Action::Workspace(2)));
        assert_eq!(action(&logo, Modifier::Super), Some(&Action::Workspace(2)));
        assert_eq!(action(&logo, Modifier::Alt), None);
        assert_eq!(action(&both, Modifier::Alt), None);
        assert_eq!(
            action(&pressed(false, false, false, false), Modifier::Alt),
            None
        );
    }

    #[test]
    fn every_workspace_and_every_cell_has_a_key() {
        let binds = Binds::default();
        let logo = pressed(false, false, false, true);
        let action = |key| binds.action(key, &logo, Modifier::Super).cloned();
        assert_eq!(action(Keysym::_1), Some(Action::Workspace(0)));
        assert_eq!(action(Keysym::_0), Some(Action::Workspace(WORKSPACES - 1)));
        assert_eq!(action(Keysym::o), Some(Action::Overview));
        assert_eq!(action(Keysym::s), Some(Action::Scratchpad));
        assert_eq!(action(Keysym::b), Some(Action::LastWorkspace));
        let beside = |back| Some(Action::WorkspaceBeside { back });
        assert_eq!(action(Keysym::Page_Down), beside(false));
        assert_eq!(action(Keysym::Page_Up), beside(true));
        let shifted = pressed(false, false, true, true);
        let action = |key| binds.action(key, &shifted, Modifier::Super).cloned();
        assert_eq!(action(Keysym::s), Some(Action::Stow));
        assert_eq!(action(Keysym::_3), Some(Action::SendTo(2)));
        assert_eq!(action(Keysym::slash), Some(Action::ShowKeys));
        let held = pressed(true, false, false, true);
        let action = |key| binds.action(key, &held, Modifier::Super).cloned();
        assert_eq!(action(Keysym::Up), Some(Action::Look(Side::Top)));
        assert_eq!(action(Keysym::Right), Some(Action::Look(Side::Right)));
    }

    #[test]
    fn a_window_of_the_scratchpad_has_a_name_and_maybe_a_command() {
        let action = |text: &str| text.parse::<Action>().unwrap();
        assert_eq!(action("scratchpad"), Action::Scratchpad);
        let summon = |app_id: &str, command: Option<&str>| Action::Summon {
            app_id: app_id.into(),
            command: command.map(Into::into),
        };
        assert_eq!(action("scratchpad notes"), summon("notes", None));
        assert_eq!(
            action("scratchpad notes  kitty --class notes"),
            summon("notes", Some("kitty --class notes"))
        );
    }

    #[test]
    fn keys_are_called_what_the_configuration_calls_them() {
        let binds = Binds::default();
        let key = |action| binds.key_for(&action).unwrap();
        assert_eq!(key(Action::TakeKeys), "mod+escape");
        assert_eq!(key(Action::Lock), "mod+shift+escape");
        assert_eq!(key(Action::SwitchWindow { back: true }), "alt+shift+tab");
        assert_eq!(binds.key_for(&Action::None), None);
    }

    #[test]
    fn paths_can_start_at_home_or_next_to_the_configuration() {
        let locate = |path| locate(path, Path::new("/etc/aura"));
        if let Some(home) = std::env::home_dir() {
            assert_eq!(locate("~/a b.jpg"), home.join("a b.jpg"));
        }
        assert_eq!(locate("/x/y.png"), Path::new("/x/y.png"));
        assert_eq!(locate("y.png"), Path::new("/etc/aura/y.png"));
        assert_eq!(locate("~.png"), Path::new("/etc/aura/~.png"));
    }

    #[test]
    fn programs_get_the_environment_they_are_given() {
        let own = "[environment]\nA = \"b c\"\nSIZE = 24\nEMPTY = \"\"\nGONE = false";
        let Environment(found) = Config::parse(own).unwrap().environment;
        let found: Vec<_> = (found.iter())
            .map(|(name, value)| (name.as_str(), value.as_deref()))
            .collect();
        let expected = [
            ("A", Some("b c")),
            ("EMPTY", Some("")),
            ("GONE", None),
            ("SIZE", Some("24")),
        ];
        assert_eq!(found, expected);
        for (own, expected) in [
            ("A = true", "needs a text"),
            ("A = [1]", "a text, a number, or false"),
            ("\"A=B\" = \"c\"", "cannot be in the environment"),
            ("\"\" = \"c\"", "cannot be in the environment"),
            ("A = \"\\u0000\"", "cannot be in the environment"),
        ] {
            let mistake = Config::parse(&format!("[environment]\n{own}")).unwrap_err();
            assert!(mistake.to_string().contains(expected), "{mistake}");
        }
    }

    #[test]
    fn a_mistake_is_explained_together_with_its_place() {
        let explain = |text| {
            let err = Config::parse(text)
                .with_context(|| "cannot use it")
                .unwrap_err();
            explain(&err, Path::new("/home/somebody/config.toml"))
        };
        let typo = explain("[layout]\n\ngapp = 3");
        let (title, rest) = typo.split_once('\n').unwrap();
        assert_eq!(
            title,
            "There is a mistake in config.toml at line 3, column 1"
        );
        assert!(rest.starts_with("unknown field `gapp`"), "{rest}");
        let syntax = explain("[layout\ngap = 3");
        assert!(syntax.contains(" at line 1, column "), "{syntax}");
        let number = explain("[theme]\nblur = 3000");
        assert!(number.starts_with("There is a mistake in config.toml\n"));
        assert!(number.contains("theme.blur"), "{number}");
        let key = explain("[binds]\n\"mod+nonsense\" = \"close\"");
        assert!(key.contains("nonsense"), "{key}");
    }

    #[test]
    fn the_keys_for_volume_and_brightness_do_what_they_say() {
        let none = pressed(false, false, false, false);
        let command = |binds: &Binds, key| match binds.action(key, &none, Modifier::Super) {
            Some(Action::Spawn(command)) => command.clone(),
            other => panic!("{key:?} is bound to {other:?}"),
        };
        let binds = Binds::default();
        for (key, expected) in [
            (Keysym::XF86_AudioRaiseVolume, "5%+"),
            (Keysym::XF86_AudioLowerVolume, "5%-"),
            (Keysym::XF86_MonBrightnessDown, "brightnessctl set 5%-"),
            (Keysym::XF86_AudioMicMute, "AUDIO_SOURCE@ toggle"),
            (Keysym::XF86_AudioPlay, "play-pause"),
        ] {
            assert!(command(&binds, key).ends_with(expected), "{key:?}");
        }
        let own = "[binds]\nXF86AudioRaiseVolume = \"spawn louder\"";
        let binds = Config::parse(own).unwrap().binds;
        assert_eq!(command(&binds, Keysym::XF86_AudioRaiseVolume), "louder");
        assert!(command(&binds, Keysym::XF86_AudioLowerVolume).starts_with("wpctl"));
    }

    #[test]
    fn there_are_three_kinds_of_pictures() {
        let binds = Binds::default();
        let command = |shift, logo| {
            let modifiers = pressed(false, false, shift, logo);
            match binds.action(Keysym::Print, &modifiers, Modifier::Super) {
                Some(Action::Spawn(command)) => command.clone(),
                other => panic!("the key is bound to {other:?}"),
            }
        };
        assert!(command(false, false).contains("$AURA_OUTPUT"));
        assert!(command(true, false).contains("slurp"));
        assert!(command(false, true).contains("$AURA_WINDOW"));
    }

    #[test]
    fn mistakes_are_reported_and_not_ignored() {
        for (text, expected) in [
            ("[physics.jelly]\nfrequncy = 3", "frequncy"),
            ("modifier = \"hyper\"", "hyper"),
            ("[theme]\nbackground = \"blue\"", "not a colour"),
            ("[theme]\nwallpaper-mode = \"zoom\"", "fill"),
            ("[output.DP-1]\nmode = \"big\"", "not a mode"),
            ("[input.touchpad]\ncarry-fingers = 2", "3 or 4 fingers"),
            ("[layout]\nfullscreen = \"fake\"", "pseudo"),
            ("[[rule]]\nworkspace = 2", "needs an app-id or a title"),
            ("[[rule]]\napp-id = \"a\"\nworkspace = 0", "no workspace 0"),
            ("[[rule]]\napp-id = \"a\"\nworkspce = 2", "workspce"),
            (
                "[[rule]]\napp-id = \"a\"\nsize = [800, 600]",
                "rule 1 needs floating",
            ),
            (
                "[[rule]]\napp-id = \"a\"\nfloating = true\nposition = [2, 0]",
                "from 0 to 1",
            ),
            ("[binds]\n\"mod+nokey\" = \"close\"", "nokey"),
            ("[binds]\n\"mod+x\" = \"explode\"", "explode"),
            ("[binds]\n\"mod+x\" = \"workspace 12\"", "from 1 to 10"),
            ("[binds]\n\"mod+x\" = \"workspace nxt\"", "from 1 to 10"),
            (
                "[[rule]]\napp-id = \"a\"\nopacity = 2",
                "opacity that is not",
            ),
            ("[binds]\n\"mod+x\" = \"focus sideways\"", "needs a side"),
            ("[binds]\n\"mod+x\" = \"look\"", "needs a side"),
            ("[binds]\n\"mod+x\" = \"close all\"", "takes no argument"),
            (
                "[binds]\n\"mod+x\" = \"toggle-fullscreen half\"",
                "either pseudo or real",
            ),
        ] {
            let error = Config::parse(text).unwrap_err().to_string();
            assert!(error.contains(expected), "{text:?} gave: {error}");
        }
    }

    #[test]
    fn numbers_have_to_make_sense() {
        for (text, expected) in [
            ("[theme]\ncarried-opacity = 1.1", "from 0 to 1, not 1.1"),
            ("[theme]\nglare = -0.1", "theme.glare"),
            ("[theme]\nblur = 101", "theme.blur"),
            ("[theme]\nfocused-opacity = 2", "theme.focused-opacity"),
            (
                "[theme]\nunfocused-opacity = nan",
                "theme.unfocused-opacity",
            ),
            ("[theme]\nunfocused-dim = -1", "theme.unfocused-dim"),
            ("[cursor]\nsize = 5", "cursor.size has to be from 8"),
            ("[sound]\nvolume = 7", "sound.volume"),
            ("[sound]\npitch = nan", "from 20 to 2000, not NaN"),
            ("[sound]\nlength = inf", "sound.length"),
            ("[sound]\nhardness = 2", "sound.hardness"),
            ("[input.mouse]\nspeed = 50", "input.mouse.speed"),
            ("[input.touchpad]\nspeed = -2", "input.touchpad.speed"),
            ("[output.DP-1]\nscale = 100", "output.DP-1.scale"),
            (
                "[physics.jelly]\nfrequency = 1000",
                "physics.jelly.frequency",
            ),
            ("[physics.hold]\ngrip = nan", "physics.hold.grip"),
            ("[physics.throw]\nbounce = -4", "physics.throw.bounce"),
        ] {
            let error = Config::parse(text).unwrap_err().to_string();
            assert!(error.contains(expected), "{text:?} gave: {error}");
        }
        for text in [
            "[theme]\ncarried-opacity = 0\nglare = 1",
            "[theme]\nblur = 0\nunfocused-opacity = 0\nunfocused-dim = 1",
            "[cursor]\nsize = 8",
            "[sound]\nvolume = 0",
            "[input.mouse]\nspeed = -1",
            "[output.DP-1]\nscale = 0.5",
            "[physics.throw]\nbounce = 1",
        ] {
            assert!(Config::parse(text).is_ok(), "{text:?}");
        }
    }

    /// The names are written by hand, and a wrong one would send people looking for it.
    #[test]
    fn the_names_of_the_physics_are_those_of_the_file() {
        for (name, value, ..) in physics::Params::default().limits() {
            let file = format!("[physics]\n{name} = {}", *value + 0.001);
            let read = toml::from_str::<Config>(&file)
                .unwrap()
                .physics
                .limits()
                .map(|(name, value, ..)| (name, *value));
            let changed: Vec<_> = (physics::Params::default().limits().into_iter())
                .zip(read)
                .filter(|(default, read)| *default.1 != read.1)
                .map(|(_, read)| read.0)
                .collect();
            assert_eq!(changed, [name]);
        }
    }
}
