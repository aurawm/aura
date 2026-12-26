//! The picture behind the windows.
//!
//! Reading a large picture can take a second, so a thread does that and nobody waits
//! for it. The thread also brings the picture to the size of the screen. That looks
//! better than what the GPU would make of it, and leaves the GPU with nothing to do
//! but copy pixels.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Instant, SystemTime};

use anyhow::{Context, Result, anyhow};
use image::imageops::{self, FilterType};
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageReader, Rgb, RgbImage};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::ImportMem;
use smithay::output::Output;
use smithay::reexports::calloop::channel::Sender;
use smithay::utils::{Physical, Size};
use tracing::{debug, warn};

use crate::config::{Color, WallpaperMode};
use crate::render::Backdrop;
use crate::state::Aura;

/// In bytes. Most pictures that cover a screen are larger, and nothing that is needed
/// all the time is.
#[cfg(target_env = "gnu")]
const LARGE_BLOCK: libc::c_int = 4 << 20;

/// Everything a wallpaper depends on.
#[derive(Debug, Clone, PartialEq)]
struct Design {
    path: PathBuf,
    /// Tells when there is another picture in the file.
    modified: Option<SystemTime>,
    mode: WallpaperMode,
    /// Shows where the picture does not.
    background: Color,
    size: Size<i32, Physical>,
}

/// The wallpaper of one output.
#[derive(Debug, Default)]
pub struct Wallpaper {
    wanted: Option<Design>,
    is_in_the_making: bool,
    /// What there is to see until the wanted one is ready.
    pub backdrop: Option<Backdrop>,
}

/// A wallpaper that is ready to be shown.
pub struct Painted {
    output: String,
    design: Design,
    pixels: Result<Vec<u8>>,
}

impl Design {
    /// Leaves the work to a thread, which sends the result, whatever that is. Nobody
    /// starts another one before.
    fn order(self, output: String, sender: Sender<Painted>) -> io::Result<()> {
        return_large_blocks();
        let work = move || {
            let start = Instant::now();
            // No file should make the decoder panic, but there are many kinds of files.
            let pixels = catch_unwind(AssertUnwindSafe(|| self.paint())).unwrap_or_else(|_| {
                Err(anyhow!(
                    "cannot make a wallpaper of {}",
                    self.path.display()
                ))
            });
            debug!("made the wallpaper of {output} in {:.0?}", start.elapsed());
            // If this fails aura is about to end.
            let _ = sender.send(Painted {
                output,
                design: self,
                pixels,
            });
        };
        let thread = thread::Builder::new().name("wallpaper".into());
        thread.spawn(work).map(drop)
    }

    fn paint(&self) -> Result<Vec<u8>> {
        let picture = read(&self.path, self.background)
            .with_context(|| format!("cannot use {} as a wallpaper", self.path.display()))?;
        Ok(self.lay_out(picture))
    }

    /// Bytes in the order red, green, blue and alpha that cover the whole screen.
    fn lay_out(&self, picture: RgbImage) -> Vec<u8> {
        let (width, height) = (self.size.w.max(1) as u32, self.size.h.max(1) as u32);
        let picture = self.scaled(picture, width, height);
        let screen = match self.mode {
            WallpaperMode::Tile => RgbImage::from_fn(width, height, |x, y| {
                *picture.get_pixel(x % picture.width(), y % picture.height())
            }),
            _ if picture.dimensions() == (width, height) => picture,
            _ => {
                let mut screen =
                    RgbImage::from_pixel(width, height, Rgb(self.background.on_black()));
                let middle = |whole: u32, part: u32| (i64::from(whole) - i64::from(part)) / 2;
                let x = middle(width, picture.width());
                let y = middle(height, picture.height());
                imageops::replace(&mut screen, &picture, x, y);
                screen
            }
        };
        let opaque = |pixel: &Rgb<u8>| [pixel[0], pixel[1], pixel[2], 0xff];
        screen.pixels().flat_map(opaque).collect()
    }

