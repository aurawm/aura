//! Which icon a program has.
//!
//! A window only says what its program calls itself. The desktop file of that name says
//! what the icon is called, and the icon theme says where that is. This means looking at
//! hundreds of files, so a thread does it, and nobody waits for the icons.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, ensure};
use image::imageops::{self, FilterType};
use image::{ImageReader, RgbaImage};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use smithay::reexports::calloop::channel::Sender;
use tracing::{debug, warn};

use crate::state::Aura;

/// The size that is looked for at least, in px, and then made smaller. What themes have for
/// smaller ones is often a mere outline for toolbars.
const LEAST: u32 = 48;
/// The theme that every other one builds on, where programs put their own icons.
const COMMON: &str = "hicolor";
/// Stand for programs without an icon. Few themes have both.
const STAND_INS: [&str; 2] = ["applications-other", "application-x-executable"];
/// How deep the directories with desktop files go. A link could lead around in a circle.
const DEPTH: usize = 4;

/// A square picture as cairo has it: blue, green, red and alpha, which the others have been
/// multiplied with.
#[derive(Debug, Clone, PartialEq)]
pub struct Icon {
    pub size: i32,
    pub pixels: Arc<Vec<u8>>,
}

/// The icons that somebody has asked for.
pub struct Icons {
    /// By what programs call themselves. `None` as long as there is nothing to show.
    known: BTreeMap<String, Option<Icon>>,
    /// How large they are, in px.
    size: u32,
    /// Counts how often they have been forgotten. What has been found for an earlier round
    /// may be of another size or theme.
    round: u32,
    sender: Sender<Found>,
}

/// What a thread has found for one program.
pub struct Found {
    app_id: String,
    round: u32,
    icon: Icon,
}

impl Icons {
    pub fn new(sender: Sender<Found>) -> Self {
        Self {
            known: BTreeMap::new(),
            size: 0,
            round: 0,
            sender,
        }
    }

    /// Has the icons of these programs looked for, and forgets all others. `theme` is empty
    /// for the one that GTK programs have.
    pub fn want(&mut self, app_ids: &BTreeSet<String>, size: u32, theme: &str) {
        if self.size != size {
            self.forget();
            self.size = size;
        }
        self.known.retain(|app_id, _| app_ids.contains(app_id));
        let is_new = |app_id: &&String| !self.known.contains_key(*app_id);
        let new: Vec<_> = app_ids.iter().filter(is_new).cloned().collect();
        if new.is_empty() {
            return;
        }
        (self.known).extend(new.iter().map(|app_id| (app_id.clone(), None)));
        let (theme, round, sender) = (theme.to_owned(), self.round, self.sender.clone());
        let work = move || {
            let start = Instant::now();
            let shelves = Shelves::new(&Places::of_user(), &theme, size);
            for app_id in new {
                if let Some(icon) = shelves.icon(&app_id) {
                    // If this fails aura is about to end.
                    let _ = sender.send(Found {
                        app_id,
                        round,
                        icon,
                    });
                }
            }
            debug!("looked for icons for {:.0?}", start.elapsed());
        };
        if let Err(err) = thread::Builder::new().name("icons".into()).spawn(work) {
            warn!("cannot look for icons: {err}");
        }
    }

    pub fn get(&self, app_id: &str) -> Option<Icon> {
        self.known.get(app_id)?.clone()
    }

    /// The theme may be another one now.
    pub fn forget(&mut self) {
        self.known.clear();
        self.round = self.round.wrapping_add(1);
    }

    /// Says whether somebody still wants it.
    fn put(&mut self, found: Found) -> bool {
        let is_late = self.round != found.round;
        let Some(known) = (self.known.get_mut(&found.app_id)).filter(|_| !is_late) else {
            return false;
        };
        *known = Some(found.icon);
        true
    }
}

impl Aura {
    pub fn hang_icon(&mut self, found: Found) {
        if self.icons.put(found) {
            self.show_list();
        }
    }
}

/// The directories to look in, those that count for more first.
struct Places {
    /// With desktop files, icons and more.
    data: Vec<PathBuf>,
    /// Only with icons.
    icons: Vec<PathBuf>,
    /// With settings.
    config: Option<PathBuf>,
}

