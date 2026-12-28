//! A sheet of paper that aura writes something on, in front of everything else.

use anyhow::Result;
use pangocairo::cairo;
use pangocairo::pango;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::memory::{
    MemoryRenderBuffer, MemoryRenderBufferRenderElement,
};
use smithay::backend::renderer::element::utils::RescaleRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Physical, Point, Size, Transform};
use tracing::warn;

use super::strip::{dip, rounded};
use super::{FOCUS_SPEED, SceneElement};
use crate::config::Color;
use crate::geom::Vec2;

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

/// One line of text, with `dots` in it if there is no room for all of it.
pub fn write_line(
    cr: &cairo::Context,
    text: &str,
    room: f64,
    dots: pango::EllipsizeMode,
    font: &str,
    scale: f64,
) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    pangocairo::functions::context_set_resolution(&layout.context(), 96.0 * scale);
    layout.set_font_description(Some(&pango::FontDescription::from_string(font)));
    layout.set_single_paragraph_mode(true);
    // Pango panics at a NUL.
    let text = text.chars().filter(|c| *c != '\0');
    layout.set_text(&text.take(MAX_LINE).collect::<String>());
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
        let target = f64::from(u8::from(is_wanted));
        self.presence += (target - self.presence) * (1.0 - (-FOCUS_SPEED * dt).exp());
        if (target - self.presence).abs() < 0.01 {
            self.presence = target;
        }
        self.presence != target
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
        let element = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            at.to_f64(),
            picture,
            alpha,
            None,
            None,
            Kind::Unspecified,
        );
        match element {
            // The picture has the right size already, and would get larger again.
            Ok(element) => {
                Some(RescaleRenderElement::from_element(element, at, 1.0 / scale).into())
            }
            Err(err) => {
                warn!("cannot draw a message: {err}");
                None
            }
        }
    }
}