    fn scaled(&self, picture: RgbImage, width: u32, height: u32) -> RgbImage {
        let (w, h) = picture.dimensions();
        let ratios = [
            f64::from(width) / f64::from(w),
            f64::from(height) / f64::from(h),
        ];
        let length = |length: f64, most: u32| (length.round() as u32).clamp(1, most);
        match self.mode {
            _ if (w, h) == (width, height) => picture,
            WallpaperMode::Center | WallpaperMode::Tile => picture,
            WallpaperMode::Fill => {
                let ratio = ratios[0].max(ratios[1]);
                let shown = [(width, w), (height, h)]
                    .map(|(screen, picture)| length(f64::from(screen) / ratio, picture));
                let (x, y) = ((w - shown[0]) / 2, (h - shown[1]) / 2);
                let part = picture.view(x, y, shown[0], shown[1]);
                imageops::resize(&*part, width, height, FilterType::CatmullRom)
            }
            WallpaperMode::Fit => {
                let ratio = ratios[0].min(ratios[1]);
                let w = length(f64::from(w) * ratio, width);
                let h = length(f64::from(h) * ratio, height);
                imageops::resize(&picture, w, h, FilterType::CatmullRom)
            }
        }
    }
}

/// Reads a picture the right way up, on top of `background` if one can see through it.
fn read(path: &Path, background: Color) -> Result<RgbImage> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    // Cameras do not turn the picture but write down how they were held.
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    if !picture.color().has_alpha() {
        return Ok(picture.into_rgb8());
    }
    let picture = picture.into_rgba8();
    let background = background.on_black().map(u32::from);
    let mut opaque = RgbImage::new(picture.width(), picture.height());
    for (to, from) in opaque.pixels_mut().zip(picture.pixels()) {
        let alpha = u32::from(from[3]);
        for i in 0..3 {
            let mixed = u32::from(from[i]) * alpha + background[i] * (255 - alpha);
            to[i] = ((mixed + 127) / 255) as u8;
        }
    }
    Ok(opaque)
}

/// Where a path from the configuration leads. `base` is the directory of that file.
fn locate(path: &str, home: Option<PathBuf>, base: &Path) -> PathBuf {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => base.join(path),
    }
}

impl Aura {
    /// Has to be called when an output or the configuration changes. The wallpaper
    /// follows once it is ready.
    pub fn choose_wallpaper(&mut self, output: &Output) {
        let name = output.name();
        let theme = &self.config.theme;
        let own = self.config.output.get(&name);
        let path = own.and_then(|own| own.wallpaper.as_ref());
        let path = path.unwrap_or(&theme.wallpaper);
        let size = output.current_mode().map(|mode| mode.size);
        let design = size.filter(|_| !path.is_empty()).map(|size| {
            let path = locate(path, std::env::home_dir(), self.config_directory());
            Design {
                modified: path.metadata().and_then(|file| file.modified()).ok(),
                path,
                mode: theme.wallpaper_mode,
                background: theme.background,
                size: output.current_transform().transform_size(size),
            }
        });
        let wallpaper = self.wallpapers.entry(name).or_default();
        if wallpaper.wanted == design {
            return;
        }
        wallpaper.wanted = design;
        if wallpaper.wanted.is_none() {
            wallpaper.backdrop = None;
            self.needs_redraw = true;
        }
        self.make_wallpaper(output.name());
    }

    /// Only one at a time for each output, whose size may change with every frame.
    fn make_wallpaper(&mut self, output: String) {
        if let Some(wallpaper) = self.wallpapers.get_mut(&output)
            && let Some(design) = &wallpaper.wanted
            && !wallpaper.is_in_the_making
        {
            match design.clone().order(output, self.painter.clone()) {
                Ok(()) => wallpaper.is_in_the_making = true,
                Err(err) => {
                    warn!("cannot make a wallpaper: {err}");
                    // Whoever chooses the same one again wants another try.
                    wallpaper.wanted = None;
                    wallpaper.backdrop = None;
                    self.needs_redraw = true;
                }
            }
        }
    }

