//! A configuration that is spread over several files.
//!
//! A file can name others that it builds on. What it says itself counts for more, and
//! rules and commands to start add up. Each file has to make sense by itself, so that
//! a mistake can be told together with its place.

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use toml::{Table, Value};

use crate::config::{Config, Keys, locate};

/// Lists that add up. All others are single values, such as a position or two colours.
const LISTS: [&str; 2] = ["autostart", "rule"];

/// Goes with an error to say which file it is about.
#[derive(Debug)]
pub struct In(pub PathBuf);

impl fmt::Display for In {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot use {}", self.0.display())
    }
}

/// Reads a file together with everything that it builds on. `outer` are those that have
/// led to it.
pub fn gather(path: &Path, outer: &mut Vec<PathBuf>) -> Result<Table> {
    let place = || In(path.to_owned());
    let real = path.canonicalize().with_context(place)?;
    if outer.contains(&real) {
        return Err(anyhow::anyhow!("it includes itself")).with_context(place);
    }
    let text = std::fs::read_to_string(path).with_context(place)?;
    let own = Config::parse(&text).with_context(place)?;
    let table: Table = toml::from_str(&text).with_context(place)?;
    outer.push(real);
    let mut all = Table::new();
    for other in &own.include {
        merge(&mut all, gather(&locate(other, base(path)), outer)?)?;
    }
    outer.pop();
    merge(&mut all, table)?;
    Ok(all)
}

/// The directory that the names in a file start from.
fn base(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new(""))
}

/// Puts `own` on top.
fn merge(all: &mut Table, own: Table) -> Result<()> {
    for (key, own) in own {
        match (all.get_mut(&key), own) {
            (Some(Value::Array(all)), Value::Array(own)) if LISTS.contains(&&*key) => {
                all.extend(own);
            }
            (Some(Value::Table(all)), Value::Table(own)) => match &*key {
                "binds" => bind(all, own)?,
                _ => merge(all, own)?,
            },
            (_, own) => {
                all.insert(key, own);
            }
        }
    }
    Ok(())
}

/// The same for keys, which can be written in several ways.
fn bind(all: &mut Table, own: Table) -> Result<()> {
    for (name, action) in own {
        let keys: Keys = name.parse()?;
        all.retain(|other, _| other.parse::<Keys>().ok().as_ref() != Some(&keys));
        all.insert(name, action);
    }
    Ok(())
}

/// The files that make up a configuration, and what is in them, as far as they are there.
/// The one at `path` is the first.
pub fn sources(path: &Path) -> Vec<(PathBuf, Option<String>)> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct OnlyInclude {
        include: Vec<String>,
    }
    let mut sources: Vec<(PathBuf, Option<String>)> = Vec::new();
    let mut open = vec![path.to_owned()];
    while let Some(path) = open.pop() {
        if sources.iter().any(|(known, _)| *known == path) {
            continue;
        }
        let text = std::fs::read_to_string(&path).ok();
        let only = text.as_ref().and_then(|text| toml::from_str(text).ok());
        let OnlyInclude { include } = only.unwrap_or_default();
        open.extend(include.iter().map(|other| locate(other, base(&path))));
        sources.push((path, text));
    }
    sources
}

