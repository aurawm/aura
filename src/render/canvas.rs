//! The contents of a window as a single texture.
//!
//! A client may split a window into any number of surfaces, but a window can
//! only bend in one piece. So its surfaces are drawn into a texture first, and
//! only again where the client changed something.

use anyhow::{Context, Result};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::{Element, Kind};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{Bind, Color32F, Frame, Offscreen, Renderer, Texture};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform};
use tracing::warn;

use crate::geom::gently;

/// Longest side of a canvas, in px. Every GPU this can run on manages this
/// much, and clients can ask for any size they like.
const MAX_SIDE: i32 = 8192;
/// How long one picture takes to turn into the next one, in seconds.
const CROSSING_TIME: f64 = 0.13;

/// What was to be seen before the contents changed all at once. It fades away.
#[derive(Debug, Clone)]
pub struct Past {
    pub texture: GlesTexture,
    /// The part of the texture that showed something.
    pub size: Size<i32, Physical>,
    /// Whether nothing could be seen through that.
    pub is_opaque: bool,
    /// Whether it belongs to a window that pictures leave out.
    pub is_private: bool,
    age: f64,
}

impl Past {
    /// How much of it can still be seen, from 1 to 0.
    pub fn left(&self) -> f64 {
        gently(1.0 - self.age / CROSSING_TIME)
    }
}

#[derive(Debug, Default)]
pub struct Canvas {
    texture: Option<GlesTexture>,
    tracker: Option<OutputDamageTracker>,
    /// Part of the texture that shows the window as of the last update. The
    /// rest still has older contents, which is just what to show while a
    /// window is shrinking.
    size: Size<i32, Physical>,
    opaque: Vec<Rectangle<i32, Physical>>,
    scale: f64,
    /// Whether the client has not changed anything since the last update.
    current: bool,
    past: Option<Past>,
    /// How often something in it has changed.
    version: u64,
}

impl Canvas {
    /// Has to be called when the client changes the window.
    pub fn invalidate(&mut self) {
        self.current = false;
    }

    pub fn texture(&self) -> Option<&GlesTexture> {
        self.texture.as_ref()
    }

    pub fn size(&self) -> Size<i32, Physical> {
        self.size
    }

    /// What it was drawn for, unless it never was.
    pub fn scale(&self) -> Option<f64> {
        self.texture.as_ref().map(|_| self.scale)
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// Parts the client promised to be fully opaque.
    pub fn opaque(&self) -> &[Rectangle<i32, Physical>] {
        &self.opaque
    }

    /// Whether nothing can be seen through any part of it.
    pub fn is_opaque(&self) -> bool {
        covers(&self.opaque, self.size)
    }

    /// What the contents are turning from, as long as they do.
    pub fn past(&self) -> Option<&Past> {
        self.past.as_ref()
    }

    /// Lets what was there before fade for `dt` seconds. Returns whether it still does.
    pub fn fade(&mut self, dt: f64) -> bool {
        if let Some(past) = &mut self.past {
            past.age += dt;
        }
        self.past.take_if(|past| past.age >= CROSSING_TIME);
        self.past.is_some()
    }

    /// Has the contents turn from something else into what they are.
    pub fn emerge_from(&mut self, past: Option<Past>) {
        self.past = past;
    }

    /// What there is to see now, for something else to emerge from.
    pub fn as_past(&self) -> Option<Past> {
        Some(Past {
            texture: self.texture.clone()?,
            size: self.size,
            is_opaque: self.is_opaque(),
            is_private: false,
            age: 0.0,
        })
    }

    /// Brings the canvas up to date and returns the parts that changed. `geometry` is the
    /// part of the surface that counts. If its size changes, the old contents turn into the
    /// new ones if it is `gradual`.
    pub fn update(
        &mut self,
        renderer: &mut GlesRenderer,
        surface: &WlSurface,
        geometry: Rectangle<i32, Logical>,
        scale: f64,
        gradual: bool,
    ) -> Vec<Rectangle<i32, Physical>> {
        (self.redraw(renderer, surface, geometry, scale, gradual)).unwrap_or_else(|err| {
            warn!("cannot draw what a program shows: {err:#}");
            Vec::new()
        })
    }

    fn redraw(
        &mut self,
        renderer: &mut GlesRenderer,
        surface: &WlSurface,
        geometry: Rectangle<i32, Logical>,
        scale: f64,
        gradual: bool,
    ) -> Result<Vec<Rectangle<i32, Physical>>> {
        if self.current && self.scale == scale {
            return Ok(Vec::new());
        }
        self.current = true;

        let size: Size<i32, Physical> = geometry.size.to_physical_precise_round(scale);
        let size = Size::from((size.w.clamp(1, MAX_SIDE), size.h.clamp(1, MAX_SIDE)));
        let origin = geometry.loc.to_physical_precise_round(scale);
        let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                surface,
                Point::default() - origin,
                scale,
                1.0,
                Kind::Unspecified,
            );

        let capacity = (self.texture.as_ref()).map_or((0, 0).into(), |texture| texture.size());
        let crosses = gradual && self.size != size && self.scale == scale;
        let past = self.as_past().filter(|_| crosses);
        if size.w > capacity.w || size.h > capacity.h || past.is_some() {
            let larger = Size::from((size.w.max(capacity.w), size.h.max(capacity.h)));
            self.texture = Some(self.grown(renderer, larger)?);
            self.tracker = None;
        }
        // If the last change is not over yet, what came before that goes on fading instead
        // of coming back.
        if self.past.is_none() {
            self.past = past;
        }
        if self.size != size || self.scale != scale {
            self.tracker = None;
        }
        self.size = size;
        self.scale = scale;
        self.opaque = opaque_parts(&elements, size, scale);

        // The previous frame is still in there, unless this is a new tracker.
        let age = usize::from(self.tracker.is_some());
        let tracker = self
            .tracker
            .get_or_insert_with(|| OutputDamageTracker::new(size, scale, Transform::Normal));
        let texture = self.texture.as_mut().context("no canvas")?;
        let mut target = renderer.bind(texture)?;
        let result =
            tracker.render_output(renderer, &mut target, age, &elements, Color32F::TRANSPARENT)?;
        let changed = result.damage.cloned().unwrap_or_default();
        self.version += u64::from(!changed.is_empty());
        Ok(changed)
    }

