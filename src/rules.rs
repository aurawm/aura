//! What the configuration says about the windows of certain programs.

use std::num::NonZeroU16;

use serde::{Deserialize, Deserializer, de};

use crate::config::WORKSPACES;

/// How some windows open. Whatever a rule does not mention is up to aura.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Rule {
    app_id: Option<Pattern>,
    title: Option<Pattern>,
    /// What bars, launchers and notifications call themselves. Then it is for those, and not
    /// for windows.
    panel: Option<Pattern>,
    /// Counted from zero.
    #[serde(deserialize_with = "workspace")]
    pub workspace: Option<usize>,
    /// The name of a screen, which counts while it is there. A workspace counts for more.
    pub output: Option<String>,
    pub floating: Option<bool>,
    pub fullscreen: Option<bool>,
    /// Without the border, in px.
    pub size: Option<[NonZeroU16; 2]>,
    /// How much of the space that a floating window leaves is to the left of it
    /// and above it, from 0 to 1.
    pub position: Option<[f64; 2]>,
    /// Of what is in it, with the focus as well as without.
    pub opacity: Option<f64>,
    /// Whether it stays in view, whatever its screen shows.
    pub sticky: Option<bool>,
    /// Whether it opens as a tab in front of the window it has been started from.
    pub in_place: Option<bool>,
    /// When the computer neither locks the screen nor makes it dark because of it.
    pub stay_awake: Option<StayAwake>,
    /// Whether pictures of the screen leave out what is in it.
    pub private: Option<bool>,
    /// Whether a panel is frosted glass where one can see through it.
    pub frosted: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StayAwake {
    /// While somebody can see it.
    InView,
    /// While it also has the whole screen.
    Fullscreen,
}

impl Rule {
    fn is_for(&self, app_id: &str, title: &str) -> bool {
        let fits = |pattern: &Option<Pattern>, text| {
            (pattern.as_ref()).is_none_or(|pattern| pattern.matches(text))
        };
        self.panel.is_none() && fits(&self.app_id, app_id) && fits(&self.title, title)
    }

    /// The same for a panel.
    pub fn for_panel(rules: &[Self], name: &str) -> Self {
        let is_for = |rule: &&Self| (rule.panel.as_ref()).is_some_and(|it| it.matches(name));
        rules.iter().filter(is_for).fold(Self::default(), Self::and)
    }

    /// `other` is right about what both of them mention.
    fn and(self, other: &Self) -> Self {
        Self {
            app_id: None,
            title: None,
            panel: None,
            workspace: other.workspace.or(self.workspace),
            output: other.output.clone().or(self.output),
            floating: other.floating.or(self.floating),
            fullscreen: other.fullscreen.or(self.fullscreen),
            size: other.size.or(self.size),
            position: other.position.or(self.position),
            opacity: other.opacity.or(self.opacity),
            sticky: other.sticky.or(self.sticky),
            in_place: other.in_place.or(self.in_place),
            stay_awake: other.stay_awake.or(self.stay_awake),
            private: other.private.or(self.private),
            frosted: other.frosted.or(self.frosted),
        }
    }

    /// What all rules together say about a window. If they disagree the last one
    /// is right.
    pub fn combined(rules: &[Self], app_id: &str, title: &str) -> Self {
        let rules = rules.iter().filter(|rule| rule.is_for(app_id, title));
        rules.fold(Self::default(), Self::and)
    }

    fn mistake(&self) -> Option<&'static str> {
        let is_share = |share: &f64| (0.0..=1.0).contains(share);
        let is_of_panels = Self {
            panel: self.panel.clone(),
            private: self.private,
            frosted: self.frosted,
            ..Self::default()
        };
        if self.panel.is_some() && *self != is_of_panels {
            Some("is for a panel, and only private and frosted make a difference there")
        } else if self.panel.is_some() {
            None
        } else if self.frosted.is_some() {
            Some("needs a panel, because frosted is not for windows")
        } else if self.app_id.is_none() && self.title.is_none() {
            Some("needs an app-id or a title to say which windows it is for, or a panel")
        } else if self.floating != Some(true) && (self.size.is_some() || self.position.is_some()) {
            Some("needs floating = true, because tiles have no size or position of their own")
        } else if self.floating == Some(true) && self.in_place == Some(true) {
            Some("cannot have both floating and in-place, because only tiles share a slot")
        } else if self.floating != Some(true) && self.sticky == Some(true) {
            Some("needs floating = true, because tiles stay in their cell")
        } else if !self.position.iter().flatten().all(is_share) {
            Some("has a position that is not from 0 to 1")
        } else if !self.opacity.iter().all(is_share) {
            Some("has an opacity that is not from 0 to 1")
        } else {
            None
        }
    }
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Rule>, D::Error> {
    let rules = Vec::<Rule>::deserialize(deserializer)?;
    for (index, rule) in rules.iter().enumerate() {
        if let Some(mistake) = rule.mistake() {
            let number = index + 1;
            return Err(de::Error::custom(format!("rule {number} {mistake}")));
        }
    }
    Ok(rules)
}

fn workspace<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<usize>, D::Error> {
    from_one(usize::deserialize(deserializer)?).map(Some)
}

/// Workspaces as the user counts them.
pub fn workspaces<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<usize>, D::Error> {
    let numbers = Vec::<usize>::deserialize(deserializer)?;
    numbers.into_iter().map(from_one).collect()
}

