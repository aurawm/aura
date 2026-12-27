//! The list of windows to choose from, in the middle of the screen.

use anyhow::Result;
use pangocairo::cairo;
use pangocairo::pango;
use smithay::backend::renderer::gles::GlesRenderer;

use super::SceneElement;
use super::paper::{Design, Paper, cover};
use super::strip::{dip, rounded};
use crate::config::{Color, Theme};
use crate::geom::{Rect, Vec2, vec2};

/// Around the rows, and around what is written in one, in px.
const MARGIN: f64 = 8.0;
const PADDING: f64 = 10.0;
/// The height of a row, and the width of the list at most, in px.
const ROW: f64 = 34.0;
const MAX_WIDTH: f64 = 560.0;
/// How much of the screen it may cover at most, from top to bottom.
const SHARE: f64 = 0.8;
/// How much of its row what stands on the right may take, and its opacity.
const ASIDE: f64 = 0.4;
const FAINT: f64 = 0.6;
/// No title is that long, but clients can make them so. In characters.
const MAX_TITLE: usize = 300;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub title: String,
    /// Which program it is and where, on the right.
    pub aside: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    rows: Vec<Row>,
    chosen: usize,
    /// In physical px.
    width: f64,
    scale: f64,
    radius: f64,
    /// Background, the chosen row, text and border.
    colors: [Color; 4],
    font: String,
}

#[derive(Default)]
pub struct List {
    /// What it shows, and which row is the chosen one.
    contents: Option<(Vec<Row>, usize)>,
    paper: Paper<Table>,
}

impl List {
    pub fn show(&mut self, rows: Vec<Row>, chosen: usize) {
        self.contents = Some((rows, chosen));
    }

    /// Lets it come and go by `dt` seconds and returns whether it still does.
    pub fn animate(&mut self, is_wanted: bool, dt: f64) -> bool {
        self.paper.animate(is_wanted, dt)
    }

    /// `usable` is what bars leave of the screen, relative to the output.
    pub fn elements(
        &mut self,
        renderer: &mut GlesRenderer,
        usable: Rect,
        scale: f64,
        theme: &Theme,
    ) -> Option<SceneElement> {
        if let Some((rows, chosen)) = self.contents.take() {
            let room = ((usable.h * SHARE - 2.0 * MARGIN) / ROW).max(1.0) as usize;
            let seen = part(rows.len(), chosen, room);
            let [first, _] = theme.border_focused;
            self.paper.write(Table {
                chosen: chosen - seen.start,
                rows: rows[seen].to_vec(),
                width: (usable.w - 2.0 * MARGIN).clamp(1.0, MAX_WIDTH) * scale,
                scale,
                radius: theme.corner_radius.into(),
                colors: [theme.background, theme.tab, theme.text, first],
                font: theme.font.clone(),
            });
        }
        let place = |size: Vec2| {
            let middle = usable.center();
            vec2(middle.x * scale, middle.y * scale) - size * 0.5
        };
        self.paper.element(renderer, place, scale)
    }
}

/// Which rows to show if there is only room for some of them: those around the chosen one.
fn part(rows: usize, chosen: usize, room: usize) -> std::ops::Range<usize> {
    let room = room.min(rows);
    let start = chosen.saturating_sub(room / 2).min(rows - room);
    start..start + room
}

impl Design for Table {
    fn paint(&self) -> Result<(Vec<u8>, (i32, i32))> {
        let row = (ROW * self.scale).round();
        let margin = (MARGIN * self.scale).round();
        let size = (
            self.width.ceil() as i32,
            (row * self.rows.len() as f64 + 2.0 * margin) as i32,
        );
        let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, size.0, size.1)?;
        let cr = cairo::Context::new(&image)?;
        let [background, mark, text, border] = self.colors;
        cover(&cr, size, self.scale, self.radius, [background, border])?;
        let width = f64::from(size.0) - 2.0 * margin;
        for (index, Row { title, aside }) in self.rows.iter().enumerate() {
            let top = margin + row * index as f64;
            if index == self.chosen {
                let radius = (self.radius - MARGIN).max(3.0) * self.scale;
                rounded(&cr, (margin, top), (width, row), radius);
                dip(&cr, mark, 1.0);
                cr.fill()?;
            }
            let padding = PADDING * self.scale;
            let inside = (width - 2.0 * padding).max(1.0);
            let write = |text: &str, room: f64, dots: pango::EllipsizeMode| {
                let layout = self.lay_out(&cr, text, room, dots);
                let (w, h) = layout.pixel_size();
                let y = top + ((row - f64::from(h)) * 0.5).round();
                (layout, f64::from(w), y)
            };
            let (layout, taken, y) = write(aside, inside * ASIDE, pango::EllipsizeMode::Middle);
            dip(&cr, text, FAINT);
            cr.move_to(margin + padding + inside - taken, y);
            pangocairo::functions::show_layout(&cr, &layout);
            let (layout, _, y) = write(title, inside - taken - padding, pango::EllipsizeMode::End);
            dip(&cr, text, 1.0);
            cr.move_to(margin + padding, y);
            pangocairo::functions::show_layout(&cr, &layout);
        }
        drop(cr);
        image.flush();
        Ok((image.data()?.to_vec(), size))
    }
}

impl Table {
    /// One line of text, with `dots` in it if there is no room for all of it.
    fn lay_out(
        &self,
        cr: &cairo::Context,
        text: &str,
        room: f64,
        dots: pango::EllipsizeMode,
    ) -> pango::Layout {
        let layout = pangocairo::functions::create_layout(cr);
        pangocairo::functions::context_set_resolution(&layout.context(), 96.0 * self.scale);
        layout.set_font_description(Some(&pango::FontDescription::from_string(&self.font)));
        layout.set_single_paragraph_mode(true);
        // Pango panics at a NUL.
        let text: String = (text.chars().filter(|c| *c != '\0'))
            .take(MAX_TITLE)
            .collect();
        layout.set_text(&text);
        layout.set_ellipsize(dots);
        layout.set_width(room.max(1.0) as i32 * pango::SCALE);
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_row_can_always_be_seen() {
        for rows in 1..30 {
            for room in 1..12 {
                for chosen in 0..rows {
                    let seen = part(rows, chosen, room);
                    assert_eq!(seen.len(), room.min(rows));
                    assert!(seen.contains(&chosen) && seen.end <= rows);
                }
            }
        }
    }

    #[test]
    fn any_title_can_be_shown_at_any_width() {
        let long = "x".repeat(100_000);
        for title in ["", "a\0b\nc", "端末 🦀 שלום", &long] {
            for width in [1.0, 40.0, 560.0] {
                let row = Row {
                    title: title.into(),
                    aside: title.into(),
                };
                let theme = Theme::default();
                let table = Table {
                    rows: vec![row; 3],
                    chosen: 1,
                    width,
                    scale: 1.0,
                    radius: 12.0,
                    colors: [theme.background, theme.tab, theme.text, theme.alert],
                    font: theme.font,
                };
                let (pixels, (w, h)) = table.paint().unwrap();
                assert_eq!(pixels.len(), (w * h * 4) as usize);
            }
        }
    }
}
