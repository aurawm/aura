//! Plain 2D geometry shared by the simulation, the layout and the renderer.
//!
//! Everything here is in logical pixels with y pointing down.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

pub const fn vec2(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    pub const ZERO: Self = vec2(0.0, 0.0);

    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    /// z component of the 3D cross product; positive when `other` is clockwise
    /// of `self` on screen.
    pub fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }

    /// `self` turned a quarter turn, so that `r.perp() * spin` is the velocity
    /// of a point at offset `r` from the centre of rotation.
    pub fn perp(self) -> Self {
        vec2(-self.y, self.x)
    }

    pub fn length_sq(self) -> f64 {
        self.dot(self)
    }

    pub fn length(self) -> f64 {
        self.x.hypot(self.y)
    }

    pub fn normalized(self) -> Self {
        let length = self.length();
        if length > 1e-9 {
            self / length
        } else {
            Self::ZERO
        }
    }

    pub fn clamp_length(self, max: f64) -> Self {
        let length = self.length();
        if length > max {
            self * (max / length)
        } else {
            self
        }
    }

    /// Component-wise product.
    pub fn scale(self, other: Self) -> Self {
        vec2(self.x * other.x, self.y * other.y)
    }

    /// Component-wise quotient.
    pub fn unscale(self, other: Self) -> Self {
        vec2(self.x / other.x, self.y / other.y)
    }

    pub fn lerp(self, to: Self, t: f64) -> Self {
        self + (to - self) * t
    }

    pub fn round(self) -> Self {
        vec2(self.x.round(), self.y.round())
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        vec2(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        vec2(self.x - other.x, self.y - other.y)
    }
}

impl Mul<f64> for Vec2 {
    type Output = Self;
    fn mul(self, k: f64) -> Self {
        vec2(self.x * k, self.y * k)
    }
}

impl Div<f64> for Vec2 {
    type Output = Self;
    fn div(self, k: f64) -> Self {
        vec2(self.x / k, self.y / k)
    }
}

