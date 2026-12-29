//! What the pointer looks like.

use std::collections::HashMap;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::memory::{
    MemoryRenderBuffer, MemoryRenderBufferRenderElement,
};
use smithay::backend::renderer::element::surface::render_elements_from_surface_tree;
use smithay::backend::renderer::element::utils::RescaleRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{IsAlive, Physical, Point, Transform};
use smithay::wayland::compositor::with_states;
use tracing::warn;
use xcursor::CursorTheme;
use xcursor::parser::parse_xcursor;

use super::SceneElement;
use crate::config;

const DEFAULT_SIZE: u32 = 24;

pub struct Cursor {
    theme: CursorTheme,
    size: u32,
    /// Loaded cursors by name and size in physical px.
    sprites: HashMap<(CursorIcon, u32), Sprite>,
    /// What the client under the pointer asked for.
    pub image: CursorImageStatus,
    /// The same for a pen, as long as there is one in a program that knows about them.
    pub pen: Option<CursorImageStatus>,
    /// Takes precedence while the pointer is busy moving or resizing a window.
    pub busy: Option<CursorIcon>,
    /// Whether it is out of the way because somebody types.
    is_aside: bool,
}

struct Sprite {
    buffer: MemoryRenderBuffer,
    hotspot: Point<f64, Physical>,
}

impl Cursor {
    pub fn new(config: &config::Cursor) -> Self {
        let theme = match config.theme.as_str() {
            "" => std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into()),
            name => name.into(),
        };
        let size = match config.size {
            0 => std::env::var("XCURSOR_SIZE")
                .ok()
                .and_then(|size| size.parse().ok())
                .map_or(DEFAULT_SIZE, |size: u32| size.clamp(8, 256)),
            size => size.into(),
        };
        Self {
            theme: CursorTheme::load(&theme),
            size,
            sprites: HashMap::new(),
            image: CursorImageStatus::default_named(),
            pen: None,
            busy: None,
            is_aside: false,
        }
    }

    /// Changes the theme and the size. What is shown stays, because nobody would say it
    /// again before the pointer goes somewhere else.
    pub fn reconfigure(&mut self, config: &config::Cursor) {
        *self = Self {
            image: std::mem::replace(&mut self.image, CursorImageStatus::Hidden),
            pen: self.pen.take(),
            busy: self.busy,
            ..Self::new(config)
        };
    }

    /// Hides it until the mouse is used again. Says whether that changes anything.
    pub fn step_aside(&mut self) -> bool {
        !std::mem::replace(&mut self.is_aside, true)
    }

    /// The other way round.
    pub fn come_back(&mut self) -> bool {
        std::mem::take(&mut self.is_aside)
    }

    /// What a program draws for it, even if it is out of the way.
    pub fn surface(&self) -> Option<&WlSurface> {
        match self.pen.as_ref().unwrap_or(&self.image) {
            CursorImageStatus::Surface(surface) => Some(surface),
            _ => None,
        }
    }

    /// The image to show right now.
    pub fn current(&self) -> CursorImageStatus {
        match (&self.busy, self.pen.as_ref().unwrap_or(&self.image)) {
            (Some(icon), _) => CursorImageStatus::Named(*icon),
            (None, _) if self.is_aside => CursorImageStatus::Hidden,
            (None, CursorImageStatus::Surface(surface)) if !surface.alive() => {
                CursorImageStatus::default_named()
            }
            (None, image) => image.clone(),
        }
    }

    /// Elements that draw the pointer at `position`.
    pub fn elements(
        &mut self,
        renderer: &mut GlesRenderer,
        position: Point<f64, Physical>,
        scale: f64,
    ) -> Vec<SceneElement> {
        match self.current() {
            CursorImageStatus::Surface(surface) => {
                let hotspot = with_states(&surface, |states| {
                    states
                        .data_map
                        .get::<CursorImageSurfaceData>()
                        .map(|data| data.lock().unwrap().hotspot)
                        .unwrap_or_default()
                });
                let hotspot: Point<f64, Physical> = hotspot.to_f64().to_physical(scale);
                let position: Point<i32, Physical> = (position - hotspot).to_i32_round();
                render_elements_from_surface_tree(
                    renderer,
                    &surface,
                    position,
                    scale,
                    1.0,
                    Kind::Cursor,
                )
            }
            CursorImageStatus::Named(icon) => {
                let size = (f64::from(self.size) * scale).round() as u32;
                let theme = &self.theme;
                let sprite = self
                    .sprites
                    .entry((icon, size))
                    .or_insert_with(|| Sprite::load(theme, icon, size));
                let position: Point<i32, Physical> = (position - sprite.hotspot).to_i32_round();
                let element = MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    position.to_f64(),
                    &sprite.buffer,
                    None,
                    None,
                    None,
                    Kind::Cursor,
                );
                // The sprite has the right size already, and would get larger again.
                let undo =
                    |element| RescaleRenderElement::from_element(element, position, 1.0 / scale);
                match element.map(undo) {
                    Ok(element) => vec![element.into()],
                    Err(err) => {
                        warn!("cannot draw the cursor: {err}");
                        Vec::new()
                    }
                }
            }
            CursorImageStatus::Hidden => Vec::new(),
        }
    }
}

impl Sprite {
    fn load(theme: &CursorTheme, icon: CursorIcon, size: u32) -> Self {
        let names = std::iter::once(icon.name())
            .chain(icon.alt_names().iter().copied())
            .chain(["default", "left_ptr"]);
        let image = names
            .filter_map(|name| theme.load_icon(name))
            .filter_map(|path| std::fs::read(path).ok())
            .filter_map(|data| parse_xcursor(&data))
            .find_map(|images| {
                images
                    .into_iter()
                    .min_by_key(|image| image.size.abs_diff(size))
            });
        match image {
            // The file has BGRA bytes, which is what DRM calls Argb8888.
            Some(image) => Self::new(
                &image.pixels_rgba,
                (image.width as i32, image.height as i32),
                (image.xhot as i32, image.yhot as i32),
            ),
            None => Self::arrow(size as i32),
        }
    }

    fn new(pixels: &[u8], size: (i32, i32), hotspot: (i32, i32)) -> Self {
        Self {
            buffer: MemoryRenderBuffer::from_slice(
                pixels,
                Fourcc::Argb8888,
                size,
                1,
                Transform::Normal,
                None,
            ),
            hotspot: Point::from(hotspot).to_f64(),
        }
    }

    /// A plain arrow, in case there is no cursor theme at all.
    fn arrow(size: i32) -> Self {
        let mut pixels = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let inside = |inset: i32| x >= inset && x + inset < y && x + y + inset < size;
                pixels.extend(match () {
                    _ if inside(1) => [0xff; 4],
                    _ if inside(0) => [0, 0, 0, 0xff],
                    _ => [0; 4],
                });
            }
        }
        Self::new(&pixels, (size, size), (0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_theme_does_not_change_what_is_shown() {
        let mut cursor = Cursor::new(&config::Cursor::default());
        cursor.image = CursorImageStatus::Named(CursorIcon::Text);
        cursor.busy = Some(CursorIcon::Grabbing);
        cursor.reconfigure(&config::Cursor {
            size: 48,
            ..Default::default()
        });
        assert_eq!(cursor.size, 48);
        let named = CursorImageStatus::Named;
        assert_eq!(cursor.current(), named(CursorIcon::Grabbing));
        cursor.busy = None;
        assert_eq!(cursor.current(), named(CursorIcon::Text));
    }
}
