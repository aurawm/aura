//! A sheet of paper that aura writes something on, in front of everything else.

use anyhow::Result;
use pangocairo::cairo;
use pangocairo::pango;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Physical, Point, Size, Transform};
use tracing::warn;

use super::strip::{dip, rounded};
use super::{FOCUS_SPEED, SceneElement, as_painted};
use crate::config::Color;
use crate::geom::{Vec2, ease};

pub const OPACITY: f64 = 0.96;
/// In px.
const BORDER: f64 = 2.0;
/// No line is that long, but clients can make them so. In characters.
const MAX_LINE: usize = 300;

/// Everything that a picture depends on.
pub trait Design: PartialEq {
    /// Its pixels, premultiplied, and how many there are across and down.
    fn paint(&self) -> Result<(Vec<u8>, (i32, i32))>;
}

/// Draws a picture of some size on nothing, and returns its pixels as in [`Design::paint`].
pub fn painted(
    size: (i32, i32),
    draw: impl FnOnce(&cairo::Context) -> Result<()>,
) -> Result<Vec<u8>> {
    let mut image = empty(size)?;
    let cr = cairo::Context::new(&image)?;
    draw(&cr)?;
    drop(cr);
    image.flush();
    Ok(image.data()?.to_vec())
}

/// Something to find out with how large a text is, before there is a picture.
pub fn ruler() -> Result<cairo::Context> {
    Ok(cairo::Context::new(&empty((1, 1))?)?)
}

fn empty((width, height): (i32, i32)) -> Result<cairo::ImageSurface> {
    let format = cairo::Format::ARgb32;
    Ok(cairo::ImageSurface::create(format, width, height)?)
}

/// Covers a picture with the paper itself. The colours are those of the background and the
/// border.
pub fn cover(
    cr: &cairo::Context,
    size: (i32, i32),
    scale: f64,
    radius: f64,
    [background, border]: [Color; 2],
) -> Result<()> {
    let line = (BORDER * scale).round().max(1.0);
    let outside = (f64::from(size.0) - line, f64::from(size.1) - line);
    let half = line * 0.5;
    rounded(cr, (half, half), outside, radius * scale);
    dip(cr, background, 1.0);
    cr.fill_preserve()?;
    dip(cr, border, 1.0);
    cr.set_line_width(line);
    cr.stroke()?;
    Ok(())
}

/// Something to write text with, in a font of the configuration.
pub fn layout_for(cr: &cairo::Context, font: &str, scale: f64) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    pangocairo::functions::context_set_resolution(&layout.context(), 96.0 * scale);
    layout.set_font_description(Some(&pango::FontDescription::from_string(font)));
    layout
}

/// What programs say, up to so many characters. Pango panics at a NUL.
pub fn writable(text: &str, most: usize) -> String {
    text.chars().filter(|c| *c != '\0').take(most).collect()
}

/// One line of text, with `dots` in it if there is no room for all of it.
pub fn write_line(
    cr: &cairo::Context,
    text: &str,
    room: f64,
    dots: pango::EllipsizeMode,
    font: &str,
    scale: f64,
) -> pango::Layout {
    let layout = layout_for(cr, font, scale);
    layout.set_single_paragraph_mode(true);
    layout.set_text(&writable(text, MAX_LINE));
    layout.set_ellipsize(dots);
    layout.set_width(room.max(1.0) as i32 * pango::SCALE);
    layout
}

/// It keeps its last picture while it goes away.
pub struct Paper<D> {
    design: Option<D>,
    picture: Option<(MemoryRenderBuffer, Size<i32, Physical>)>,
    /// 1 once it is there.
    presence: f64,
}

impl<D> Default for Paper<D> {
    fn default() -> Self {
        Self {
            design: None,
            picture: None,
            presence: 0.0,
        }
    }
}

impl<D: Design> Paper<D> {
    /// Lets it come and go by `dt` seconds and returns whether it still does.
    pub fn animate(&mut self, is_wanted: bool, dt: f64) -> bool {
        ease(&mut self.presence, is_wanted, FOCUS_SPEED, dt)
    }

    /// How much of it is there, from 0 to 1.
    pub fn presence(&self) -> f64 {
        self.presence
    }

    pub fn write(&mut self, design: D) {
        if self.design.as_ref() == Some(&design) {
            return;
        }
        let painted = design
            .paint()
            .inspect_err(|err| warn!("cannot draw a message: {err:#}"));
        self.picture = painted.ok().map(|(pixels, size)| {
            let format = Fourcc::Argb8888;
            let buffer =
                MemoryRenderBuffer::from_slice(&pixels, format, size, 1, Transform::Normal, None);
            (buffer, size.into())
        });
        self.design = Some(design);
    }

    /// `place` says where its corner is if it has some size, both in physical px.
    pub fn element(
        &self,
        renderer: &mut GlesRenderer,
        place: impl FnOnce(Vec2) -> Vec2,
        scale: f64,
    ) -> Option<SceneElement> {
        let (picture, size) = self.picture.as_ref().filter(|_| self.presence > 0.0)?;
        let at = place(Vec2 {
            x: size.w.into(),
            y: size.h.into(),
        });
        let at: Point<i32, Physical> = (at.x.round() as i32, at.y.round() as i32).into();
        let alpha = Some((self.presence * OPACITY) as f32);
        as_painted(renderer, picture, at, alpha, scale, Kind::Unspecified)
    }
}
