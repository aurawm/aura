//! What is behind a window that can be seen through, out of focus like behind frosted
//! glass.
//!
//! It is a picture of its own that is ready before the window is drawn, and not made of
//! what is on the screen at that moment. So it does not matter which parts of the
//! screen are drawn again, or into which buffer.

use anyhow::{Context, Result, anyhow};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::utils::{Relocate, RelocateRenderElement};
use smithay::backend::renderer::gles::{
    GlesRenderer, GlesTexProgram, GlesTexture, Uniform, UniformName, UniformType,
};
use smithay::backend::renderer::{Bind, Color32F, Frame, Offscreen, Renderer, Texture};
use smithay::utils::{Buffer, Physical, Point, Rectangle, Size, Transform};

use super::SceneElement;

/// A bell curve this narrow, in px, can still be drawn at the size it has. Wider ones
/// are drawn at half the size, or half of that, where they are half as wide.
const NARROW: f64 = 2.5;
/// Textures for windows that change their size are larger than they have to be by up to
/// this many px, so that not every frame needs a new one.
const SPARE: i32 = 64;
/// What it adds to the unrest of a picture to be drawn again. Each frame without that
/// takes 1 away, so a blinking cursor does not count, but a video does.
const REDRAWN: u32 = 8;
const RESTLESS: u32 = 4 * REDRAWN;

/// How far things are smeared.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Smear {
    /// How often the picture is halved before.
    halvings: u32,
    /// Standard deviation of the bell curve, in px of the smaller picture.
    sigma: f64,
}

impl Smear {
    /// `blur` is where the bell curve has nearly ended, at two standard deviations.
    fn new(blur: f64) -> Self {
        let sigma = blur / 2.0;
        let halvings = (sigma / NARROW).log2().floor().max(0.0);
        Self {
            halvings: halvings as u32,
            sigma: sigma / halvings.exp2(),
        }
    }

    /// Px of the screen for each px of the smaller picture.
    fn ratio(&self) -> i32 {
        1 << self.halvings
    }

    /// How far, in px of the screen, anything can be seen from where it is. Besides the
    /// curve that is a px for the second one of a pair, one for being anywhere in a
    /// smaller px, and one for the mix of two of those.
    fn reach(&self) -> i32 {
        ((3.0 * self.sigma).ceil() as i32 + 3) * self.ratio()
    }
}

/// Everything that the picture depends on, besides what is behind the window.
#[derive(Debug, Clone, PartialEq)]
struct View {
    output: String,
    scale: f64,
    /// The part of the output.
    area: Rectangle<i32, Physical>,
    smear: Smear,
    /// Shows where nothing else does.
    background: Color32F,
}

/// Which part of an output is wanted, and how.
#[derive(Debug, Clone, Copy)]
pub struct Order<'a> {
    pub output: &'a str,
    pub scale: f64,
    pub size: Size<i32, Physical>,
    /// What will be covered with frost.
    pub place: Rectangle<i32, Physical>,
    /// In px. More than 0.
    pub blur: f64,
    pub background: Color32F,
}

impl Order<'_> {
    /// Everything that leaves a trace in the frost, wherever that is seen.
    pub fn around(&self) -> Rectangle<i32, Physical> {
        grown(self.place, Smear::new(self.blur).reach())
    }

    /// Nothing if all of it is out of sight.
    fn view(&self) -> Option<View> {
        let smear = Smear::new(self.blur);
        let mut area = (self.around()).intersection(Rectangle::from_size(self.size))?;
        // Always the same px end up together in a smaller one, whichever way the window
        // moves. Otherwise it would flicker.
        let ratio = smear.ratio();
        let start = Point::from((area.loc.x / ratio * ratio, area.loc.y / ratio * ratio));
        area.size += (area.loc - start).to_size();
        area.loc = start;
        Some(View {
            output: self.output.into(),
            scale: self.scale,
            area,
            smear,
            background: self.background,
        })
    }
}

/// The picture behind one window, or behind all tiles of an output.
#[derive(Debug, Default)]
pub struct Pane {
    view: Option<View>,
    tracker: Option<OutputDamageTracker>,
    texture: Option<GlesTexture>,
    /// How often it had to be drawn again lately, although it shows the same place.
    unrest: u32,
}

/// What a window needs to show such a picture.
#[derive(Debug, Clone)]
pub struct Frost {
    pub texture: GlesTexture,
    /// The part of the texture that is in use, in its px.
    pub part: Size<i32, Buffer>,
    /// Where that begins on the output.
    pub start: Point<i32, Physical>,
    /// Px of the output for each px of the texture.
    pub ratio: i32,
}