impl Places {
    fn of_user() -> Self {
        let home = std::env::home_dir();
        // The specification has other paths ignored.
        let path = |name| (std::env::var_os(name).map(PathBuf::from)).filter(|it| it.is_absolute());
        let or_home = |name, at: &str| path(name).or_else(|| Some(home.as_ref()?.join(at)));
        let shared = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
        let shared = match shared.as_str() {
            "" => "/usr/local/share:/usr/share",
            shared => shared,
        };
        let shared = shared.split(':').map(PathBuf::from);
        let own = or_home("XDG_DATA_HOME", ".local/share");
        Self {
            data: (own.into_iter().chain(shared))
                .filter(|path| path.is_absolute())
                .collect(),
            icons: home.iter().map(|home| home.join(".icons")).collect(),
            config: or_home("XDG_CONFIG_HOME", ".config"),
        }
    }

    /// The icon theme that GTK programs have.
    fn usual_theme(&self) -> Option<String> {
        ["gtk-4.0", "gtk-3.0"].iter().find_map(|version| {
            let path = self.config.as_ref()?.join(version).join("settings.ini");
            let text = fs::read_to_string(path).ok()?;
            let theme = *sections(&text)
                .get("Settings")?
                .get("gtk-icon-theme-name")?;
            Some(theme.trim_matches('"').to_owned()).filter(|theme| !theme.is_empty())
        })
    }
}

type Section<'a> = BTreeMap<&'a str, &'a str>;

/// What a file says that is written like desktop files, by section.
fn sections(text: &str) -> BTreeMap<&str, Section<'_>> {
    let mut all: BTreeMap<_, Section> = BTreeMap::new();
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|it| it.strip_suffix(']')) {
            section = name;
        } else if let Some((key, value)) = line.split_once('=') {
            let values = all.entry(section).or_default();
            values.entry(key.trim()).or_insert(value.trim());
        }
    }
    all
}

/// What a desktop file says.
struct Program {
    /// The name of the file.
    id: String,
    /// What its windows call it, if that is something else.
    class: Option<String>,
    icon: Option<String>,
}

/// Everything that is needed to find icons of one size.
struct Shelves {
    programs: Vec<Program>,
    themes: Vec<Theme>,
    /// With icons that belong to no theme.
    loose: Vec<PathBuf>,
    size: u32,
}

impl Shelves {
    fn new(places: &Places, theme: &str, size: u32) -> Self {
        let mut programs = Vec::new();
        for data in &places.data {
            collect_programs(&data.join("applications"), "", DEPTH, &mut programs);
        }
        let bases = places.data.iter().map(|data| data.join("icons"));
        let bases: Vec<_> = places.icons.iter().cloned().chain(bases).collect();
        let theme = match theme {
            "" => places.usual_theme(),
            theme => Some(theme.to_owned()),
        };
        let pixmaps = places.data.iter().map(|data| data.join("pixmaps"));
        Self {
            programs,
            themes: Theme::family(theme, &bases, size.max(LEAST)),
            loose: bases.iter().cloned().chain(pixmaps).collect(),
            size,
        }
    }

    fn icon(&self, app_id: &str) -> Option<Icon> {
        let named = self.program(app_id).and_then(|it| it.icon.as_deref());
        // Some name the icon like the program, but call neither the file nor the window so.
        // A desktop file can say where its icon is, but a window cannot.
        let own = Some(app_id).filter(|name| !name.contains('/'));
        let names = [named, own].into_iter().flatten().chain(STAND_INS);
        let names = names.filter(|name| !name.is_empty());
        names.flat_map(|name| self.files(name)).find_map(|path| {
            draw(&path, self.size)
                .inspect_err(|err| warn!("cannot use {} as an icon: {err:#}", path.display()))
                .ok()
        })
    }

    /// The program that a window belongs to. Not all of them call themselves exactly like
    /// their file.
    fn program(&self, app_id: &str) -> Option<&Program> {
        let is = |name: &str| name.eq_ignore_ascii_case(app_id);
        // Such as nautilus and org.gnome.Nautilus.
        let last = |name: &str| name.rsplit('.').next().unwrap_or_default().to_lowercase();
        let ways: [&dyn Fn(&Program) -> bool; 4] = [
            &|program| program.id == app_id,
            &|program| is(&program.id),
            &|program| program.class.as_deref().is_some_and(is),
            &|program| last(&program.id) == last(app_id),
        ];
        let find = |way: &&dyn Fn(&Program) -> bool| self.programs.iter().find(|it| way(it));
        ways.iter().filter(|_| !app_id.is_empty()).find_map(find)
    }