    /// A larger texture that still shows everything the current one does. Until
    /// the client fills the rest, its last pixels continue there. One can see through all
    /// of it as before.
    fn grown(&self, renderer: &mut GlesRenderer, size: Size<i32, Buffer>) -> Result<GlesTexture> {
        let mut texture: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, size)
            .context("cannot create a canvas")?;
        let size = Size::from((size.w, size.h));
        let everything = [Rectangle::from_size(size)];
        let mut target = renderer.bind(&mut texture)?;
        let mut frame = renderer.render(&mut target, size, Transform::Normal)?;
        frame.clear(Color32F::TRANSPARENT, &everything)?;
        if let Some(old) = &self.texture {
            // Start and length, first in the old texture and then in the new one.
            let spans = |old: i32, new: i32| {
                let last_pixel = (f64::from(old) - 0.5, 0.01);
                [
                    ((0.0, old.into()), (0, old)),
                    (last_pixel, (old, new - old)),
                ]
            };
            for (from_x, x) in spans(old.width() as i32, size.w) {
                for (from_y, y) in spans(old.height() as i32, size.h) {
                    let from =
                        Rectangle::new((from_x.0, from_y.0).into(), (from_x.1, from_y.1).into());
                    let to = Rectangle::new((x.0, y.0).into(), (x.1, y.1).into());
                    if !to.is_empty() {
                        let all = [Rectangle::from_size(to.size)];
                        let normal = Transform::Normal;
                        frame.render_texture_from_to(
                            old,
                            from,
                            to,
                            &all,
                            &[],
                            normal,
                            1.0,
                            None,
                            &[],
                        )?;
                    }
                }
            }
        }
        let _ = frame.finish()?;
        drop(target);
        Ok(texture)
    }
}

/// The parts of something with this size that one cannot see through.
pub fn opaque_parts(
    elements: &[impl Element],
    size: Size<i32, Physical>,
    scale: f64,
) -> Vec<Rectangle<i32, Physical>> {
    let area = Rectangle::from_size(size);
    let parts = elements.iter().flat_map(|element| {
        let start = element.geometry(scale.into()).loc;
        let regions = element.opaque_regions(scale.into()).into_iter();
        regions.map(move |rect| Rectangle::new(rect.loc + start, rect.size))
    });
    parts.filter_map(|rect| rect.intersection(area)).collect()
}

/// Whether `parts` leave nothing out of something with this size.
pub fn covers(parts: &[Rectangle<i32, Physical>], size: Size<i32, Physical>) -> bool {
    let whole = Rectangle::from_size(size);
    whole.subtract_rects(parts.iter().copied()).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::backend::renderer::element::Id;
    use smithay::backend::renderer::element::solid::SolidColorRenderElement;

    #[test]
    fn one_can_see_through_a_surface_unless_what_is_opaque_covers_all_of_it() {
        let size = Size::from((100, 80));
        let part = |x, w, alpha| {
            let area = Rectangle::new((x, 0).into(), (w, 80).into());
            let color = Color32F::new(0.0, 0.0, 0.0, alpha);
            SolidColorRenderElement::new(Id::new(), area, 0_usize, color, Kind::Unspecified)
        };
        let is_covered = |parts: &[SolidColorRenderElement]| {
            let opaque = opaque_parts(parts, size, 1.25);
            let area = Rectangle::from_size(size);
            assert!(opaque.iter().all(|part| area.contains_rect(*part)));
            covers(&opaque, size)
        };
        assert!(is_covered(&[part(0, 100, 1.0)]));
        assert!(!is_covered(&[part(0, 100, 0.5)]));
        // It counts where they are, and not only how large.
        assert!(is_covered(&[part(0, 60, 1.0), part(60, 60, 1.0)]));
        assert!(!is_covered(&[part(0, 60, 1.0), part(60, 60, 0.5)]));
        assert!(!is_covered(&[part(0, 60, 1.0), part(0, 60, 1.0)]));
    }

    #[test]
    fn a_window_is_opaque_if_its_parts_leave_nothing_out() {
        let part = |x, y, w, h| Rectangle::new((x, y).into(), (w, h).into());
        let size = Size::from((100, 80));
        assert!(!covers(&[], size));
        assert!(covers(&[part(0, 0, 100, 80)], size));
        assert!(covers(&[part(0, 0, 60, 80), part(50, 0, 50, 80)], size));
        assert!(!covers(&[part(0, 0, 60, 80), part(61, 0, 39, 80)], size));
        assert!(!covers(&[part(0, 0, 100, 79)], size));
    }
}
