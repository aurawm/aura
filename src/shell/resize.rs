//! Resizing windows, with the mouse and from the keyboard.

use super::{KEY_STEP, Shell, WindowId};
use crate::geom::{Rect, Vec2, vec2};
use crate::layout::{Path, Side};

/// A floating window cannot be made smaller than this, in px.
const MIN_FLOATING: f64 = 80.0;

/// The boundary between two tiles, and where it was when the resize started.
#[derive(Debug)]
struct Boundary {
    path: Path,
    ratio: f64,
    /// Length in px that `ratio` divides.
    length: f64,
}

#[derive(Debug)]
enum Kind {
    /// The boundaries that follow the cursor horizontally and vertically.
    Tiled([Option<Boundary>; 2]),
    /// The original rectangle, and which of its edges follow the cursor.
    Floating(Rect, [Side; 2]),
}

#[derive(Debug)]
pub(super) struct Resize {
    pub id: WindowId,
    start: Vec2,
    kind: Kind,
}

impl Shell {
    pub fn is_resizing(&self, id: WindowId) -> bool {
        self.resize.as_ref().is_some_and(|resize| resize.id == id)
    }

    /// Starts resizing from the corner closest to the cursor.
    pub fn begin_resize(&mut self, id: WindowId, cursor: Vec2) {
        let Some(window) = self.windows.get(&id).filter(|w| w.closing.is_none()) else {
            return;
        };
        if self.is_fullscreen(id) || self.drag.is_some() {
            return;
        }
        let uv = window.slot.uv_of(cursor);
        let sides = [
            if uv.x < 0.5 { Side::Left } else { Side::Right },
            if uv.y < 0.5 { Side::Top } else { Side::Bottom },
        ];
        let kind = match window.floating {
            Some(rect) => {
                // Catches it, in case it was thrown.
                if let Some(body) = self.world.body_mut(id) {
                    body.send_to(rect);
                }
                Kind::Floating(rect, sides)
            }
            None => Kind::Tiled(sides.map(|side| self.boundary(id, side))),
        };
        self.resize = Some(Resize {
            id,
            start: cursor,
            kind,
        });
        self.focus(id);
    }

    pub fn resize_to(&mut self, cursor: Vec2) {
        let Some(resize) = &self.resize else { return };
        let moved = cursor - resize.start;
        let window = self
            .windows
            .get_mut(&resize.id)
            .expect("resized windows exist");
        match &resize.kind {
            Kind::Tiled(boundaries) => {
                let tree = &mut self.workspaces[window.workspace].tree;
                for (boundary, moved) in boundaries.iter().zip([moved.x, moved.y]) {
                    if let Some(b) = boundary {
                        tree.set_ratio(&b.path, b.ratio + moved / b.length);
                    }
                }
            }
            Kind::Floating(rect, sides) => {
                window.floating = Some(stretched(*rect, *sides, moved).round());
            }
        }
        self.arrange();
    }

    pub fn end_resize(&mut self) {
        self.resize = None;
    }

    /// Moves the edge of the focused window towards `side`.
    pub fn resize_side(&mut self, side: Side) {
        let Some(id) = self.focused() else { return };
        let step = side.direction() * KEY_STEP;
        let window = self.windows.get_mut(&id).expect("focused windows exist");
        if let Some(rect) = window.floating {
            let resized = stretched(rect, [Side::Right, Side::Bottom], step);
            window.floating = Some(resized.round());
        } else if let Some(boundary) = self.boundary(id, side) {
            let index = self.windows[&id].workspace;
            let ratio = boundary.ratio + (step.x + step.y) / boundary.length;
            self.workspaces[index].tree.set_ratio(&boundary.path, ratio);
        }
        self.arrange();
    }

    /// The boundary on the given side of a tile. A tile at the edge of the
    /// screen has none there, so its opposite one stands in.
    fn boundary(&self, id: WindowId, side: Side) -> Option<Boundary> {
        let workspace = &self.workspaces[self.windows[&id].workspace];
        self.screens.get(workspace.screen)?;
        let opposite = match side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
        };
        let path = (workspace.tree.boundary(id, side))
            .or_else(|| workspace.tree.boundary(id, opposite))?;
        let area = self.tiling_area(workspace.screen);
        let (ratio, length) = workspace.tree.split_at(&path, area, self.gap)?;
        Some(Boundary {
            path,
            ratio,
            length: length.max(1.0),
        })
    }
}

/// Moves two edges of `rect` by `by`, leaving the opposite ones in place.
fn stretched(rect: Rect, sides: [Side; 2], by: Vec2) -> Rect {
    let (mut min, mut max) = (rect.min(), rect.max());
    let limit = vec2(MIN_FLOATING.min(rect.w), MIN_FLOATING.min(rect.h));
    match sides[0] {
        Side::Left => min.x = (min.x + by.x).min(max.x - limit.x),
        _ => max.x = (max.x + by.x).max(min.x + limit.x),
    }
    match sides[1] {
        Side::Top => min.y = (min.y + by.y).min(max.y - limit.y),
        _ => max.y = (max.y + by.y).max(min.y + limit.y),
    }
    Rect::from_min_size(min, max - min)
}
