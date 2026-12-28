//! The list of windows to choose from, in the middle of the screen: a picture of each, and
//! below that what it is called.
//!
//! What is written stands on paper. The pictures are in front of that, and are as alive as
//! the windows themselves.

use std::ops::Range;

use anyhow::Result;
use pangocairo::cairo;
use pangocairo::pango;
use smithay::backend::renderer::gles::GlesRenderer;

use super::SceneElement;
use super::paper::{Design, Paper, cover, write_line};
use super::strip::dip;
use crate::config::{Color, Theme};
use crate::geom::{Rect, Vec2, vec2};
use crate::shell::WindowId;

/// Around all cards, and around what is on one, in px.
const MARGIN: f64 = 12.0;
const PADDING: f64 = 10.0;
/// The height of a line, and the space above the first one, in px.
const LINE: f64 = 20.0;
const ABOVE: f64 = 6.0;
/// How wide a picture can be, in px. As many windows as there are should fit.
const WIDTHS: [f64; 5] = [280.0, 240.0, 200.0, 170.0, 140.0];
/// How high it is for its width.
const SHAPE: f64 = 0.6;
/// How much of the screen all of it may cover at most, across and down.
const SHARE: f64 = 0.9;
/// Opacity of the line that says which program it is and where.
const FAINT: f64 = 0.6;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: WindowId,
    pub title: String,
    /// Which program it is and where.
    pub aside: String,
}

/// Where everything is, in px relative to the output.
#[derive(Debug, Clone, PartialEq)]
struct Grid {
    paper: Rect,
    columns: usize,
    /// The cards that can be seen, and where the first one is.
    seen: Range<usize>,
    card: Vec2,
}

impl Grid {
    /// `usable` is what bars leave of the screen.
    fn new(count: usize, chosen: usize, usable: Rect) -> Self {
        let room = usable.size() * SHARE - vec2(MARGIN, MARGIN) * 2.0;
        let card = |width: f64| {
            let height = (width * SHAPE).round() + ABOVE + 2.0 * LINE;
            vec2(width, height) + vec2(PADDING, PADDING) * 2.0
        };
        let fitting = |card: Vec2| {
            let along = |room: f64, card: f64| (room / card).max(1.0) as usize;
            (along(room.x, card.x), along(room.y, card.y))
        };
        let holds = |width: &f64| {
            let (columns, rows) = fitting(card(*width));
            columns * rows >= count
        };
        let least = WIDTHS[WIDTHS.len() - 1];
        let card = card(WIDTHS.into_iter().find(holds).unwrap_or(least));
        let (most, rows) = fitting(card);
        // Rows that are about equally long look better than a last one with a single card.
        let needed = count.div_ceil(most);
        let columns = count.div_ceil(needed.max(1)).max(1);
        let rows = needed.min(rows);
        // If there is no room for all of them, one sees those around the chosen one.
        let first = (chosen / columns)
            .saturating_sub(rows / 2)
            .min(needed - rows);
        let seen = first * columns..((first + rows) * columns).min(count);
        let size = vec2(card.x * columns as f64, card.y * rows as f64);
        let size = size + vec2(MARGIN, MARGIN) * 2.0;
        let paper = Rect::from_min_size(usable.center() - size * 0.5, size).round();
        Self {
            paper,
            columns,
            seen,
            card,
        }
    }

    fn card(&self, index: usize) -> Rect {
        let place = index - self.seen.start;
        let (column, row) = (place % self.columns, place / self.columns);
        let corner = vec2(column as f64 * self.card.x, row as f64 * self.card.y);
        let corner = self.paper.min() + vec2(MARGIN, MARGIN) + corner;
        Rect::from_min_size(corner, self.card)
    }

    /// Where the picture is on a card.
    fn picture(&self, index: usize) -> Rect {
        let mut place = self.card(index).inset(PADDING);
        place.h -= ABOVE + 2.0 * LINE;
        place
    }

    fn at(&self, point: Vec2) -> Option<usize> {
        self.seen
            .clone()
            .find(|index| self.card(*index).contains(point))
    }
}

