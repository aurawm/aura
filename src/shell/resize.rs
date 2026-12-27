//! Resizing windows, with the mouse and from the keyboard.

use super::{KEY_STEP, Shell, WindowId};
use crate::geom::{Rect, Vec2, vec2};
use crate::layout::{Edge, Side, Tree};

/// A floating window cannot be made smaller than this, in px.
const MIN_FLOATING: f64 = 80.0;

/// What the hand holds on to, and what it had made of that when it moved last.
#[derive(Debug)]
enum Grip {
    /// The boundaries that follow the cursor horizontally and vertically.
    Tiled([Option<Edge>; 2], Tree<WindowId>),
    /// The original rectangle.
    Floating(Rect, Rect),
}

#[derive(Debug)]
pub(super) struct Resize {
    pub id: WindowId,
    /// Which edges of the window follow the cursor.
    sides: [Side; 2],
    start: Vec2,
    cursor: Vec2,
    grip: Grip,
}

impl Shell {
    pub fn is_resizing(&self, id: WindowId) -> bool {
        self.resize.as_ref().is_some_and(|resize| resize.id == id)
    }

    /// Starts resizing from the corner closest to the cursor.
    pub fn begin_resize(&mut self, id: WindowId, cursor: Vec2) {
        if self.drag.is_some() || !self.is_at_hand(id) || self.is_fullscreen(id) {
            return;
        }
        let window = &self.windows[&id];
        let uv = window.slot.uv_of(cursor);
        let sides = [
            if uv.x < 0.5 { Side::Left } else { Side::Right },
            if uv.y < 0.5 { Side::Top } else { Side::Bottom },
        ];
        // Catches it, in case it was thrown.
        if let (Some(rect), Some(body)) = (window.floating, self.world.body_mut(id)) {
            body.send_to(rect);
        }
        self.resize = Some(Resize {
            id,
            sides,
            start: cursor,
            cursor,
            grip: self.grip(id, sides),
        });
        self.focus(id);
    }

    fn grip(&self, id: WindowId, sides: [Side; 2]) -> Grip {
        let window = &self.windows[&id];
        match window.floating {
            Some(rect) => Grip::Floating(rect, rect),
            None => Grip::Tiled(
                sides.map(|side| self.edge(id, side)),
                self.workspaces[window.workspace].tree.clone(),
            ),
        }
    }

    pub fn resize_to(&mut self, cursor: Vec2) {
        let Some(mut resize) = self.resize.take() else {
            return;
        };
        let id = resize.id;
        let index = self.windows[&id].workspace;
        let screen = self.workspaces[index].screen;
        // It slips out of the hand if nobody can see any more what that does.
        if !self.windows[&id].visible
            || self.is_fullscreen(id)
            || self.screens.get(screen).is_none()
        {
            return;
        }
        let is_as_left = match &resize.grip {
            Grip::Tiled(_, last) => self.workspaces[index].tree == *last,
            Grip::Floating(_, last) => self.windows[&id].floating == Some(*last),
        };
        if !is_as_left {
            // Keys and other windows can change the layout meanwhile. What was next to the
            // window may be somewhere else now, so the hand takes hold of it once more.
            resize.start = resize.cursor;
            resize.grip = self.grip(id, resize.sides);
        }
        resize.cursor = cursor;
        let moved = cursor - resize.start;
        match &mut resize.grip {
            Grip::Tiled(edges, last) => {
                let area = self.tiling_area(screen);
                let tree = &mut self.workspaces[index].tree;
                for (edge, moved) in edges.iter().zip([moved.x, moved.y]) {
                    if let Some(edge) = edge {
                        tree.move_edge(edge, moved, area, self.gap);
                    }
                }
                last.clone_from(tree);
            }
            Grip::Floating(rect, last) => {
                *last = self.float(id, stretched(*rect, resize.sides, moved).round());
            }
        }
        self.resize = Some(resize);
        self.arrange();
    }

    pub fn end_resize(&mut self) {
        self.resize = None;
    }

    /// Moves the edge of the focused window towards `side`.
    pub fn resize_side(&mut self, side: Side) {
        // Nobody would see it behind a fullscreen window.
        let Some(id) = self.focused().filter(|id| !self.is_fullscreen(*id)) else {
            return;
        };
        let step = side.direction() * KEY_STEP;
        if let Some(rect) = self.windows[&id].floating {
            let resized = stretched(rect, [Side::Right, Side::Bottom], step);
            self.float(id, resized.round());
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
