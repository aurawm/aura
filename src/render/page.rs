//! The page that says what the keys do, in the middle of the screen.

use anyhow::Result;
use pangocairo::cairo;
use pangocairo::pango::EllipsizeMode;
use smithay::backend::renderer::gles::GlesRenderer;

use super::SceneElement;
use super::paper::{Design, Paper, cover, write_line};
use super::strip::dip;
use crate::config::{Color, Theme};
use crate::geom::{Rect, Vec2};

/// Around everything, between two columns, and between keys and what they do, in px.
const MARGIN: f64 = 22.0;
const GUTTER: f64 = 36.0;
const GAP: f64 = 16.0;
/// The height of a line, in px.
const LINE: f64 = 25.0;
/// No column is wider than this, in px. Commands can be long.
const MAX_KEYS: f64 = 260.0;
const MAX_PURPOSE: f64 = 330.0;
/// How much of a column the keys may take on a narrow screen.
const KEYS: f64 = 0.6;
/// How much of the screen it may cover at most, from top to bottom and across.
const SHARE: f64 = 0.9;

/// Some keys and what they do.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub keys: String,
    pub purpose: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    entries: Vec<Entry>,
    /// How large it can get, in physical px.
    room: Vec2,
    scale: f64,
    radius: f64,
    /// Background, keys, text and border.
    colors: [Color; 4],
    font: String,
}

pub type Page = Paper<Card>;

impl Page {
    /// `usable` is what bars leave of the screen, relative to the output.
    pub fn elements(
        &mut self,
        renderer: &mut GlesRenderer,
        entries: Option<Vec<Entry>>,
        usable: Rect,
        scale: f64,
        theme: &Theme,
    ) -> Option<SceneElement> {
        if let Some(entries) = entries {
            let [first, _] = theme.border_focused;
            self.write(Card {
                entries,
                room: usable.size() * (SHARE * scale),
                scale,
                radius: theme.corner_radius.into(),
                colors: [theme.background, first, theme.text, first],
                font: theme.font.clone(),
            });
        }
        let place = |size: Vec2| (usable.center() * scale) - size * 0.5;
        self.element(renderer, place, scale)
    }
}

impl Design for Card {
    fn paint(&self) -> Result<(Vec<u8>, (i32, i32))> {
        let create = |w, h| cairo::ImageSurface::create(cairo::Format::ARgb32, w, h);
        let [margin, gutter, gap] = [MARGIN, GUTTER, GAP].map(|it| (it * self.scale).round());
        let line = (LINE * self.scale).round();
        let line_of = |cr: &cairo::Context, text: &str, room: f64| {
            write_line(cr, text, room, EllipsizeMode::End, &self.font, self.scale)
        };

        // As few columns as possible, and each as wide as what is in it.
        let lines = (((self.room.y - 2.0 * margin) / line) as usize).max(1);
        let lines = self
            .entries
            .len()
            .div_ceil(self.entries.len().div_ceil(lines).max(1));
        let ruler = cairo::Context::new(&create(1, 1)?)?;
        let widest = |entries: &[Entry], text: fn(&Entry) -> &str, limit: f64| {
            let limit = limit * self.scale;
            let widths = entries.iter().map(|entry| {
                let (width, _) = line_of(&ruler, text(entry), limit).pixel_size();
                f64::from(width)
            });
            widths.fold(1.0, f64::max).min(limit)
        };
        let columns = self.entries.chunks(lines.max(1));
        let around = 2.0 * margin + (columns.len().max(1) - 1) as f64 * gutter;
        let share = (self.room.x - around) / columns.len().max(1) as f64;
        let max_keys = MAX_KEYS.min((share * KEYS - gap) / self.scale);
        let mut columns: Vec<_> = columns
            .map(|entries| {
                let keys = widest(entries, |entry| &entry.keys, max_keys);
                (
                    entries,
                    keys,
                    widest(entries, |it| &it.purpose, MAX_PURPOSE),
                )
            })
            .collect();
        // If there is not enough room, the keys are what one has to see.
        let keys: f64 = columns.iter().map(|(_, keys, _)| keys + gap).sum();
        let purposes: f64 = columns.iter().map(|(.., purpose)| purpose).sum();
        let share = ((self.room.x - around - keys) / purposes).clamp(0.0, 1.0);
        for (.., purpose) in &mut columns {
            *purpose *= share;
        }

        let size = (
            (around + keys + purposes * share).ceil().max(1.0) as i32,
            (lines as f64 * line + 2.0 * margin).ceil() as i32,
        );
        let mut image = create(size.0, size.1)?;
        let cr = cairo::Context::new(&image)?;
        let [background, accent, text, border] = self.colors;
        cover(&cr, size, self.scale, self.radius, [background, border])?;
        let mut left = margin;
        for (entries, keys, purpose) in columns {
            for (index, entry) in entries.iter().enumerate() {
                let top = margin + index as f64 * line;
                for (what, x, room, color) in [
                    (&entry.keys, left, keys, accent),
                    (&entry.purpose, left + keys + gap, purpose, text),
                ] {
                    let layout = line_of(&cr, what, room);
                    let (_, height) = layout.pixel_size();
                    dip(&cr, color, 1.0);
                    cr.move_to(x, top + ((line - f64::from(height)) * 0.5).round());
                    pangocairo::functions::show_layout(&cr, &layout);
                }
            }
            left += keys + gap + purpose + gutter;
        }
        drop(cr);
        image.flush();
        Ok((image.data()?.to_vec(), size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vec2;

    fn paint(count: usize, text: &str, room: Vec2, scale: f64) -> (i32, i32) {
        let theme = Theme::default();
        let entry = Entry {
            keys: text.into(),
            purpose: text.into(),
        };
        let card = Card {
            entries: vec![entry; count],
            room: room * scale,
            scale,
            radius: 12.0,
            colors: [theme.background, theme.tab, theme.text, theme.alert],
            font: theme.font,
        };
        let (pixels, (w, h)) = card.paint().unwrap();
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        (w, h)
    }

    #[test]
    fn it_gets_another_column_when_it_is_too_long_for_the_screen() {
        let room = vec2(1440.0, 780.0);
        let (narrow, _) = paint(10, "some keys", room, 1.0);
        let (wide, high) = paint(50, "some keys", room, 1.0);
        assert!(
            wide > 2 * narrow - 40 && f64::from(high) <= room.y,
            "{wide}x{high}"
        );
        let (twice, _) = paint(50, "some keys", room, 2.0);
        assert!((twice - 2 * wide).abs() < 40, "{twice} is not twice {wide}");
    }

    #[test]
    fn whatever_is_bound_fits_on_the_screen() {
        let long = "x".repeat(10_000);
        for text in ["", "a\0b\nc", "端末 🦀", &long] {
            for room in [vec2(1440.0, 780.0), vec2(700.0, 500.0), vec2(1150.0, 640.0)] {
                let (w, h) = paint(45, text, room, 1.0);
                assert!(f64::from(w) <= room.x + 1.0, "{w} is wider than {room:?}");
                assert!(f64::from(h) <= room.y + 1.0, "{h} is higher than {room:?}");
            }
        }
    }
}
