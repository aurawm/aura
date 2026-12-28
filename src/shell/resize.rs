//! Resizing windows, with the mouse and from the keyboard.

use super::{Shell, WindowId};
use crate::geom::{Rect, Vec2, vec2};
use crate::layout::{Edge, Side, Tree};

/// A floating window cannot be made smaller than this, in px.
const MIN_FLOATING: f64 = 80.0;

/// Which edges of a window move, to the side and up or down.
pub type Edges = [Option<Side>; 2];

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
    edges: Edges,
    start: Vec2,
    cursor: Vec2,
    grip: Grip,
}

impl Shell {
    pub fn is_resizing(&self, id: WindowId) -> bool {
        self.resize.as_ref().is_some_and(|resize| resize.id == id)
    }

    /// Whether some window is being resized by hand.
    pub fn is_any_resizing(&self) -> bool {
        self.resize.is_some()
    }

    /// The edges in the hand, without those that cannot move because the screen ends there
    /// and on the opposite side.
    pub fn edges_in_hand(&self) -> Edges {
        let Some(resize) = &self.resize else {
            return [None, None];
        };
        match &resize.grip {
            Grip::Tiled([across, down], _) => [
                resize.edges[0].filter(|_| across.is_some()),
                resize.edges[1].filter(|_| down.is_some()),
            ],
            Grip::Floating(..) => resize.edges,
        }
    }

    /// Starts resizing. If nobody says which edges are meant, it is the corner closest to
    /// the cursor.
    pub fn begin_resize(&mut self, id: WindowId, cursor: Vec2, edges: Edges) {
        if self.drag.is_some() || self.is_overview || !self.is_at_hand(id) || self.is_fullscreen(id)
        {
            return;
        }
        let window = &self.windows[&id];
        let uv = window.slot.uv_of(cursor);
        let closest = [
            if uv.x < 0.5 { Side::Left } else { Side::Right },
            if uv.y < 0.5 { Side::Top } else { Side::Bottom },
        ];
        let edges = match edges {
            [None, None] => closest.map(Some),
            edges => edges,
        };
        // Catches it, in case it was thrown.
        if let (Some(rect), Some(body)) = (window.floating, self.world.body_mut(id)) {
            body.send_to(rect);
        }
        self.resize = Some(Resize {
            id,
            edges,
            start: cursor,
            cursor,
            grip: self.grip(id, edges),
        });
        self.focus(id);
    }

    fn grip(&self, id: WindowId, edges: Edges) -> Grip {
        let window = &self.windows[&id];
        match window.floating {
            Some(rect) => Grip::Floating(rect, rect),
            None => Grip::Tiled(
                edges.map(|side| self.edge(id, side?)),
                self.cells[window.cell].tree.clone(),
            ),
        }
    }

    pub fn resize_to(&mut self, cursor: Vec2) {
        let Some(mut resize) = self.resize.take() else {
            return;
        };
        let id = resize.id;
        let index = self.windows[&id].cell;
        let is_seen = self.windows[&id].visible && !self.is_fullscreen(id);
        // It slips out of the hand if nobody can see any more what that does.
        let Some(area) = self.area_of(index.workspace).filter(|_| is_seen) else {
            return;
        };
        let is_as_left = match &resize.grip {
            Grip::Tiled(_, last) => self.cells[index].tree == *last,
            Grip::Floating(_, last) => self.windows[&id].floating == Some(*last),
        };
        if !is_as_left {
            // Keys and other windows can change the layout meanwhile. What was next to the
            // window may be somewhere else now, so the hand takes hold of it once more.
            resize.start = resize.cursor;
            resize.grip = self.grip(id, resize.edges);
        }
        resize.cursor = cursor;
        let moved = cursor - resize.start;
        match &mut resize.grip {
            Grip::Tiled(edges, last) => {
                let tree = &mut self.cells[index].tree;
                for (edge, moved) in edges.iter().zip([moved.x, moved.y]) {
                    if let Some(edge) = edge {
                        tree.move_edge(edge, moved, area, self.gap);
                    }
                }
                last.clone_from(tree);
            }
            Grip::Floating(rect, last) => {
                *last = self.float(id, stretched(*rect, resize.edges, moved).round());
            }
        }
        self.resize = Some(resize);
        self.arrange();
    }

    pub fn end_resize(&mut self) {
        self.resize = None;
    }

    /// Moves the edge of the focused window by `step` px towards `side`.
    pub fn resize_side(&mut self, side: Side, step: f64) {
        // Nobody would see it behind a fullscreen window.
        let Some(id) = self.focused().filter(|id| !self.is_fullscreen(*id)) else {
            return;
        };
        let step = side.direction() * step;
        if let Some(rect) = self.windows[&id].floating {
            let edges = [Some(Side::Right), Some(Side::Bottom)];
            let resized = stretched(rect, edges, step);
            self.float(id, resized.round());
        } else if let Some(edge) = self.edge(id, side)
            && let index = self.windows[&id].cell
            && let Some(area) = self.area_of(index.workspace)
        {
            let tree = &mut self.cells[index].tree;
            tree.move_edge(&edge, step.x + step.y, area, self.gap);
        }
        self.arrange();
    }

    /// The boundary on the given side of a tile, or the opposite one at the edge of the
    /// screen.
    fn edge(&self, id: WindowId, side: Side) -> Option<Edge> {
        let index = self.windows[&id].cell;
        let area = self.area_of(index.workspace)?;
        (self.cells[index].tree).edge(id, side, area, self.gap)
    }
}

/// Moves some edges of `rect` by `by`, leaving the others in place.
fn stretched(rect: Rect, edges: Edges, by: Vec2) -> Rect {
    let (mut min, mut max) = (rect.min(), rect.max());
    let limit = vec2(MIN_FLOATING.min(rect.w), MIN_FLOATING.min(rect.h));
    match edges[0] {
        Some(Side::Left) => min.x = (min.x + by.x).min(max.x - limit.x),
        Some(_) => max.x = (max.x + by.x).max(min.x + limit.x),
        None => {}
    }
    match edges[1] {
        Some(Side::Top) => min.y = (min.y + by.y).min(max.y - limit.y),
        Some(_) => max.y = (max.y + by.y).max(min.y + limit.y),
        None => {}
    }
    Rect::from_min_size(min, max - min)
}