    /// Where an icon could be, the best one first.
    fn files(&self, name: &str) -> impl Iterator<Item = PathBuf> {
        let is_path = name.starts_with('/');
        // Not allowed, but some say which kind of file it is.
        let name = match name.rsplit_once('.') {
            Some((name, "png" | "svg" | "svgz")) if !is_path => name,
            _ => name,
        };
        let themed = self.themes.iter().flat_map(|theme| &theme.directories);
        let directories = themed.chain(&self.loose).filter(move |_| !is_path);
        let named = move |directory: &PathBuf| {
            ["svg", "png", "svgz"].map(|kind| directory.join(format!("{name}.{kind}")))
        };
        (is_path.then(|| PathBuf::from(name)).into_iter())
            .chain(directories.flat_map(named))
            .filter(|path| path.is_file())
    }
}

/// `before` is what the directories on the way here add to the names.
fn collect_programs(directory: &Path, before: &str, depth: usize, programs: &mut Vec<Program>) {
    let Ok(files) = fs::read_dir(directory) else {
        return;
    };
    // The order they come in is any.
    let paths: BTreeSet<_> = files.flatten().map(|file| file.path()).collect();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if let Some(id) = name.strip_suffix(".desktop") {
            let Ok(text) = fs::read(&path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&text);
            let sections = sections(&text);
            let entry = |key| Some((*sections.get("Desktop Entry")?.get(key)?).to_owned());
            programs.push(Program {
                id: format!("{before}{id}"),
                class: entry("StartupWMClass"),
                icon: entry("Icon"),
            });
        } else if depth > 1 && path.is_dir() {
            collect_programs(&path, &format!("{before}{name}-"), depth - 1, programs);
        }
    }
}

/// An icon theme.
struct Theme {
    /// Where its icons are, the most suitable size first.
    directories: Vec<PathBuf>,
}

impl Theme {
    /// A theme and all that it builds on.
    fn family(name: Option<String>, bases: &[PathBuf], wanted: u32) -> Vec<Self> {
        let mut names: Vec<_> = name.into_iter().collect();
        let mut themes = Vec::new();
        let mut at = 0;
        while let Some(name) = names.get(at).cloned() {
            at += 1;
            let Some((theme, parents)) = Self::read(&name, bases, wanted) else {
                continue;
            };
            themes.push((name, theme));
            for parent in parents {
                if !names.contains(&parent) {
                    names.push(parent);
                }
            }
        }
        // This one comes last, whoever builds on it.
        themes.retain(|(name, _)| name != COMMON);
        let common = Self::read(COMMON, bases, wanted).map(|(theme, _)| theme);
        let own = themes.into_iter().map(|(_, theme)| theme);
        own.chain(common).collect()
    }

    /// Returns the names of those that it builds on as well.
    fn read(name: &str, bases: &[PathBuf], wanted: u32) -> Option<(Self, Vec<String>)> {
        let places: Vec<_> = (bases.iter().map(|base| base.join(name)))
            .filter(|place| place.is_dir())
            .collect();
        let index =
            (places.iter()).find_map(|place| fs::read_to_string(place.join("index.theme")).ok())?;
        let index = sections(&index);
        let about = index.get("Icon Theme")?;
        let list = |key| about.get(key).into_iter().flat_map(|all| all.split(','));
        let mut sizes: Vec<_> = (list("Directories").map(str::trim))
            .filter_map(|name| Some((misfit(index.get(name)?, wanted)?, name)))
            .collect();
        sizes.sort_by_key(|(misfit, _)| *misfit);
        let directories = (sizes.iter())
            .flat_map(|(_, name)| places.iter().map(move |place| place.join(name)))
            .filter(|directory| directory.is_dir())
            .collect();
        let parents = list("Inherits").map(|name| name.trim().to_owned());
        Some((Self { directories }, parents.collect()))
    }
}