/// What is written on the paper.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// Together with where each card is on the paper, in px.
    rows: Vec<(Row, Vec2)>,
    size: Vec2,
    /// How wide a line can be, and how far below the top of its card the first one is.
    width: f64,
    below: f64,
    scale: f64,
    radius: f64,
    /// Background, text and border.
    colors: [Color; 3],
    font: String,
}

/// A window that is on the list right now.
pub struct Card {
    pub id: WindowId,
    /// Where the card is, and where on that the picture, in px relative to the output.
    pub place: Rect,
    pub picture: Rect,
    pub is_chosen: bool,
}

#[derive(Default)]
pub struct List {
    /// The name of the output it is on.
    screen: String,
    rows: Vec<Row>,
    chosen: usize,
    grid: Option<Grid>,
    paper: Paper<Table>,
}

impl List {
    /// `usable` is what bars leave of the screen, relative to the output.
    pub fn show(&mut self, rows: Vec<Row>, chosen: usize, screen: String, usable: Rect) {
        self.grid = Some(Grid::new(rows.len(), chosen, usable));
        (self.rows, self.chosen, self.screen) = (rows, chosen, screen);
    }

    /// Whether some of it can be seen on an output.
    pub fn is_on(&self, screen: &str) -> bool {
        self.presence() > 0.0 && self.screen == screen
    }

    /// Lets it come and go by `dt` seconds and returns whether it still does.
    pub fn animate(&mut self, is_wanted: bool, dt: f64) -> bool {
        self.paper.animate(is_wanted, dt)
    }

    /// How much of it is there, from 0 to 1.
    pub fn presence(&self) -> f64 {
        self.paper.presence()
    }

    /// Whether some point of the output is on it.
    pub fn covers(&self, point: Vec2) -> bool {
        (self.grid.as_ref()).is_some_and(|grid| grid.paper.contains(point))
    }

    /// Which row is there.
    pub fn at(&self, point: Vec2) -> Option<usize> {
        self.grid.as_ref()?.at(point)
    }

    /// How many of them are beside each other.
    pub fn columns(&self) -> usize {
        self.grid.as_ref().map_or(1, |grid| grid.columns)
    }

    /// What can be seen of it.
    pub fn cards(&self) -> Vec<Card> {
        let Some(grid) = &self.grid else {
            return Vec::new();
        };
        let card = |index: usize| Card {
            id: self.rows[index].id,
            place: grid.card(index),
            picture: grid.picture(index),
            is_chosen: index == self.chosen,
        };
        grid.seen.clone().map(card).collect()
    }

    /// The paper itself.
    pub fn element(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
        theme: &Theme,
    ) -> Option<SceneElement> {
        let grid = self.grid.as_ref()?;
        let [first, _] = theme.border_focused;
        let corner = grid.paper.min();
        self.paper.write(Table {
            rows: (grid.seen.clone())
                .map(|index| (self.rows[index].clone(), grid.card(index).min() - corner))
                .collect(),
            size: grid.paper.size(),
            width: grid.card.x - 2.0 * PADDING,
            below: grid.card.y - PADDING - 2.0 * LINE,
            scale,
            radius: theme.corner_radius.into(),
            colors: [theme.background, theme.text, first],
            font: theme.font.clone(),
        });
        self.paper.element(renderer, |_| corner * scale, scale)
    }
}

impl Design for Table {
    fn paint(&self) -> Result<(Vec<u8>, (i32, i32))> {
        let size = self.size * self.scale;
        let size = (size.x.ceil() as i32, size.y.ceil() as i32);
        let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, size.0, size.1)?;
        let cr = cairo::Context::new(&image)?;
        let [background, text, border] = self.colors;
        cover(&cr, size, self.scale, self.radius, [background, border])?;
        let width = self.width * self.scale;
        for (Row { title, aside, .. }, corner) in &self.rows {
            let lines = [(title, 1.0), (aside, FAINT)];
            for (index, (line, opacity)) in lines.into_iter().enumerate() {
                let dots = pango::EllipsizeMode::End;
                let layout = write_line(&cr, line, width, dots, &self.font, self.scale);
                let (w, h) = layout.pixel_size();
                let left = (corner.x + PADDING) * self.scale + (width - f64::from(w)) * 0.5;
                let top = (corner.y + self.below + LINE * index as f64) * self.scale;
                let top = top + (LINE * self.scale - f64::from(h)) * 0.5;
                dip(&cr, text, opacity);
                cr.move_to(left.round(), top.round());
                pangocairo::functions::show_layout(&cr, &layout);
            }
        }
        drop(cr);
        image.flush();
        Ok((image.data()?.to_vec(), size))
    }
}