    /// Has to be called when an output goes away. It may come back before a thread that
    /// works for it is done, so that one is not forgotten.
    pub fn take_down_wallpaper(&mut self, output: &Output) {
        if let Some(wallpaper) = self.wallpapers.get_mut(&output.name()) {
            wallpaper.wanted = None;
            wallpaper.backdrop = None;
        }
    }

    pub fn hang_wallpaper(&mut self, painted: Painted) {
        let Painted {
            output,
            design,
            pixels,
        } = painted;
        let Some(wallpaper) = self.wallpapers.get_mut(&output) else {
            return;
        };
        wallpaper.is_in_the_making = false;
        if wallpaper.wanted.as_ref() != Some(&design) {
            return self.make_wallpaper(output);
        }
        let backdrop = pixels.and_then(|pixels| {
            let size = Size::from((design.size.w, design.size.h));
            let renderer = self.backend.renderer();
            let texture = renderer.import_memory(&pixels, Fourcc::Abgr8888, size, false)?;
            Ok(Backdrop::new(texture))
        });
        wallpaper.backdrop = backdrop.map_err(|err| warn!("{err:#}")).ok();
        self.needs_redraw = true;
    }
}

/// Has glibc give large blocks of memory back to the system as soon as they are free.
/// Otherwise it keeps what the threads used for their pictures, just in case.
fn return_large_blocks() {
    #[cfg(target_env = "gnu")]
    // SAFETY: these are valid settings, which can be changed at any time.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, LARGE_BLOCK);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 2 * LARGE_BLOCK);
    }
}

#[cfg(test)]
mod tests {
    use smithay::reexports::calloop::channel;

    use super::*;

    const BACKGROUND: [u8; 3] = [10, 20, 30];

    /// The colours of a wallpaper, by row.
    fn paint(mode: WallpaperMode, picture: RgbImage, size: (i32, i32)) -> Vec<Vec<[u8; 3]>> {
        let design = Design {
            path: PathBuf::new(),
            modified: None,
            mode,
            background: "#0a141e".parse().unwrap(),
            size: size.into(),
        };
        let pixels = design.lay_out(picture);
        assert_eq!(pixels.len(), (size.0 * size.1 * 4) as usize);
        assert!(pixels.chunks(4).all(|pixel| pixel[3] == 0xff));
        let rows = pixels.chunks(size.0 as usize * 4);
        rows.map(|row| row.chunks(4).map(|p| [p[0], p[1], p[2]]).collect())
            .collect()
    }

    /// Red on the left, green in the middle and blue on the right, `size` px each.
    fn stripes(size: u32) -> RgbImage {
        RgbImage::from_fn(3 * size, size, |x, _| {
            let mut color = Rgb([0; 3]);
            color[(x / size) as usize] = 200;
            color
        })
    }

    #[test]
    fn a_wallpaper_that_fills_the_screen_is_cut_and_not_distorted() {
        // As high as the picture, so only the middle is left.
        let rows = paint(WallpaperMode::Fill, stripes(20), (20, 20));
        assert!(rows.iter().flatten().all(|color| *color == [0, 200, 0]));
        // Also if it has to be larger or smaller.
        for size in [7, 20, 90] {
            let rows = paint(WallpaperMode::Fill, stripes(20), (size, size));
            let middle = size as usize / 2;
            assert_eq!(rows[middle][middle], [0, 200, 0]);
            assert!(rows.iter().flatten().all(|color| *color != BACKGROUND));
        }
    }