/// How far the icons in a directory of a theme are from the size that is wanted. Those that
/// are too small are worse than all that are too large. `None` if it has the same as another
/// one for screens with a larger scale, with no more on them than on the small ones.
fn misfit(directory: &Section, wanted: u32) -> Option<u32> {
    let number = |key| directory.get(key).and_then(|it| it.parse::<u32>().ok());
    if number("Scale").is_some_and(|scale| scale > 1) {
        return None;
    }
    let size = number("Size")?;
    let (least, most) = match directory.get("Type").copied() {
        Some("Fixed") => (size, size),
        Some("Scalable") => (
            number("MinSize").unwrap_or(size),
            number("MaxSize").unwrap_or(size),
        ),
        _ => {
            let threshold = number("Threshold").unwrap_or(2);
            (
                size.saturating_sub(threshold),
                size.saturating_add(threshold),
            )
        }
    };
    Some(match wanted {
        _ if wanted > most => (u32::MAX / 2).saturating_add(wanted - most),
        _ => least.saturating_sub(wanted).min(u32::MAX / 2 - 1),
    })
}

/// No file should make a decoder panic, but there are many kinds of files.
fn draw(path: &Path, size: u32) -> Result<Icon> {
    let is_drawing = (path.extension()).is_some_and(|kind| kind == "svg" || kind == "svgz");
    let draw = || match is_drawing {
        true => from_drawing(path, size),
        false => from_picture(path, size),
    };
    let mut pixels = catch_unwind(AssertUnwindSafe(draw))
        .unwrap_or_else(|_| Err(anyhow!("it cannot be read")))?;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Icon {
        size: size as i32,
        pixels: Arc::new(pixels),
    })
}

/// Both return red, green, blue and alpha, which the others have been multiplied with.
fn from_drawing(path: &Path, size: u32) -> Result<Vec<u8>> {
    let tree = usvg::Tree::from_data(&fs::read(path)?, &usvg::Options::default())?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let room = size as f32;
    let ratio = room / width.max(height);
    let middle = |length: f32| (room - length * ratio) * 0.5;
    let place = Transform::from_scale(ratio, ratio).post_translate(middle(width), middle(height));
    let mut pixels = Pixmap::new(size, size).context("it has no size")?;
    resvg::render(&tree, place, &mut pixels.as_mut());
    Ok(pixels.take())
}