/// Where something is shown in a picture: as large as there is room for, but never larger
/// than it is.
pub fn fitted(size: Vec2, room: Rect) -> Rect {
    let ratio = (room.w / size.x.max(1.0)).min(room.h / size.y.max(1.0));
    let size = size * ratio.min(1.0);
    Rect::from_min_size(room.center() - size * 0.5, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::shell::Shell;

    const SCREEN: Rect = Rect::new(0.0, 30.0, 1366.0, 738.0);

    #[test]
    fn the_chosen_card_can_always_be_seen() {
        for usable in [SCREEN, Rect::new(0.0, 0.0, 200.0, 100.0)] {
            for count in 1..80 {
                for chosen in 0..count {
                    let grid = Grid::new(count, chosen, usable);
                    assert!(grid.seen.contains(&chosen), "{chosen} of {count}: {grid:?}");
                    assert!(grid.seen.end <= count);
                    let card = grid.card(chosen);
                    assert_eq!(grid.at(card.center()), Some(chosen));
                    assert!(grid.paper.contains(card.center()));
                }
            }
        }
    }

    #[test]
    fn the_list_fits_on_the_screen_and_has_no_lonely_card() {
        for count in 1..60 {
            let grid = Grid::new(count, 0, SCREEN);
            let Rect { x, y, w, h } = grid.paper;
            assert!(x >= 0.0 && y >= SCREEN.y, "{count}: {grid:?}");
            assert!(w <= SCREEN.w && y + h <= SCREEN.y + SCREEN.h, "{count}");
            let rows = count.div_ceil(grid.columns);
            let last = count - (rows - 1) * grid.columns;
            let is_even = rows == 1 || last + rows > grid.columns;
            assert!(is_even, "{count}: {last} below {}", grid.columns);
            assert_eq!(grid.at(vec2(x - 1.0, y)), None);
        }
    }

    #[test]
    fn a_picture_keeps_its_shape_and_does_not_grow() {
        let room = Rect::new(10.0, 20.0, 200.0, 120.0);
        let wide = fitted(vec2(1600.0, 800.0), room);
        assert_eq!(wide, Rect::new(10.0, 30.0, 200.0, 100.0));
        let high = fitted(vec2(600.0, 1200.0), room);
        assert_eq!(high, Rect::new(80.0, 20.0, 60.0, 120.0));
        assert_eq!(fitted(vec2(50.0, 50.0), room).size(), vec2(50.0, 50.0));
        assert_eq!(fitted(Vec2::ZERO, room).size(), Vec2::ZERO);
    }

    #[test]
    fn any_title_can_be_shown_at_any_width() {
        let mut shell = Shell::new(&Config::default());
        shell.add_screen("one".into(), SCREEN);
        let id = shell.open(shell.active_cell(), None);
        let long = "x".repeat(100_000);
        for title in ["", "a\0b\nc", "端末 🦀 שלום", &long] {
            for width in [1.0, 40.0, 280.0] {
                let row = Row {
                    id,
                    title: title.into(),
                    aside: title.into(),
                };
                let theme = Theme::default();
                let table = Table {
                    rows: vec![(row, Vec2::ZERO); 3],
                    size: vec2(width + 20.0, 150.0),
                    width,
                    below: 100.0,
                    scale: 1.0,
                    radius: 12.0,
                    colors: [theme.background, theme.text, theme.alert],
                    font: theme.font,
                };
                let (pixels, (w, h)) = table.paint().unwrap();
                assert_eq!(pixels.len(), (w * h * 4) as usize);
            }
        }
    }
}
