//! Between our own geometry and Smithay's, which is typed by coordinate space.
//! All of ours is in the global logical space.

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::geom::{Rect, Vec2, vec2};

impl From<Point<f64, Logical>> for Vec2 {
    fn from(p: Point<f64, Logical>) -> Self {
        vec2(p.x, p.y)
    }
}

impl From<Point<i32, Logical>> for Vec2 {
    fn from(p: Point<i32, Logical>) -> Self {
        p.to_f64().into()
    }
}

impl From<Vec2> for Point<f64, Logical> {
    fn from(v: Vec2) -> Self {
        (v.x, v.y).into()
    }
}

impl From<Size<i32, Logical>> for Vec2 {
    fn from(size: Size<i32, Logical>) -> Self {
        vec2(size.w.into(), size.h.into())
    }
}

/// Rounded, and at least 1x1 because clients take 0 to mean "whatever".
impl From<Vec2> for Size<i32, Logical> {
    fn from(v: Vec2) -> Self {
        ((v.x.round() as i32).max(1), (v.y.round() as i32).max(1)).into()
    }
}

impl From<Rectangle<i32, Logical>> for Rect {
    fn from(rect: Rectangle<i32, Logical>) -> Self {
        Self::from_min_size(rect.loc.into(), rect.size.into())
    }
}

impl From<Rect> for Rectangle<i32, Logical> {
    fn from(rect: Rect) -> Self {
        let min: Point<f64, Logical> = rect.min().into();
        Self::new(min.to_i32_round(), rect.size().into())
    }
}
