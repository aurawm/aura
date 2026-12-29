//! A picture that covers a whole output, behind everything else.

use smithay::backend::renderer::Texture;
use smithay::backend::renderer::element::{Element, Id, RenderElement};
use smithay::backend::renderer::gles::{GlesError, GlesFrame, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::{CommitCounter, OpaqueRegions};
use smithay::utils::{Buffer, Physical, Rectangle, Scale, Size, Transform};

/// A picture that covers all of a screen.
#[derive(Debug, Clone)]
pub struct Backdrop {
    id: Id,
    texture: GlesTexture,
    size: Size<i32, Physical>,
    /// The part of the picture that is shown.
    part: Rectangle<f64, Buffer>,
    commit: CommitCounter,
}

impl Backdrop {
    pub fn new(texture: GlesTexture) -> Self {
        let size = texture.size();
        Self {
            id: Id::new(),
            texture,
            size: (size.w, size.h).into(),
            part: Rectangle::from_size(size.to_f64()),
            commit: CommitCounter::default(),
        }
    }

    /// Shows only some of it, and says if the picture is another one.
    pub fn look_at(&mut self, part: Rectangle<f64, Buffer>, has_changed: bool) {
        if has_changed || self.part != part {
            self.part = part;
            self.commit.increment();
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
        self.commit
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.part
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