impl Pane {
    /// Brings the picture up to date with what is `behind`, front to back. Returns where
    /// on the output it looks different than before.
    pub fn update(
        &mut self,
        renderer: &mut GlesRenderer,
        lens: &mut Lens,
        order: &Order,
        behind: &[SceneElement],
    ) -> Result<Vec<Rectangle<i32, Physical>>> {
        let Some(view) = order.view() else {
            *self = Self::default();
            return Ok(Vec::new());
        };
        let is_same_place = self.view.as_ref() == Some(&view);
        if !is_same_place {
            self.tracker = None;
        }
        let (area, smear) = (view.area, view.smear);
        let elements: Vec<_> = (behind.iter())
            .map(|element| {
                let offset = Point::default() - area.loc;
                RelocateRenderElement::from_element(element, offset, Relocate::Relative)
            })
            .collect();
        let tracker = self.tracker.get_or_insert_with(|| {
            OutputDamageTracker::new(area.size, view.scale, Transform::Normal)
        });
        let (changed, _) = tracker.damage_output(1, &elements)?;
        let Some(changed) = changed.cloned() else {
            self.unrest = self.unrest.saturating_sub(1);
            return Ok(Vec::new());
        };
        if is_same_place {
            self.unrest = (self.unrest + REDRAWN).min(2 * RESTLESS);
        }
        // Should this fail, all of it is drawn the next time.
        self.view = None;
        let sharp = lens.level(renderer, 0, (area.size.w, area.size.h).into())?;
        let mut target = renderer.bind(sharp)?;
        OutputDamageTracker::new(area.size, view.scale, Transform::Normal)
            .render_output(renderer, &mut target, 0, &elements, view.background)
            .map_err(|err| anyhow!("{err}"))?;
        drop(target);
        lens.smear(renderer, area.size, smear, &mut self.texture)?;
        self.view = Some(view);

        let moved = |rect: Rectangle<i32, _>| Rectangle::new(rect.loc + area.loc, rect.size);
        Ok((changed.into_iter())
            .map(|rect| grown(moved(rect), smear.reach()))
            .collect())
    }

    /// Whether what is behind it changes all the time, so that a larger picture would only
    /// be more work.
    pub fn is_restless(&self) -> bool {
        self.unrest >= RESTLESS
    }

    pub fn frost(&self) -> Option<Frost> {
        let (view, texture) = (self.view.as_ref()?, self.texture.as_ref()?);
        Some(Frost {
            texture: texture.clone(),
            part: halved(view.area.size, view.smear.halvings),
            start: view.area.loc,
            ratio: view.smear.ratio(),
        })
    }
}

/// What it takes to make such pictures.
#[derive(Debug)]
pub struct Lens {
    program: GlesTexProgram,
    /// The sharp picture, half of it, half of that and so on. Nothing in them is needed
    /// after a picture is done.
    levels: Vec<Option<GlesTexture>>,
}

impl Lens {
    pub fn new(renderer: &mut GlesRenderer) -> Result<Self> {
        let uniforms = [
            UniformName::new("u_whole", UniformType::_2f),
            UniformName::new("u_part", UniformType::_2f),
            UniformName::new("u_along", UniformType::_2f),
            UniformName::new("u_sigma", UniformType::_1f),
        ];
        let program = renderer
            .compile_custom_texture_shader(include_str!("frost.frag"), &uniforms)
            .context("cannot compile the shader for frost")?;
        Ok(Self {
            program,
            levels: Vec::new(),
        })
    }

    /// Gives the memory back until it is needed again.
    pub fn put_away(&mut self) {
        self.levels.clear();
    }

    fn level(
        &mut self,
        renderer: &mut GlesRenderer,
        index: usize,
        size: Size<i32, Buffer>,
    ) -> Result<&mut GlesTexture> {
        if self.levels.len() <= index {
            self.levels.resize(index + 1, None);
        }
        with_room(&mut self.levels[index], renderer, size)
    }

    /// Smears what is in the first level, and puts it into `result`.
    fn smear(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<i32, Physical>,
        smear: Smear,
        result: &mut Option<GlesTexture>,
    ) -> Result<()> {
        let last = smear.halvings as usize;
        for index in 0..last {
            let from = self.levels[index].clone().context("nothing to smear")?;
            let part = halved(size, index as u32);
            let half = halved(size, index as u32 + 1);
            self.level(renderer, index + 1, half)?;
            let to = self.levels[index + 1].as_mut().context("no texture")?;
            draw(renderer, &self.program, (&from, part), (to, half), None)?;
        }
        let part = halved(size, smear.halvings);
        let small = self.levels[last].clone().context("nothing to smear")?;
        let across = Some(((1.0, 0.0), smear.sigma));
        let down = Some(((0.0, 1.0), smear.sigma));
        self.level(renderer, last + 1, part)?;
        let half_done = self.levels[last + 1].as_mut().context("no texture")?;
        draw(
            renderer,
            &self.program,
            (&small, part),
            (half_done, part),
            across,
        )?;
        let result = with_room(result, renderer, part)?;
        draw(
            renderer,
            &self.program,
            (half_done, part),
            (result, part),
            down,
        )
    }
}

