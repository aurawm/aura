//! The list of windows to choose from, in the middle of the screen: one title below the
//! other, or a picture of each, and below that what it is called.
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
use super::strip::{dip, rounded};
use crate::config::{Color, Theme};
use crate::geom::{Rect, Vec2, vec2};
use crate::icons::Icon;
use crate::shell::WindowId;

/// Around what is on a card, in px. A card is all that there is of one window.
const PADDING: f64 = 10.0;

/// Around all titles, in px.
const EDGE: f64 = 8.0;
/// The height of a title, and the width of all of it at most, in px.
const ROW: f64 = 34.0;
const MAX_WIDTH: f64 = 560.0;
/// The size of an icon, in px. On its row there is the same space on three sides of it.
pub const ICON: f64 = 22.0;
/// How much of the screen titles may cover at most, from top to bottom.
const HEIGHT: f64 = 0.8;
/// How much of its row what stands on the right may take.
const ASIDE: f64 = 0.4;

/// Around all pictures, in px.
const MARGIN: f64 = 12.0;
/// The height of a line below a picture, and the space above the first one, in px.
const LINE: f64 = 20.0;
const ABOVE: f64 = 6.0;
/// How wide a picture can be, in px. As many windows as there are should fit.
const WIDTHS: [f64; 5] = [280.0, 240.0, 200.0, 170.0, 140.0];
/// How high it is for its width.
const SHAPE: f64 = 0.6;
/// How much of the screen pictures may cover at most, across and down.
const SHARE: f64 = 0.9;

/// Opacity of what says which program it is and where.
const FAINT: f64 = 0.6;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: WindowId,
    pub title: String,
    /// Which program it is and where.
    pub aside: String,
    /// In front of the title, as large as it has to be. Pictures have none.
    pub icon: Option<Icon>,
}

/// Where everything is, in px relative to the output.
#[derive(Debug, Clone, PartialEq)]
struct Grid {
    has_pictures: bool,
    paper: Rect,
    /// Around all cards.
    margin: f64,
    columns: usize,
    /// The cards that can be seen, and where the first one is.
    seen: Range<usize>,
    card: Vec2,
}

impl Grid {
    /// `usable` is what bars leave of the screen.
    fn new(count: usize, chosen: usize, usable: Rect, has_pictures: bool) -> Self {
        let (margin, (card, columns, rows)) = match has_pictures {
            true => (MARGIN, Self::for_pictures(count, usable)),
            false => (EDGE, Self::for_titles(usable)),
        };
        // If there is no room for all of them, one sees those around the chosen one.
        let needed = count.div_ceil(columns);
        let rows = needed.min(rows);
        let first = (chosen / columns)
            .saturating_sub(rows / 2)
            .min(needed - rows);
        let seen = first * columns..((first + rows) * columns).min(count);
        let size = vec2(card.x * columns as f64, card.y * rows as f64);
        let size = size + vec2(margin, margin) * 2.0;
        let paper = Rect::from_min_size(usable.center() - size * 0.5, size).round();
        Self {
            has_pictures,
            paper,
            margin,
            columns,
            seen,
            card,
        }
    }

    /// The size of a card, how many are beside each other, and for how many rows there is
    /// room.
    fn for_titles(usable: Rect) -> (Vec2, usize, usize) {
        let width = (usable.w - 2.0 * EDGE).min(MAX_WIDTH) - 2.0 * EDGE;
        let rows = (usable.h * HEIGHT - 2.0 * EDGE) / ROW;
        (vec2(width.max(1.0), ROW), 1, rows.max(1.0) as usize)
    }

    /// The same for pictures, which are smaller the more there are.
    fn for_pictures(count: usize, usable: Rect) -> (Vec2, usize, usize) {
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
        (card, columns, rows)
    }

    fn card(&self, index: usize) -> Rect {
        let place = index - self.seen.start;
        let (column, row) = (place % self.columns, place / self.columns);
        let corner = vec2(column as f64 * self.card.x, row as f64 * self.card.y);
        let corner = self.paper.min() + vec2(self.margin, self.margin) + corner;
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
    rows: Vec<(Row, Rect)>,
    /// Which title is the chosen one. `None` if there are pictures: the mark is not on the
    /// paper then.
    marked: Option<usize>,
    size: Vec2,
    scale: f64,
    radius: f64,
    /// Background, mark, text and border.
    colors: [Color; 4],
    font: String,
}

/// A window whose picture is on the list right now.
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
    pub fn show(
        &mut self,
        rows: Vec<Row>,
        chosen: usize,
        screen: String,
        usable: Rect,
        has_pictures: bool,
    ) {
        self.grid = Some(Grid::new(rows.len(), chosen, usable, has_pictures));
        (self.rows, self.chosen, self.screen) = (rows, chosen, screen);
    }

    /// Whether it shows the windows themselves, and not only what they are called.
    pub fn has_pictures(&self) -> bool {
        self.grid.as_ref().is_some_and(|grid| grid.has_pictures)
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

    /// The pictures that can be seen, if it has any.
    pub fn cards(&self) -> Vec<Card> {
        let Some(grid) = self.grid.as_ref().filter(|grid| grid.has_pictures) else {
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
                .map(|index| {
                    (
                        self.rows[index].clone(),
                        grid.card(index).translated(-corner),
                    )
                })
                .collect(),
            marked: (!grid.has_pictures).then(|| self.chosen - grid.seen.start),
            size: grid.paper.size(),
            scale,
            radius: theme.corner_radius.into(),
            colors: [theme.background, theme.tab, theme.text, first],
            font: theme.font.clone(),
        });
        self.paper.element(renderer, |_| corner * scale, scale)
    }
}

