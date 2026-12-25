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
use smithay::desktop::Window;
use smithay::utils::{Buffer, Physical, Point, Rectangle, Size, Transform};
use smithay::wayland::seat::WaylandFocus;

/// Longest side of a canvas, in px. Every GPU this can run on manages this
/// much, and clients can ask for any size they like.
const MAX_SIDE: i32 = 8192;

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

    /// Parts the client promised to be fully opaque.
    pub fn opaque(&self) -> &[Rectangle<i32, Physical>] {
        &self.opaque
    }

    /// Brings the canvas up to date and returns the parts that changed.
    pub fn update(
        &mut self,
        renderer: &mut GlesRenderer,
        window: &Window,
        scale: f64,
        backdrop: Color32F,
    ) -> Result<Vec<Rectangle<i32, Physical>>> {
        if self.current && self.scale == scale {
            return Ok(Vec::new());
        }
        let Some(surface) = window.wl_surface() else {
            return Ok(Vec::new());
        };
        self.current = true;

        let geometry = window.geometry();
        let size: Size<i32, Physical> = geometry.size.to_physical_precise_round(scale);
        let size = Size::from((size.w.clamp(1, MAX_SIDE), size.h.clamp(1, MAX_SIDE)));
        let origin = geometry.loc.to_physical_precise_round(scale);
        let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                &surface,
                Point::default() - origin,
                scale,
                1.0,
                Kind::Unspecified,
            );

        let capacity = (self.texture.as_ref()).map_or((0, 0).into(), |texture| texture.size());
        if size.w > capacity.w || size.h > capacity.h {
            let larger = Size::from((size.w.max(capacity.w), size.h.max(capacity.h)));
            self.texture = Some(self.grown(renderer, larger, backdrop)?);
            self.tracker = None;
        }
        if self.size != size || self.scale != scale {
            self.tracker = None;
        }
        self.size = size;
        self.scale = scale;
        self.opaque.clear();
        let area = Rectangle::from_size(size);
        for element in &elements {
            let geometry = element.geometry(scale.into());
            self.opaque.extend(
                element
                    .opaque_regions(scale.into())
                    .into_iter()
                    .map(|mut rect| {
                        rect.loc += geometry.loc;
                        rect
                    })
                    .filter_map(|rect| rect.intersection(area)),
            );
        }

        // The previous frame is still in there, unless this is a new tracker.
        let age = usize::from(self.tracker.is_some());
        let tracker = self
            .tracker
            .get_or_insert_with(|| OutputDamageTracker::new(size, scale, Transform::Normal));
        let texture = self.texture.as_mut().context("no canvas")?;
        let mut target = renderer.bind(texture)?;
        let result =
            tracker.render_output(renderer, &mut target, age, &elements, Color32F::TRANSPARENT)?;
        Ok(result.damage.cloned().unwrap_or_default())
    }

    /// A larger texture that still shows everything the current one does. Until
    /// the client fills the rest, its last pixels continue there.
    fn grown(
        &self,
        renderer: &mut GlesRenderer,
        size: Size<i32, Buffer>,
        backdrop: Color32F,
    ) -> Result<GlesTexture> {
        let mut texture: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, size)
            .context("cannot create a canvas")?;
        let size = Size::from((size.w, size.h));
        let everything = [Rectangle::from_size(size)];
        let mut target = renderer.bind(&mut texture)?;
        let mut frame = renderer.render(&mut target, size, Transform::Normal)?;
        frame.clear(backdrop, &everything)?;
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