/// Fills a part of one texture with a part of another one. If they do not have the same
/// size it is half as large.
fn draw(
    renderer: &mut GlesRenderer,
    program: &GlesTexProgram,
    (from, part): (&GlesTexture, Size<i32, Buffer>),
    (to, size): (&mut GlesTexture, Size<i32, Buffer>),
    smear: Option<((f32, f32), f64)>,
) -> Result<()> {
    let ratio = if part == size { 1 } else { 2 };
    // Beyond the part in use if that has an odd size, which the shader knows about.
    let source = Rectangle::from_size((size.w * ratio, size.h * ratio).into()).to_f64();
    let area = Rectangle::from_size(Size::from((size.w, size.h)));
    let pair = |size: Size<i32, Buffer>| (size.w as f32, size.h as f32);
    let (along, sigma) = smear.unwrap_or(((0.0, 0.0), 1.0));
    let uniforms = [
        Uniform::new("u_whole", pair(from.size())),
        Uniform::new("u_part", pair(part)),
        Uniform::new("u_along", along),
        Uniform::new("u_sigma", sigma as f32),
    ];
    let mut target = renderer.bind(to)?;
    let mut frame = renderer.render(&mut target, area.size, Transform::Normal)?;
    let normal = Transform::Normal;
    frame.render_texture_from_to(
        from,
        source,
        area,
        &[area],
        &[area],
        normal,
        1.0,
        Some(program),
        &uniforms,
    )?;
    let _ = frame.finish()?;
    Ok(())
}

/// Makes sure that a texture is large enough. What was in it is lost if it was not.
fn with_room<'a>(
    texture: &'a mut Option<GlesTexture>,
    renderer: &mut GlesRenderer,
    size: Size<i32, Buffer>,
) -> Result<&'a mut GlesTexture> {
    let room = texture.as_ref().map_or((0, 0).into(), Texture::size);
    if room.w < size.w || room.h < size.h {
        let spacious = |length: i32| (length + SPARE - 1) / SPARE * SPARE;
        let larger = (spacious(size.w.max(room.w)), spacious(size.h.max(room.h)));
        *texture = Some(
            renderer
                .create_buffer(Fourcc::Abgr8888, larger.into())
                .context("cannot create a texture for frost")?,
        );
    }
    texture.as_mut().context("no texture")
}

fn halved(size: Size<i32, Physical>, times: u32) -> Size<i32, Buffer> {
    let length = |length: i32| (0..times).fold(length, |length, _| (length + 1) / 2);
    (length(size.w), length(size.h)).into()
}

fn grown(rect: Rectangle<i32, Physical>, by: i32) -> Rectangle<i32, Physical> {
    let size = (rect.size.w + 2 * by, rect.size.h + 2 * by);
    Rectangle::new(rect.loc - Point::from((by, by)), size.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_smear_is_drawn_small_and_ends_up_as_wide() {
        for blur in [1.0, 4.9, 5.0, 24.0, 40.0, 63.7, 200.0, 1600.0] {
            let smear = Smear::new(blur);
            let sigma = smear.sigma * f64::from(smear.ratio());
            assert!((sigma - blur / 2.0).abs() < 1e-9);
            // The shader looks at 16 px to each side at most.
            assert!(smear.sigma < 2.0 * NARROW && 3.0 * smear.sigma < 16.0);
            assert!(smear.halvings == 0 || smear.sigma >= NARROW);
            assert!(f64::from(smear.reach()) > 3.0 * sigma);
        }
        assert_eq!(Smear::new(4.0).ratio(), 1);
        assert_eq!(Smear::new(24.0).ratio(), 4);
    }

    #[test]
    fn a_window_needs_what_is_around_it_as_far_as_there_is_a_screen() {
        let view = |x, y, w, h| {
            let order = Order {
                output: "DP-1",
                scale: 1.0,
                size: (1600, 900).into(),
                place: Rectangle::new((x, y).into(), (w, h).into()),
                blur: 24.0,
                background: Color32F::BLACK,
            };
            order.view().map(|view| view.area)
        };
        let screen = Rectangle::from_size((1600, 900).into());
        let reach = Smear::new(24.0).reach();
        assert_eq!(view(0, 0, 1600, 900), Some(screen));
        assert_eq!(view(5000, 0, 300, 300), None);
        for x in 700..708 {
            let place = Rectangle::new((x, 401).into(), (150, 90).into());
            let area = view(x, 401, 150, 90).unwrap();
            assert!(area.contains_rect(grown(place, reach)));
            assert!(area.loc.x % 4 == 0 && area.loc.y % 4 == 0);
            assert!(area.size.w < 150 + 2 * reach + 4);
        }
        let corner = view(1500, 850, 300, 300).unwrap();
        assert!(screen.contains_rect(corner));
        assert_eq!(corner.loc + corner.size, (1600, 900).into());
    }

    #[test]
    fn small_pictures_cover_all_of_the_large_one() {
        for (w, h) in [(1600, 900), (1, 1), (1601, 899), (333, 7)] {
            let small = halved((w, h).into(), 3);
            assert!(small.w * 8 >= w && small.h * 8 >= h);
            assert!((small.w - 1) * 8 < w && (small.h - 1) * 8 < h);
        }
    }
}