impl Neg for Vec2 {
    type Output = Self;
    fn neg(self) -> Self {
        vec2(-self.x, -self.y)
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl SubAssign for Vec2 {
    fn sub_assign(&mut self, other: Self) {
        *self = *self - other;
    }
}

/// Lets a value go towards 1 if something is wanted, and towards 0 otherwise, for `dt`
/// seconds. `speed` is in 1/s. Returns whether it is still on its way.
pub fn ease(value: &mut f64, is_wanted: bool, speed: f64, dt: f64) -> bool {
    let target = f64::from(u8::from(is_wanted));
    *value += (target - *value) * (1.0 - (-speed * dt).exp());
    if (target - *value).abs() < 0.01 {
        *value = target;
    }
    *value != target
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn from_min_size(min: Vec2, size: Vec2) -> Self {
        Self::new(min.x, min.y, size.x, size.y)
    }

    pub fn from_center_size(center: Vec2, size: Vec2) -> Self {
        Self::from_min_size(center - size * 0.5, size)
    }

    pub fn min(self) -> Vec2 {
        vec2(self.x, self.y)
    }

    pub fn max(self) -> Vec2 {
        vec2(self.x + self.w, self.y + self.h)
    }

    pub fn size(self) -> Vec2 {
        vec2(self.w, self.h)
    }

    pub fn center(self) -> Vec2 {
        vec2(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    pub fn area(self) -> f64 {
        self.w * self.h
    }

    pub fn contains(self, p: Vec2) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.x + self.w && p.y < self.y + self.h
    }

    pub fn overlaps(self, other: Self) -> bool {
        let (min, max) = (self.min(), self.max());
        min.x < other.max().x && max.x > other.x && min.y < other.max().y && max.y > other.y
    }

    /// The point at `uv`, where (0, 0) is the top left corner and (1, 1) the
    /// bottom right one.
    pub fn at(self, uv: Vec2) -> Vec2 {
        vec2(self.x + self.w * uv.x, self.y + self.h * uv.y)
    }

    /// Inverse of [`Rect::at`], clamped to the rectangle.
    pub fn uv_of(self, p: Vec2) -> Vec2 {
        vec2(
            ((p.x - self.x) / self.w.max(1.0)).clamp(0.0, 1.0),
            ((p.y - self.y) / self.h.max(1.0)).clamp(0.0, 1.0),
        )
    }

    /// Goes from here to there as `t` goes from 0 to 1.
    pub fn lerp(self, to: Self, t: f64) -> Self {
        Self::from_min_size(self.min().lerp(to.min(), t), self.size().lerp(to.size(), t))
    }

    pub fn translated(self, by: Vec2) -> Self {
        Self::new(self.x + by.x, self.y + by.y, self.w, self.h)
    }

    /// Shrinks the rectangle by `d` on every side, never below 1x1.
    pub fn inset(self, d: f64) -> Self {
        let size = vec2((self.w - 2.0 * d).max(1.0), (self.h - 2.0 * d).max(1.0));
        Self::from_center_size(self.center(), size)
    }

    pub fn round(self) -> Self {
        Self::new(
            self.x.round(),
            self.y.round(),
            self.w.round(),
            self.h.round(),
        )
    }

    /// The part of the rectangle that is inside `bounds`.
    pub fn within(self, bounds: Rect) -> Option<Self> {
        let (min, max) = (bounds.min(), bounds.max());
        let min = vec2(self.x.max(min.x), self.y.max(min.y));
        let max = vec2((self.x + self.w).min(max.x), (self.y + self.h).min(max.y));
        self.overlaps(bounds)
            .then(|| Self::from_min_size(min, max - min))
    }

    /// Moves the rectangle the shortest distance that puts it inside `bounds`.
    /// A rectangle larger than `bounds` is aligned to the top left.
    pub fn moved_inside(self, bounds: Rect) -> Self {
        let slack = bounds.size() - self.size();
        Self::from_min_size(
            vec2(
                self.x.clamp(bounds.x, bounds.x + slack.x.max(0.0)),
                self.y.clamp(bounds.y, bounds.y + slack.y.max(0.0)),
            ),
            self.size(),
        )
    }

    /// Where a note of the given size goes that must not cover the rectangle:
    /// below it, or above it if only that fits into `bounds`.
    pub fn note(self, size: Vec2, bounds: Rect) -> Self {
        let below = Self::from_min_size(vec2(self.x, self.max().y), size);
        let above = Self::from_min_size(vec2(self.x, self.y - size.y), size);
        let fits = |note: Self| note.y >= bounds.y && note.max().y <= bounds.max().y;
        let note = if !fits(below) && fits(above) {
            above
        } else {
            below
        };
        note.moved_inside(bounds)
    }

    /// The point of the rectangle that is closest to `p`.
    pub fn nearest(self, p: Vec2) -> Vec2 {
        vec2(
            p.x.clamp(self.x, self.x + self.w),
            p.y.clamp(self.y, self.y + self.h),
        )
    }

    pub fn distance_sq(self, p: Vec2) -> f64 {
        (p - self.nearest(p)).length_sq()
    }
}

/// Goes from 0 to 1 as `t` does, but starts and ends gently. The eye is quick to notice
/// when something stops changing all at once.
pub fn gently(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Forces a number into its limits, even one that is infinite or none at all.
pub fn limited(value: f64, min: f64, max: f64) -> f64 {
    match value.is_finite() {
        true => value.clamp(min, max),
        false => min,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_covers_the_rectangle_only_if_it_has_to() {
        let screen = Rect::new(0.0, 0.0, 800.0, 600.0);
        let size = vec2(200.0, 150.0);
        let note = |x: f64, y: f64| Rect::new(x, y, 10.0, 20.0).note(size, screen).min();

        assert_eq!(note(100.0, 100.0), vec2(100.0, 120.0), "below the line");
        assert_eq!(
            note(100.0, 500.0),
            vec2(100.0, 350.0),
            "above, near the bottom"
        );
        assert_eq!(
            note(700.0, 100.0),
            vec2(600.0, 120.0),
            "not beyond the right edge"
        );
        let low = Rect::new(0.0, 0.0, 800.0, 160.0);
        let line = Rect::new(100.0, 70.0, 10.0, 20.0);
        assert_eq!(
            line.note(size, low).min(),
            vec2(100.0, 10.0),
            "no room at all"
        );
    }

    #[test]
    fn what_is_within_something_is_what_both_have() {
        let screen = Rect::new(0.0, 0.0, 100.0, 50.0);
        let part = |x, y| Rect::new(x, y, 40.0, 40.0).within(screen);
        assert_eq!(part(10.0, 5.0), Some(Rect::new(10.0, 5.0, 40.0, 40.0)));
        assert_eq!(part(-10.0, 30.0), Some(Rect::new(0.0, 30.0, 30.0, 20.0)));
        assert_eq!(part(200.0, 0.0), None);
    }
}