/// Says whether a configuration can be used, for `aura --check-config`.
pub fn check(path: &Path) -> Result<()> {
    if !path.exists() {
        bail!("there is no file {}", path.display());
    }
    Config::load(path)?;
    let files = sources(path);
    for (file, _) in &files {
        println!("{} is fine", file.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Modifier, Trigger, explain};
    use smithay::input::keyboard::ModifiersState;

    /// A directory with files that is gone afterwards.
    struct Files(PathBuf);

    impl Files {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let base = std::env::temp_dir().join(format!("aura-{name}-{}", std::process::id()));
            for (name, text) in files {
                let path = base.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            Self(base)
        }

        fn load(&self) -> Result<Config> {
            Config::load(&self.0.join("config.toml"))
        }

        fn mistake(&self) -> String {
            let mistake = self.load().expect_err("there is a mistake");
            explain(&mistake, &self.0.join("config.toml"))
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_builds_on_others_and_counts_for_more() {
        let files = Files::new(
            "include",
            &[
                (
                    "config.toml",
                    r##"
                    include = ["one.toml", "more/two.toml"]
                    autostart = ["own"]
                    [theme]
                    border-focused = ["#111111", "#222222"]
                    [binds]
                    "MOD+x" = "close"
                    [[rule]]
                    app-id = "a"
                    workspace = 3
                    "##,
                ),
                (
                    "one.toml",
                    r##"
                    autostart = ["one"]
                    [theme]
                    blur = 3
                    glow = 0.1
                    border-focused = ["#333333", "#444444"]
                    [binds]
                    "mod+x" = { action = "overview", about = "look" }
                    "mod+y" = "overview"
                    [[rule]]
                    app-id = "a"
                    workspace = 2
                    floating = true
                    "##,
                ),
                (
                    "more/two.toml",
                    "include = [\"three.toml\"]\n[theme]\nblur = 4",
                ),
                ("more/three.toml", "[theme]\nblur = 5\nglare = 0.5"),
            ],
        );
        let config = files.load().unwrap();
        assert_eq!(config.autostart, ["one", "own"]);
        let theme = &config.theme;
        assert_eq!((theme.blur, theme.glow, theme.glare), (4, 0.1, 0.5));
        assert_eq!(theme.border_focused[0], "#111111".parse().unwrap());
        let logo = ModifiersState {
            logo: true,
            ..Default::default()
        };
        let action = |key: char| {
            let key = Trigger::Key(u32::from(key));
            let bound = config.binds.bound_to(key, &logo, Modifier::Super);
            bound.map(|bound| &bound.action)
        };
        assert_eq!(action('x'), Some(&"close".parse().unwrap()));
        assert_eq!(action('y'), Some(&"overview".parse().unwrap()));
        let rule = crate::rules::Rule::combined(&config.rule, "a", "");
        assert_eq!((rule.workspace, rule.floating), (Some(2), Some(true)));

        let names = sources(&files.0.join("config.toml"));
        let mut names: Vec<_> = (names.iter())
            .map(|(path, _)| path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names[0], "config.toml");
        names.sort_unstable();
        assert_eq!(names, ["config.toml", "one.toml", "three.toml", "two.toml"]);
    }

    #[test]
    fn a_mistake_is_told_with_the_file_it_is_in() {
        let include = "include = [\"other.toml\"]";
        let with =
            |name, other| Files::new(name, &[("config.toml", include), ("other.toml", other)]);
        let mistake = with("mistake-a", "[theme]\n\nblurr = 3").mistake();
        assert!(mistake.contains("other.toml at line 3"), "{mistake}");
        let mistake = with("mistake-b", "[theme]\nblur = 3000").mistake();
        assert!(mistake.contains("other.toml\ntheme.blur"), "{mistake}");
        let mistake = with("mistake-c", "include = [\"config.toml\"]").mistake();
        assert!(mistake.contains("includes itself"), "{mistake}");
        let mistake = Files::new("mistake-d", &[("config.toml", include)]).mistake();
        assert!(mistake.contains("other.toml\nNo such file"), "{mistake}");
    }

    #[test]
    fn files_that_include_each_other_are_listed_once() {
        let files = Files::new(
            "ring",
            &[
                (
                    "config.toml",
                    "include = [\"other.toml\", \"missing.toml\"]",
                ),
                ("other.toml", "include = [\"config.toml\"]"),
            ],
        );
        let found = sources(&files.0.join("config.toml"));
        let there = found.iter().filter(|(_, text)| text.is_some()).count();
        assert_eq!((found.len(), there), (3, 2));
    }
}
