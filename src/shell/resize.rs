//! Resizing windows, with the mouse and from the keyboard.

use super::{KEY_STEP, Shell, WindowId};
use crate::geom::{Rect, Vec2, vec2};
use crate::layout::{Edge, Side};

/// A floating window cannot be made smaller than this, in px.
const MIN_FLOATING: f64 = 80.0;

#[derive(Debug)]
enum Kind {
    /// The boundaries that follow the cursor horizontally and vertically.
    Tiled([Option<Edge>; 2]),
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
            None => Kind::Tiled(sides.map(|side| self.edge(id, side))),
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
        let index = self.windows[&resize.id].workspace;
        match &resize.kind {
            Kind::Tiled(edges) => {
                let screen = self.workspaces[index].screen;
                if self.screens.get(screen).is_none() {
                    return;
                }
                let area = self.tiling_area(screen);
                let tree = &mut self.workspaces[index].tree;
                for (edge, moved) in edges.iter().zip([moved.x, moved.y]) {
                    if let Some(edge) = edge {
                        tree.move_edge(edge, moved, area, self.gap);
                    }
                }
            }
            Kind::Floating(rect, sides) => {
                let window = self.windows.get_mut(&resize.id);
                window.expect("resized windows exist").floating =
                    Some(stretched(*rect, *sides, moved).round());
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
        } else if let Some(edge) = self.edge(id, side) {
            let index = self.windows[&id].workspace;
            let area = self.tiling_area(self.workspaces[index].screen);
            let tree = &mut self.workspaces[index].tree;
            tree.move_edge(&edge, step.x + step.y, area, self.gap);
        }
        self.arrange();
    }

    /// The boundary on the given side of a tile, or the opposite one at the edge of the
    /// screen.
    fn edge(&self, id: WindowId, side: Side) -> Option<Edge> {
        let workspace = &self.workspaces[self.windows[&id].workspace];
        self.screens.get(workspace.screen)?;
        let area = self.tiling_area(workspace.screen);
        workspace.tree.edge(id, side, area, self.gap)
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