impl Table {
    /// An icon and a title, and on the right which program it is and where.
    fn title(&self, cr: &cairo::Context, row: &Row, card: Rect, is_marked: bool) -> Result<()> {
        let [_, mark, text, _] = self.colors;
        let [min, max] = [card.min(), card.max()].map(|point| (point * self.scale).round());
        let size = max - min;
        if is_marked {
            let radius = (self.radius - EDGE).max(3.0) * self.scale;
            rounded(cr, (min.x, min.y), (size.x, size.y), radius);
            dip(cr, mark, 1.0);
            cr.fill()?;
        }
        let padding = PADDING * self.scale;
        let space = ((ROW - ICON) * 0.5 * self.scale).round();
        if let Some(Icon { size, pixels }) = &row.icon {
            let (pixels, format) = (pixels.to_vec(), cairo::Format::ARgb32);
            let icon =
                cairo::ImageSurface::create_for_data(pixels, format, *size, *size, size * 4)?;
            cr.set_source_surface(&icon, min.x + space, min.y + space)?;
            cr.paint()?;
        }
        // Without an icon the title stays below the others.
        let start = space + (ICON * self.scale).round() + padding;
        let inside = (size.x - 2.0 * padding).max(1.0);
        let write = |text: &str, room: f64, dots: pango::EllipsizeMode| {
            let layout = write_line(cr, text, room, dots, &self.font, self.scale);
            let (w, h) = layout.pixel_size();
            let y = min.y + ((size.y - f64::from(h)) * 0.5).round();
            (layout, f64::from(w), y)
        };
        let (layout, taken, y) = write(&row.aside, inside * ASIDE, pango::EllipsizeMode::Middle);
        dip(cr, text, FAINT);
        cr.move_to(min.x + padding + inside - taken, y);
        pangocairo::functions::show_layout(cr, &layout);
        let room = size.x - start - 2.0 * padding - taken;
        let (layout, _, y) = write(&row.title, room, pango::EllipsizeMode::End);
        dip(cr, text, 1.0);
        cr.move_to(min.x + start, y);
        pangocairo::functions::show_layout(cr, &layout);
        Ok(())
    }

    /// The same in two lines below a picture.
    fn caption(&self, cr: &cairo::Context, row: &Row, card: Rect) {
        let [_, _, text, _] = self.colors;
        let width = (card.w - 2.0 * PADDING) * self.scale;
        let below = card.h - PADDING - 2.0 * LINE;
        let lines = [(&row.title, 1.0), (&row.aside, FAINT)];
        for (index, (line, opacity)) in lines.into_iter().enumerate() {
            let dots = pango::EllipsizeMode::End;
            let layout = write_line(cr, line, width, dots, &self.font, self.scale);
            let (w, h) = layout.pixel_size();
            let left = (card.x + PADDING) * self.scale + (width - f64::from(w)) * 0.5;
            let top = (card.y + below + LINE * index as f64) * self.scale;
            let top = top + (LINE * self.scale - f64::from(h)) * 0.5;
            dip(cr, text, opacity);
            cr.move_to(left.round(), top.round());
            pangocairo::functions::show_layout(cr, &layout);
        }
    }
}

impl Design for Table {
    fn paint(&self) -> Result<(Vec<u8>, (i32, i32))> {
        let size = self.size * self.scale;
        let size = (size.x.ceil() as i32, size.y.ceil() as i32);
        let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, size.0, size.1)?;
        let cr = cairo::Context::new(&image)?;
        let [background, .., border] = self.colors;
        cover(&cr, size, self.scale, self.radius, [background, border])?;
        for (index, (row, card)) in self.rows.iter().enumerate() {
            match self.marked {
                Some(marked) => self.title(&cr, row, *card, index == marked)?,
                None => self.caption(&cr, row, *card),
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
        let small = Rect::new(0.0, 0.0, 200.0, 100.0);
        for (usable, has_pictures) in [
            (SCREEN, true),
            (SCREEN, false),
            (small, true),
            (small, false),
        ] {
            for count in 1..80 {
                for chosen in 0..count {
                    let grid = Grid::new(count, chosen, usable, has_pictures);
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
            let grid = Grid::new(count, 0, SCREEN, true);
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
    fn titles_are_below_each_other_as_far_as_there_is_room() {
        for count in 1..60 {
            let grid = Grid::new(count, 0, SCREEN, false);
            assert_eq!((grid.columns, grid.paper.w), (1, MAX_WIDTH));
            assert!(grid.paper.h <= SCREEN.h * HEIGHT, "{count}: {grid:?}");
            let has_room = grid.paper.h + ROW <= SCREEN.h * HEIGHT;
            assert!(grid.seen.len() == count || !has_room, "{count}: {grid:?}");
        }
        // On a narrow screen something is left on both sides.
        let narrow = Rect::new(0.0, 0.0, 300.0, 600.0);
        let paper = Grid::new(3, 0, narrow, false).paper;
        assert_eq!((paper.x, paper.w), (EDGE, 300.0 - 2.0 * EDGE));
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
            for (width, marked) in [1.0, 40.0, 280.0, 560.0]
                .into_iter()
                .flat_map(|width| [(width, None), (width, Some(1))])
            {
                let row = Row {
                    id,
                    title: title.into(),
                    aside: title.into(),
                    icon: Some(Icon {
                        size: 22,
                        pixels: vec![0xff; 22 * 22 * 4].into(),
                    }),
                };
                let theme = Theme::default();
                let size = vec2(width, 150.0);
                let table = Table {
                    rows: vec![(row, Rect::from_min_size(Vec2::ZERO, size)); 3],
                    marked,
                    size,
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
