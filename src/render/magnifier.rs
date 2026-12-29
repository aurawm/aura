//! Shows a part of the screen larger, for those who want to look closely.
//!
//! What is on the screen is drawn into a picture first, and from that comes the part around
//! the cursor. The part is where it leaves everything under the cursor in its place, so that
//! one can point at things as usual, and the edges of the screen are in reach.

use anyhow::Result;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{Bind, Offscreen};
use smithay::utils::{Physical, Rectangle, Size, Transform};
use tracing::warn;

use super::{Backdrop, SceneElement};
use crate::geom::{Vec2, vec2};

/// How much larger things get with one step, and at most.
pub const STEP: f64 = std::f64::consts::SQRT_2;
const LARGEST: f64 = 16.0;
/// How fast that happens, in 1/s.
const PACE: f64 = 16.0;

pub struct Magnifier {
    /// How many times as large as usual everything is supposed to be, and is now.
    wanted: f64,
    now: f64,
    copy: Option<Copy>,
}

/// What would be on the screen.
struct Copy {
    size: Size<i32, Physical>,
    texture: GlesTexture,
    tracker: OutputDamageTracker,
    /// Whether anything has been drawn into it.
    is_drawn: bool,
    shown: Backdrop,
}

impl Default for Magnifier {
    fn default() -> Self {
        Self {
            wanted: 1.0,
            now: 1.0,
            copy: None,
        }
    }
}

impl Magnifier {
    pub fn is_on(&self) -> bool {
        self.now > 1.0 || self.wanted > 1.0
    }

    /// Makes things larger by so many steps, or smaller again.
    pub fn zoom(&mut self, steps: f64) {
        self.wanted = (self.wanted * STEP.powf(steps)).clamp(1.0, LARGEST);
        // Several steps back and forth do not end up right next to it.
        if self.wanted < STEP.sqrt().sqrt() {
            self.wanted = 1.0;
        }
    }

    pub fn stop(&mut self) {
        self.wanted = 1.0;
    }

    /// Goes on by `dt` seconds and returns whether there is more to come.
    pub fn animate(&mut self, dt: f64) -> bool {
        if self.now == self.wanted {
            return false;
        }
        let left = (self.wanted / self.now).powf((-dt * PACE).exp());
        self.now = self.wanted / left;
        if (left - 1.0).abs() < 0.001 {
            self.now = self.wanted;
        }
        if !self.is_on() {
            self.copy = None;
        }
        true
    }

    /// The part around `cursor`, which is relative to the output, in place of `scene`.
    pub fn enlarge(
        &mut self,
        renderer: &mut GlesRenderer,
        scene: &[SceneElement],
        size: Size<i32, Physical>,
        cursor: Vec2,
        background: [f32; 4],
    ) -> Option<SceneElement> {
        let part = part_around(cursor, vec2(size.w.into(), size.h.into()), self.now);
        match self.draw(renderer, scene, size, part, background) {
            Ok(shown) => Some(shown.into()),
            Err(err) => {
                warn!("cannot magnify the screen: {err:#}");
                *self = Self::default();
                None
            }
        }
    }

    fn draw(
        &mut self,
        renderer: &mut GlesRenderer,
        scene: &[SceneElement],
        size: Size<i32, Physical>,
        [at, extent]: [Vec2; 2],
        background: [f32; 4],
    ) -> Result<Backdrop> {
        let mut copy = match self.copy.take().filter(|copy| copy.size == size) {
            Some(copy) => copy,
            None => Copy::new(renderer, size)?,
        };
        let age = usize::from(copy.is_drawn);
        let mut target = renderer.bind(&mut copy.texture)?;
        let drawn = (copy.tracker).render_output(renderer, &mut target, age, scene, background)?;
        let has_changed = drawn.damage.is_some();
        drop(target);
        copy.is_drawn = true;
        let part = Rectangle::new((at.x, at.y).into(), (extent.x, extent.y).into());
        copy.shown.look_at(part, has_changed);
        let shown = copy.shown.clone();
        self.copy = Some(copy);
        Ok(shown)
    }
}

impl Copy {
    fn new(renderer: &mut GlesRenderer, size: Size<i32, Physical>) -> Result<Self> {
        let texture: GlesTexture =
            renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
        Ok(Self {
            size,
            shown: Backdrop::new(texture.clone()),
            texture,
            tracker: OutputDamageTracker::new(size, 1.0, Transform::Normal),
            is_drawn: false,
        })
    }
}

/// Where the part is that fills the screen, and how large it is. What is under the cursor
/// stays there.
fn part_around(cursor: Vec2, size: Vec2, factor: f64) -> [Vec2; 2] {
    let extent = size / factor;
    let inside = vec2(cursor.x.clamp(0.0, size.x), cursor.y.clamp(0.0, size.y));
    [inside * (1.0 - 1.0 / factor), extent]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_under_the_cursor_stays_there() {
        let size = vec2(1600.0, 900.0);
        for factor in [1.0, 1.4, 16.0] {
            for cursor in [vec2(0.0, 0.0), vec2(300.0, 850.0), size] {
                let [at, extent] = part_around(cursor, size, factor);
                assert!(at.x >= 0.0 && at.x + extent.x <= size.x + 1e-9);
                assert!(at.y >= 0.0 && at.y + extent.y <= size.y + 1e-9);
                let seen = (cursor - at) * factor;
                assert!((seen - cursor).length() < 1e-9, "{seen:?}");
            }
        }
    }

    #[test]
    fn it_comes_and_goes() {
        let mut magnifier = Magnifier::default();
        magnifier.zoom(-1.0);
        assert!(!magnifier.is_on() && !magnifier.animate(0.01));
        magnifier.zoom(2.0);
        assert!(magnifier.is_on());
        let mut before = 1.0;
        while magnifier.animate(0.016) {
            assert!(magnifier.now > before && magnifier.now <= 2.0 + 1e-9);
            before = magnifier.now;
        }
        assert!((magnifier.now - 2.0).abs() < 1e-9);
        for _ in 0..20 {
            magnifier.zoom(1.0);
        }
        assert_eq!(magnifier.wanted, LARGEST);
        magnifier.stop();
        while magnifier.animate(0.016) {}
        assert!(!magnifier.is_on());
    }
}
