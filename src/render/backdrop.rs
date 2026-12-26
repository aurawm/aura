//! A picture that covers a whole output, behind everything else.

use smithay::backend::renderer::Texture;
use smithay::backend::renderer::element::{Element, Id, RenderElement};
use smithay::backend::renderer::gles::{GlesError, GlesFrame, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::{CommitCounter, OpaqueRegions};
use smithay::utils::{Buffer, Physical, Rectangle, Scale, Size, Transform};

/// It never changes. Another picture is another backdrop.
#[derive(Debug, Clone)]
pub struct Backdrop {
    id: Id,
    texture: GlesTexture,
    size: Size<i32, Physical>,
}

impl Backdrop {
    pub fn new(texture: GlesTexture) -> Self {
        let size = texture.size();
        Self {
            id: Id::new(),
            texture,
            size: (size.w, size.h).into(),
        }
    }

    /// Stretched to another size, if the output has just changed its own.
    pub fn covering(&self, size: Size<i32, Physical>) -> Self {
        Self {
            size,
            ..self.clone()
        }
    }
}

impl Element for Backdrop {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        CommitCounter::default()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size(self.texture.size().to_f64())
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        Rectangle::from_size(self.size)
    }

    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        OpaqueRegions::from_slice(&[Rectangle::from_size(self.size)])
    }
}

impl RenderElement<GlesRenderer> for Backdrop {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        let (texture, normal) = (&self.texture, Transform::Normal);
        frame.render_texture_from_to(
            texture,
            src,
            dst,
            damage,
            opaque_regions,
            normal,
            1.0,
            None,
            &[],
        )
    }
}