fn from_one<E: de::Error>(number: usize) -> Result<usize, E> {
    match number {
        1..=WORKSPACES => Ok(number - 1),
        _ => Err(E::custom(format!(
            "there is no workspace {number}, only 1 to {WORKSPACES}"
        ))),
    }
}

/// Text in which `*` stands for anything. Case does not matter.
#[derive(Debug, Clone, PartialEq)]
struct Pattern(String);

impl Pattern {
    fn matches(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        let mut parts = self.0.split('*');
        let start = parts.next().unwrap_or_default();
        let Some(mut rest) = text.strip_prefix(start) else {
            return false;
        };
        let Some(end) = parts.next_back() else {
            return rest.is_empty();
        };
        for part in parts {
            let Some((_, after)) = rest.split_once(part) else {
                return false;
            };
            rest = after;
        }
        rest.ends_with(end)
    }
}

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(String::deserialize(deserializer)?.to_lowercase()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_star_stands_for_anything() {
        let matches = |pattern: &str, text| Pattern(pattern.to_lowercase()).matches(text);
        for (pattern, text) in [
            ("kitty", "Kitty"),
            ("*", ""),
            ("*", "anything"),
            ("org.gnome.*", "org.gnome.Nautilus"),
            ("*picture*", "Picture-in-Picture"),
            ("a*b*c", "abbc"),
            ("a*b*c", "a-b-b-c"),
            ("*é*", "CAFÉ"),
        ] {
            assert!(matches(pattern, text), "{pattern:?} is for {text:?}");
        }
        for (pattern, text) in [
            ("kitty", "kitty-2"),
            ("", "kitty"),
            ("org.gnome.*", "gnome"),
            // Both ends need a letter of their own.
            ("ab*ba", "aba"),
            ("a*b*b", "ab"),
            ("a*b*c", "acb"),
        ] {
            assert!(!matches(pattern, text), "{pattern:?} is not for {text:?}");
        }
    }

    #[derive(Deserialize)]
    struct File {
        #[serde(deserialize_with = "deserialize")]
        rule: Vec<Rule>,
    }

    #[test]
    fn panels_have_rules_of_their_own() {
        let file: File = toml::from_str(
            r#"
            [[rule]]
            panel = "notif*"
            private = true
            [[rule]]
            app-id = "*"
            private = false
            [[rule]]
            panel = "notifications"
            frosted = false
            "#,
        )
        .unwrap();
        let rule = Rule::for_panel(&file.rule, "notifications");
        assert_eq!((rule.private, rule.frosted), (Some(true), Some(false)));
        assert_eq!(Rule::for_panel(&file.rule, "waybar"), Rule::default());
        let of_window = Rule::combined(&file.rule, "notifications", "");
        assert_eq!((of_window.private, of_window.frosted), (Some(false), None));

        for (own, expected) in [
            ("panel = \"bar\"\nsticky = true", "only private and frosted"),
            (
                "panel = \"bar\"\napp-id = \"bar\"",
                "only private and frosted",
            ),
            ("app-id = \"bar\"\nfrosted = true", "needs a panel"),
        ] {
            let mistake = toml::from_str::<File>(&format!("[[rule]]\n{own}"));
            let mistake = mistake.err().expect("it is a mistake").to_string();
            assert!(mistake.contains(expected), "{mistake}");
        }
    }

    fn read(rule: &str) -> Result<Rule, toml::de::Error> {
        let file: Result<File, _> = toml::from_str(&format!("[[rule]]\napp-id = \"a\"\n{rule}"));
        file.map(|file| Rule::combined(&file.rule, "a", ""))
    }

    #[test]
    fn a_rule_says_when_to_stay_awake() {
        let rule = read("stay-awake = \"fullscreen\"").unwrap();
        assert_eq!(rule.stay_awake, Some(StayAwake::Fullscreen));
        assert!(read("stay-awake = true").is_err());
    }

    #[test]
    fn only_tiles_open_in_place() {
        assert_eq!(read("in-place = true").unwrap().in_place, Some(true));
        let err = read("in-place = true\nfloating = true").unwrap_err();
        assert!(err.to_string().contains("only tiles share a slot"), "{err}");
    }

    #[test]
    fn rules_add_up_and_the_last_one_wins() {
        let file: File = toml::from_str(
            r##"
            [[rule]]
            app-id = "firefox"
            workspace = 2
            [[rule]]
            app-id = "firefox"
            title = "picture-in-picture"
            floating = true
            size = [480, 270]
            position = [1, 0.5]
            output = "DP-1"
            [[rule]]
            title = "*private*"
            workspace = 9
            opacity = 0.5
            "##,
        )
        .unwrap();
        let combined = |app_id, title| Rule::combined(&file.rule, app_id, title);
        assert_eq!(combined("kitty", "firefox"), Rule::default());
        assert_eq!(combined("firefox", "News").workspace, Some(1));
        assert_eq!(combined("firefox", "News").floating, None);
        assert_eq!(combined("firefox", "News").opacity, None);
        assert_eq!(combined("kitty", "private").opacity, Some(0.5));
        assert_eq!(combined("firefox", "A private page").workspace, Some(8));
        let small = combined("firefox", "Picture-in-Picture");
        assert_eq!((small.workspace, small.floating), (Some(1), Some(true)));
        assert_eq!(small.size.unwrap().map(NonZeroU16::get), [480, 270]);
        assert_eq!(small.position, Some([1.0, 0.5]));
        assert_eq!(small.output.as_deref(), Some("DP-1"));
    }
}