fn from_picture(path: &Path, size: u32) -> Result<Vec<u8>> {
    let picture = ImageReader::open(path)?.with_guessed_format()?.decode()?;
    let mut picture = picture.into_rgba8();
    let (width, height) = picture.dimensions();
    ensure!(width > 0 && height > 0 && size > 0, "it has no size");
    // Or what cannot be seen would get into the edges.
    for pixel in picture.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for i in 0..3 {
            pixel[i] = ((u32::from(pixel[i]) * alpha + 127) / 255) as u8;
        }
    }
    let ratio = f64::from(size) / f64::from(width.max(height));
    let length = |length: u32| ((f64::from(length) * ratio).round() as u32).clamp(1, size);
    let (width, height) = (length(width), length(height));
    let mut small = imageops::resize(&picture, width, height, FilterType::CatmullRom);
    // It makes edges sharper than they are, and colours brighter than their alpha allows.
    for pixel in small.pixels_mut() {
        for i in 0..3 {
            pixel[i] = pixel[i].min(pixel[3]);
        }
    }
    let mut square = RgbaImage::new(size, size);
    let middle = |length: u32| i64::from((size - length) / 2);
    imageops::replace(&mut square, &small, middle(width), middle(height));
    Ok(square.into_raw())
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    /// A home and a system of its own.
    struct Files(PathBuf);

    impl Files {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("aura-{name}-{}", std::process::id())))
        }

        fn put(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }

        fn square(&self, name: &str, color: &str) -> PathBuf {
            let start = r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">"#;
            let square = format!(r#"<rect width="8" height="8" fill="{color}"/></svg>"#);
            self.put(name, &(start.to_owned() + &square))
        }

        fn shelves(&self, theme: &str) -> Shelves {
            let places = Places {
                data: ["own", "shared"].map(|name| self.0.join(name)).into(),
                icons: vec![self.0.join("dot-icons")],
                config: Some(self.0.join("config")),
            };
            Shelves::new(&places, theme, 22)
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Red, green, blue and alpha in the middle of an icon.
    fn middle(icon: &Icon) -> [u8; 4] {
        let at = (icon.size / 2 * icon.size + icon.size / 2) as usize * 4;
        let pixel = &icon.pixels[at..at + 4];
        [pixel[2], pixel[1], pixel[0], pixel[3]]
    }

    #[test]
    fn what_was_found_for_the_theme_before_comes_too_late() {
        let (sender, _found) = smithay::reexports::calloop::channel::channel();
        let mut icons = Icons::new(sender);
        let found = |round, size| Found {
            app_id: "kitty".into(),
            round,
            icon: Icon {
                size,
                pixels: Arc::default(),
            },
        };
        let shown = |icons: &Icons| icons.get("kitty").map(|icon| icon.size);
        icons.known.insert("kitty".into(), None);
        let before = icons.round;
        icons.forget();
        icons.known.insert("kitty".into(), None);
        assert!(!icons.put(found(before, 1)));
        assert_eq!(shown(&icons), None);
        assert!(icons.put(found(icons.round, 2)));
        assert_eq!(shown(&icons), Some(2));
    }

    #[test]
    fn a_program_is_found_by_what_its_windows_say() {
        let files = Files::new("programs");
        for (name, text) in [
            ("shared/applications/kitty.desktop", "Icon=kitty"),
            (
                "shared/applications/org.gnome.Nautilus.desktop",
                "Icon=files",
            ),
            ("shared/applications/kde/dolphin.desktop", "Icon=dolphin"),
            (
                "shared/applications/code.desktop",
                "Icon=vs\nStartupWMClass=Code - OSS",
            ),
            ("shared/applications/firefox.desktop", "Icon=shared"),
            ("own/applications/firefox.desktop", "Icon=own"),
            ("shared/applications/bare.desktop", "Exec=bare"),
        ] {
            // What comes after it is about something else.
            let after = "[Desktop Action new]\nIcon=wrong\n";
            files.put(
                name,
                &format!("# a\n[Desktop Entry]\nName=x\n{text}\n{after}"),
            );
        }
        let shelves = files.shelves("");
        let icon = |app_id| shelves.program(app_id).and_then(|it| it.icon.as_deref());
        assert_eq!(icon("kitty"), Some("kitty"));
        assert_eq!(icon("Kitty"), Some("kitty"));
        assert_eq!(icon("nautilus"), Some("files"));
        assert_eq!(icon("kde-dolphin"), Some("dolphin"));
        assert_eq!(icon("code - oss"), Some("vs"));
        assert_eq!(icon("firefox"), Some("own"));
        assert_eq!(icon("bare"), None);
        assert_eq!(icon("unheard-of"), None);
        assert_eq!(icon(""), None);
    }

    #[test]
    fn the_theme_comes_first_and_too_small_comes_last() {
        let files = Files::new("themes");
        let index = |inherits: &str, directories: &[(&str, &str)]| {
            let names: Vec<_> = directories.iter().map(|(name, _)| *name).collect();
            let names = names.join(",");
            let about =
                |all: String, (name, text): &(&str, &str)| format!("{all}[{name}]\n{text}\n");
            directories.iter().fold(
                format!("[Icon Theme]\nInherits={inherits}\nDirectories={names}\n"),
                about,
            )
        };
        let sizes = [
            ("22", "Size=22\nType=Fixed"),
            ("16@3x", "Size=16\nScale=3\nType=Fixed"),
            ("256", "Size=256\nType=Fixed"),
            ("64", "Size=64"),
            ("any", "Size=48\nMinSize=48\nMaxSize=128\nType=Scalable"),
        ];
        files.put(
            "shared/icons/dark/index.theme",
            &index("light,hicolor", &sizes),
        );
        files.put("shared/icons/light/index.theme", &index("dark", &sizes));
        files.put("shared/icons/hicolor/index.theme", &index("", &sizes));
        files.put(
            "config/gtk-3.0/settings.ini",
            "[Settings]\ngtk-icon-theme-name=dark\n",
        );
        for name in [
            "shared/icons/dark/22/a.svg",
            "shared/icons/dark/16@3x/a.svg",
            "shared/icons/dark/64/a.svg",
            "shared/icons/dark/256/a.svg",
            "shared/icons/dark/22/b.svg",
            "shared/icons/light/any/b.svg",
            "shared/icons/light/any/c.svg",
            "shared/icons/hicolor/any/c.svg",
            "own/icons/hicolor/any/c.svg",
            "shared/pixmaps/d.png",
        ] {
            files.put(name, "");
        }
        let all = |theme: &str, name: &str| -> Vec<String> {
            let found = files.shelves(theme).files(name).collect::<Vec<_>>();
            let short = |path: &PathBuf| path.strip_prefix(&files.0).unwrap().display().to_string();
            found
                .iter()
                .map(short)
                .map(|it| it.replace("shared/icons/", ""))
                .collect()
        };
        assert_eq!(
            all("", "a"),
            ["dark/64/a.svg", "dark/256/a.svg", "dark/22/a.svg"]
        );
        // The theme that somebody wants, even if its size is not the best.
        assert_eq!(all("", "b"), ["dark/22/b.svg", "light/any/b.svg"]);
        let own = "own/icons/hicolor/any/c.svg";
        assert_eq!(all("", "c"), ["light/any/c.svg", own, "hicolor/any/c.svg"]);
        assert_eq!(all("hicolor", "c"), [own, "hicolor/any/c.svg"]);
        assert_eq!(all("missing", "c"), [own, "hicolor/any/c.svg"]);
        assert_eq!(all("", "d"), ["shared/pixmaps/d.png"]);
        assert_eq!(all("", "d.png"), ["shared/pixmaps/d.png"]);
    }

    #[test]
    fn what_cannot_be_drawn_is_passed_over() {
        let files = Files::new("broken");
        let red = files.square("elsewhere/red.svg", "#ff0000");
        files.square("shared/pixmaps/application-x-executable.svg", "#00ff00");
        files.put("shared/pixmaps/broken.svg", "<svg");
        files.put("shared/pixmaps/broken.png", "no picture");
        files.square("shared/pixmaps/sound.svg", "#0000ff");
        let entry = format!("[Desktop Entry]\nIcon={}", red.display());
        files.put("shared/applications/absolute.desktop", &entry);
        let shelves = files.shelves("");
        let color = |app_id: &str| middle(&shelves.icon(app_id).unwrap());
        assert_eq!(color("sound"), [0, 0, 255, 255]);
        assert_eq!(color("absolute"), [255, 0, 0, 255]);
        let generic = [0, 255, 0, 255];
        assert_eq!(
            [color("broken"), color("unheard-of"), color("")],
            [generic; 3]
        );
        // Only the system says where a file is, and not a window.
        let path = red.with_extension("");
        assert_eq!(color(path.to_str().unwrap()), generic);
        assert_eq!(color(red.to_str().unwrap()), generic);
        assert_eq!(color("../../elsewhere/red"), generic);
        assert!(Files::new("nothing").shelves("").icon("sound").is_none());
    }

    #[test]
    fn an_icon_keeps_its_shape_and_what_cannot_be_seen_has_no_colour() {
        let files = Files::new("shape");
        // Twice as wide as high, half of it transparent white.
        let picture = RgbaImage::from_fn(200, 100, |x, _| match x {
            ..100 => Rgba([200, 100, 0, 255]),
            _ => Rgba([255, 255, 255, 0]),
        });
        fs::create_dir_all(&files.0).unwrap();
        let path = files.0.join("wide.png");
        picture.save(&path).unwrap();
        let drawing = files.put(
            "wide.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
            <rect width="100" height="100" fill="#c86400"/></svg>"##,
        );
        for path in [path, drawing] {
            for size in [1, 20, 21, 400] {
                let icon = draw(&path, size).unwrap();
                assert_eq!(
                    (icon.size, icon.pixels.len()),
                    (size as i32, (size * size * 4) as usize)
                );
                let is_sound = |pixel: &[u8]| pixel[..3].iter().all(|color| *color <= pixel[3]);
                assert!(
                    icon.pixels.chunks(4).all(is_sound),
                    "{size}: {}",
                    path.display()
                );
            }
            let icon = draw(&path, 20).unwrap();
            let at = |x: usize, y: usize| &icon.pixels[(y * 20 + x) * 4..][..4];
            assert_eq!(at(4, 10), [0, 100, 200, 255]);
            for (x, y) in [(4, 2), (4, 17), (15, 10)] {
                assert_eq!(at(x, y), [0; 4], "{x}, {y} of {}", path.display());
            }
        }
    }
}
