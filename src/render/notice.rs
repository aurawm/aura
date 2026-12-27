//! A slip of paper with a message from aura, in front of everything else.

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
use smithay::utils::{Physical, Point, Transform};
use tracing::warn;

use super::strip::{dip, rounded};
use super::{FOCUS_SPEED, SceneElement};
use crate::config::{Color, Theme};
use crate::geom::Rect;

/// Space around the text, between the slip and the edge of the screen, and the width of
/// the text at most, in px.
const PADDING: f64 = 14.0;
const MARGIN: f64 = 12.0;
const MAX_WIDTH: f64 = 640.0;
const BORDER: f64 = 2.0;
/// No message is that long, but it may repeat what somebody has typed. In characters.
const MAX_TEXT: usize = 600;
const OPACITY: f64 = 0.96;

/// Everything the picture depends on.
#[derive(Debug, Clone, PartialEq)]
struct Design {
    text: String,
    /// How wide the text may get, in physical px.
    room: i32,
    scale: f64,
    radius: f64,
    /// Background, text and border.
    colors: [Color; 3],
    font: String,
}

/// It keeps its last picture while it goes away.
#[derive(Default)]
pub struct Slip {
    design: Option<Design>,
    picture: Option<(MemoryRenderBuffer, i32)>,
    /// 1 once it is there.
    presence: f64,
}

impl Slip {
    pub fn animate(&mut self, is_wanted: bool, dt: f64) -> bool {
        let target = f64::from(u8::from(is_wanted));
        self.presence += (target - self.presence) * (1.0 - (-FOCUS_SPEED * dt).exp());
        if (target - self.presence).abs() < 0.01 {
            self.presence = target;
        }
        self.presence != target
    }

    /// Shows it at the top of a screen, below the bars. `usable` is what those leave,
    /// relative to the output.
    pub fn elements(
        &mut self,
        renderer: &mut GlesRenderer,
        text: Option<&str>,
        usable: Rect,
        scale: f64,
        theme: &Theme,
    ) -> Option<SceneElement> {
        if let Some(text) = text {
            let room = (usable.w - 2.0 * (MARGIN + PADDING)).clamp(1.0, MAX_WIDTH);
            let design = Design {
                text: text.to_owned(),
                room: (room * scale) as i32,
                scale,
                radius: f64::from(theme.corner_radius).min(PADDING),
                colors: [theme.background, theme.text, theme.alert],
                font: theme.font.clone(),
            };
            if self.design.as_ref() != Some(&design) {
                self.picture = design.picture();
                self.design = Some(design);
            }
        }
        let (picture, width) = self.picture.as_ref().filter(|_| self.presence > 0.0)?;
        let at: Point<i32, Physical> = (
            (usable.center().x * scale - f64::from(*width) * 0.5).round() as i32,
            ((usable.y + MARGIN) * scale).round() as i32,
        )
            .into();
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

impl Design {
    fn picture(&self) -> Option<(MemoryRenderBuffer, i32)> {
        let (pixels, size) = (self.paint())
            .inspect_err(|err| warn!("cannot draw a message: {err:#}"))
            .ok()?;
        let buffer = MemoryRenderBuffer::from_slice(
            &pixels,
            Fourcc::Argb8888,
            size,
            1,
            Transform::Normal,
            None,
        );
        Some((buffer, size.0))
    }

    fn paint(&self) -> Result<(Vec<u8>, (i32, i32))> {
        let create = |w, h| cairo::ImageSurface::create(cairo::Format::ARgb32, w, h);
        // Without a picture nobody knows how large the text is.
        let (_, (w, h)) = self.write(&create(1, 1)?)?;
        let around = 2.0 * PADDING * self.scale;
        let size = (
            (f64::from(w) + around).ceil() as i32,
            (f64::from(h) + around).ceil() as i32,
        );
        let mut image = create(size.0, size.1)?;
        let cr = cairo::Context::new(&image)?;
        let [background, _, border] = self.colors;
        let line = (BORDER * self.scale).round().max(1.0);
        let outside = (f64::from(size.0) - line, f64::from(size.1) - line);
        let half = line * 0.5;
        rounded(&cr, (half, half), outside, self.radius * self.scale);
        dip(&cr, background, 1.0);
        cr.fill_preserve()?;
        dip(&cr, border, 1.0);
        cr.set_line_width(line);
        cr.stroke()?;
        drop(cr);
        drop(self.write(&image)?);
        image.flush();
        Ok((image.data()?.to_vec(), size))
    }

    /// Writes the text and returns how large it is.
    fn write(&self, image: &cairo::ImageSurface) -> Result<(pango::Layout, (i32, i32))> {
        let cr = cairo::Context::new(image)?;
        let layout = pangocairo::functions::create_layout(&cr);
        pangocairo::functions::context_set_resolution(&layout.context(), 96.0 * self.scale);
        layout.set_font_description(Some(&pango::FontDescription::from_string(&self.font)));
        // Pango panics at a NUL.
        let text = self.text.chars().filter(|c| *c != '\0');
        let text: String = text.take(MAX_TEXT).collect();
        let title = text.find('\n').unwrap_or(text.len());
        let mut bold = pango::AttrInt::new_weight(pango::Weight::Bold);
        bold.set_end_index(title as u32);
        let attributes = pango::AttrList::new();
        attributes.insert(bold);
        layout.set_attributes(Some(&attributes));
        layout.set_text(&text);
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_width(self.room * pango::SCALE);
        // It is only as wide as it has to be, wherever its lines end.
        let (ink, logical) = layout.pixel_extents();
        layout.set_width(logical.width().max(ink.width()) * pango::SCALE);
        dip(&cr, self.colors[1], 1.0);
        cr.move_to(PADDING * self.scale, PADDING * self.scale);
        pangocairo::functions::show_layout(&cr, &layout);
        let size = layout.pixel_size();
        Ok((layout, size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(text: &str, room: i32, scale: f64) -> (Vec<u8>, (i32, i32)) {
        let theme = Theme::default();
        let design = Design {
            text: text.into(),
            room,
            scale,
            radius: 12.0,
            colors: [theme.background, theme.text, theme.alert],
            font: theme.font,
        };
        design.paint().unwrap()
    }

    #[test]
    fn a_message_is_as_large_as_its_text() {
        let (pixels, (w, h)) = paint("short", 640, 1.0);
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        assert!(w < 200, "{w}");
        let (_, twice) = paint("short", 1280, 2.0);
        assert!((twice.0 - 2 * w).abs() <= 8 && (twice.1 - 2 * h).abs() <= 8);
        let (_, more) = paint(&"word ".repeat(100), 640, 1.0);
        assert!(more.0 <= 640 + 28 && more.1 > 3 * h, "{more:?}");
    }

    #[test]
    fn any_text_can_be_shown_in_any_room() {
        let long = "x".repeat(100_000);
        for text in ["", "\n", "a\0b\n端末 🦀 שלום", &long] {
            for room in [1, 60, 640] {
                paint(text, room, 1.0);
            }
        }
    }
}