    #[test]
    fn a_wallpaper_that_fits_shows_all_of_it_and_the_background() {
        let rows = paint(WallpaperMode::Fit, stripes(20), (30, 30));
        assert_eq!(rows[0], vec![BACKGROUND; 30]);
        assert_eq!(rows[9], vec![BACKGROUND; 30]);
        assert_eq!(rows[20], vec![BACKGROUND; 30]);
        let middle = &rows[15];
        assert_eq!(
            [middle[2], middle[15], middle[27]],
            [[200, 0, 0], [0, 200, 0], [0, 0, 200]]
        );
    }

    #[test]
    fn a_wallpaper_can_keep_its_size() {
        let rows = paint(WallpaperMode::Center, stripes(2), (10, 4));
        assert_eq!(rows[0], vec![BACKGROUND; 10]);
        assert_eq!(rows[1][1..4], [BACKGROUND, [200, 0, 0], [200, 0, 0]]);
        // Larger than the screen, it is the middle that shows.
        let rows = paint(WallpaperMode::Center, stripes(20), (2, 2));
        assert!(rows.iter().flatten().all(|color| *color == [0, 200, 0]));
        let rows = paint(WallpaperMode::Tile, stripes(1), (7, 2));
        let [red, green, blue] = [[200, 0, 0], [0, 200, 0], [0, 0, 200]];
        assert_eq!(rows, [[red, green, blue, red, green, blue, red]; 2]);
    }

    #[test]
    fn odd_sizes_do_no_harm() {
        for mode in [
            WallpaperMode::Fill,
            WallpaperMode::Fit,
            WallpaperMode::Center,
            WallpaperMode::Tile,
        ] {
            for picture in [(1, 1), (1, 900), (900, 1), (33, 17)] {
                for size in [(1, 1), (1, 300), (300, 1), (64, 48)] {
                    paint(mode, RgbImage::new(picture.0, picture.1), size);
                }
            }
        }
    }

    #[test]
    fn a_thread_always_says_that_it_is_done() {
        let file = std::env::temp_dir().join(format!("aura-order-{}.png", std::process::id()));
        RgbImage::new(1, 1).save(&file).unwrap();
        let ordered = |path: &Path, side: i32| {
            let design = Design {
                path: path.to_owned(),
                modified: None,
                mode: WallpaperMode::Center,
                background: "#000000".parse().unwrap(),
                size: (side, side).into(),
            };
            let (sender, results) = channel::channel();
            design.order("A".into(), sender).unwrap();
            results.recv().expect("an answer").pixels
        };
        assert_eq!(ordered(&file, 2).unwrap().len(), 16);
        assert!(ordered(Path::new("/there/is/no.png"), 2).is_err());
        // More than fits into any memory, which panics.
        assert!(ordered(&file, i32::MAX).is_err());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_picture_one_can_see_through_shows_the_background() {
        let file = std::env::temp_dir().join(format!("aura-wallpaper-{}.png", std::process::id()));
        let half = |x, _| image::Rgba([255, 255, 255, [0, 128, 255][x as usize]]);
        image::RgbaImage::from_fn(3, 1, half).save(&file).unwrap();
        let picture = read(&file, "#000000".parse().unwrap());
        std::fs::remove_file(&file).unwrap();
        let colors: Vec<_> = picture.unwrap().pixels().map(|pixel| pixel[0]).collect();
        assert_eq!(colors, [0, 128, 255]);
        assert!(read(&file, "#000000".parse().unwrap()).is_err());
    }

    #[test]
    fn paths_can_start_at_home_or_next_to_the_configuration() {
        let locate = |path, home: Option<&str>| {
            locate(path, home.map(PathBuf::from), Path::new("/etc/aura"))
        };
        let home = Some("/home/me");
        assert_eq!(locate("~/a b.jpg", home), Path::new("/home/me/a b.jpg"));
        assert_eq!(locate("/x/y.png", home), Path::new("/x/y.png"));
        assert_eq!(locate("y.png", home), Path::new("/etc/aura/y.png"));
        assert_eq!(locate("~/y.png", None), Path::new("/etc/aura/~/y.png"));
    }
}
