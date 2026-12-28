//! Windows as sheets of elastic material: a mesh that follows the simulation
//! and the program that draws a window onto it.

use std::rc::Rc;

use anyhow::{Result, bail};
use smithay::backend::renderer::Texture;
use smithay::backend::renderer::element::{Element, Id, RenderElement};
use smithay::backend::renderer::gles::{GlesError, GlesFrame, GlesRenderer, GlesTexture, ffi};
use smithay::backend::renderer::utils::{
    CommitCounter, DamageBag, DamageSet, DamageSnapshot, OpaqueRegions,
};
use smithay::utils::{Buffer, Physical, Rectangle, Scale};

use super::canvas::Past;
use super::frost::Frost;
use crate::config::Color;
use crate::geom::{Rect, Vec2, vec2};
use crate::physics::surface::{self, Nodes};

/// Cells of the mesh along each side of a deformed window, plus one around it
/// for the margin.
const CELLS: usize = 20;
/// How far inside of the rounded edge of a window its shadow ends for certain, in px.
const UNDERLAP: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
struct Vertex {
    position: [f32; 2],
    local: [f32; 2],
}

impl Vertex {
    fn new(position: Vec2, local: Vec2) -> Self {
        Self {
            position: [position.x as f32, position.y as f32],
            local: [local.x as f32, local.y as f32],
        }
    }
}

/// The shape of a sheet on an output, in physical px.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    vertices: Vec<Vertex>,
    /// Corners of the triangles.
    indices: Vec<u16>,
    bounds: Rectangle<i32, Physical>,
}

impl Mesh {
    /// A window that is neither turned nor bent, so its corners are all there is to it.
    /// `place` is where it is, and the rest as for [`Mesh::bent`].
    pub fn straight(place: Rect, size: Vec2, margin: f64) -> Self {
        let ratio = vec2(place.w / size.x.max(1.0), place.h / size.y.max(1.0));
        let local = Rect::from_min_size(Vec2::ZERO, size).inset(-margin);
        let position = |local: Vec2| place.min() + local.scale(ratio);
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
        Self {
            vertices: corners
                .map(|(x, y)| local.at(vec2(x, y)))
                .map(|local| Vertex::new(position(local), local))
                .to_vec(),
            indices: grid(2),
            bounds: pixels_around(position(local.min()), position(local.max())),
        }
    }

    /// A deformed window. `size` is what it would measure undeformed, and
    /// `margin` how far the mesh reaches beyond its edges.
    pub fn bent(nodes: &Nodes, size: Vec2, margin: f64) -> Self {
        let steps = |size: f64| {
            let over = margin / size.max(1.0);
            std::iter::once(-over)
                .chain((0..=CELLS).map(|i| i as f64 / CELLS as f64))
                .chain(std::iter::once(1.0 + over))
        };
        let mut vertices = Vec::with_capacity((CELLS + 3) * (CELLS + 3));
        let mut min = vec2(f64::MAX, f64::MAX);
        let mut max = vec2(f64::MIN, f64::MIN);
        for v in steps(size.y) {
            for u in steps(size.x) {
                let uv = vec2(u, v);
                let position = surface::eval(nodes, uv);
                min = vec2(min.x.min(position.x), min.y.min(position.y));
                max = vec2(max.x.max(position.x), max.y.max(position.y));
                vertices.push(Vertex::new(position, uv.scale(size)));
            }
        }
        Self {
            vertices,
            indices: grid(CELLS + 3),
            bounds: pixels_around(min, max),
        }
    }

    pub fn bounds(&self) -> Rectangle<i32, Physical> {
        self.bounds
    }

    /// Leaves out what is under the window anyway, for a shadow. That is most of it,
    /// and the GPU would have to go through it for nothing.
    pub fn hollow(mut self, size: Vec2, radius: f64) -> Self {
        let edge = radius + UNDERLAP;
        let (near, far) = (vec2(edge, edge), size - vec2(edge, edge));
        if near.x >= far.x || near.y >= far.y {
            return self;
        }
        if let [first, .., last] = self.vertices[..]
            && self.vertices.len() == 4
        {
            // A single cell has no middle to leave out yet. Everything about it is
            // straight, so the ones it is made of need no surface to follow.
            let position = |axis: usize, local: f32| {
                let ratio = (last.position[axis] - first.position[axis])
                    / (last.local[axis] - first.local[axis]);
                first.position[axis] + (local - first.local[axis]) * ratio
            };
            let along = [first.local[0], near.x as f32, far.x as f32, last.local[0]];
            let down = [first.local[1], near.y as f32, far.y as f32, last.local[1]];
            let row = |y: f32| {
                along.map(|x| Vertex {
                    position: [position(0, x), position(1, y)],
                    local: [x, y],
                })
            };
            self.vertices = down.into_iter().flat_map(row).collect();
            self.indices = grid(4);
        }
        let is_under = |index: &u16| {
            let [x, y] = self.vertices[usize::from(*index)].local.map(f64::from);
            // The corners of the hole itself were rounded on their way here.
            let slack = 1e-2;
            (near.x - slack..=far.x + slack).contains(&x)
                && (near.y - slack..=far.y + slack).contains(&y)
        };
        let shown = |cell: &&[u16]| !cell.iter().all(is_under);
        self.indices = (self.indices.chunks(6).filter(shown).flatten())
            .copied()
            .collect();
        self
    }
}

/// All pixels that something between `min` and `max` touches.
fn pixels_around(min: Vec2, max: Vec2) -> Rectangle<i32, Physical> {
    // Far beyond any screen, but not so far that integers overflow.
    let limit = |v: f64| v.clamp(-1e6, 1e6) as i32;
    let loc = (limit(min.x.floor()), limit(min.y.floor()));
    let end = (limit(max.x.ceil()), limit(max.y.ceil()));
    Rectangle::new(loc.into(), (end.0 - loc.0, end.1 - loc.1).into())
}

/// The triangles between `side` × `side` vertices, two for each cell.
fn grid(side: usize) -> Vec<u16> {
    let mut indices = Vec::with_capacity((side - 1) * (side - 1) * 6);
    for row in 0..side - 1 {
        for column in 0..side - 1 {
            let a = (row * side + column) as u16;
            let below = a + side as u16;
            indices.extend([a, a + 1, below, below, a + 1, below + 1]);
        }
    }
    indices
}

/// What there is to see on a sheet.
#[derive(Debug)]
pub enum Layer {
    Contents(Contents),
    Fill,
    Shadow,
}

/// The pixels of a window. The rectangles are relative to the bounds of the
/// mesh.
#[derive(Debug, Clone)]
pub struct Contents {
    pub texture: GlesTexture,
    /// The tabs above it.
    pub strip: Option<GlesTexture>,
    /// What they are turning from.
    pub past: Option<Past>,
    /// The parts that need drawing even though the sheet itself is the same.
    pub changed: Vec<Rectangle<i32, Physical>>,
    pub opaque: Vec<Rectangle<i32, Physical>>,
}

/// What can be seen through a window whose contents are not opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behind {
    /// Whatever is there, as it is.
    Clear,
    /// What is behind all tiles, out of focus.
    Ground,
    /// Everything that is there, out of focus.
    Everything,
}

/// How to paint a sheet. Lengths are in physical px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Size of the undeformed window, border included.
    pub size: Vec2,
    pub radius: f64,
    pub border: f64,
    pub colors: [Color; 2],
    pub fill: Color,
    /// Opacity of the whole sheet.
    pub alpha: f64,
    /// Opacity of the contents alone, how much darker they are, and what is to be seen
    /// through them.
    pub opacity: f64,
    pub dim: f64,
    pub behind: Behind,
    /// Whether nothing shows where the contents are clear, not even what is behind them out
    /// of focus. Panels are not as large as their surfaces.
    pub has_holes: bool,
    /// How much of what was there before the contents changed can still be seen.
    pub past: f64,
    /// Part of the texture that shows the window.
    pub contents: Vec2,
    /// How much of the tabs shows.
    pub head: f64,
    pub supersample: bool,
    /// How far it is tilted, in radians, towards the side further away.
    pub tilt: Vec2,
    /// How strongly it reflects the light then.
    pub glare: f64,
    /// Offset and softness of the shadow.
    pub offset: Vec2,
    pub spread: f64,
}

impl Default for Style {
    /// Nothing special about it, and nothing to see either.
    fn default() -> Self {
        let clear = Color([0.0; 4]);
        Self {
            size: Vec2::ZERO,
            radius: 0.0,
            border: 0.0,
            colors: [clear; 2],
            fill: clear,
            alpha: 1.0,
            opacity: 1.0,
            dim: 0.0,
            behind: Behind::Clear,
            has_holes: false,
            past: 0.0,
            contents: Vec2::ZERO,
            head: 0.0,
            supersample: false,
            tilt: Vec2::ZERO,
            glare: 0.0,
            offset: Vec2::ZERO,
            spread: 0.0,
        }
    }
}

/// Keeps track of what a sheet looked like in earlier frames, so that only
/// what changed gets drawn again.
#[derive(Debug)]
pub struct Memory {
    id: Id,
    damage: DamageBag<i32, Physical>,
    last: Option<(Rc<Mesh>, Style)>,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            id: Id::new(),
            damage: DamageBag::default(),
            last: None,
        }
    }
}

impl Memory {
    /// Makes the element for this frame.
    pub fn sheet(&mut self, painter: &Painter, layer: Layer, mesh: Mesh, style: Style) -> Sheet {
        let (program, mut contents) = match layer {
            Layer::Contents(contents) => (&painter.contents, Some(contents)),
            Layer::Fill => (&painter.fill, None),
            Layer::Shadow => (&painter.shadow, None),
        };
        let changed = contents.as_mut().map(|it| std::mem::take(&mut it.changed));
        let mesh = match &self.last {
            Some((last, last_style)) if **last == mesh && *last_style == style => {
                self.damage.add(changed.unwrap_or_default());
                last.clone()
            }
            _ => {
                self.damage.add([Rectangle::from_size(mesh.bounds.size)]);
                Rc::new(mesh)
            }
        };
        self.last = Some((mesh.clone(), style));
        Sheet {
            id: self.id.clone(),
            damage: self.damage.snapshot(),
            program: program.clone(),
            mesh,
            style,
            contents,
            frost: None,
        }
    }

    /// Lets a sheet be drawn again where what is behind it has changed. `changed` is
    /// relative to the output.
    pub fn uncover(&mut self, sheet: &mut Sheet, changed: &[Rectangle<i32, Physical>]) {
        let bounds = sheet.mesh.bounds;
        let parts = changed.iter().filter_map(|rect| rect.intersection(bounds));
        self.damage.add(parts.map(|mut rect| {
            rect.loc -= bounds.loc;
            rect
        }));
        sheet.damage = self.damage.snapshot();
    }
}

/// One layer of a window in one frame.
#[derive(Debug, Clone)]
pub struct Sheet {
    id: Id,
    damage: DamageSnapshot<i32, Physical>,
    program: Rc<Program>,
    mesh: Rc<Mesh>,
    style: Style,
    contents: Option<Contents>,
    frost: Option<Frost>,
}

impl Sheet {
    pub fn bounds(&self) -> Rectangle<i32, Physical> {
        self.mesh.bounds
    }

    /// Has to be called for sheets that are not supposed to be clear. Without a picture
    /// they are, and then they hide nothing.
    pub fn set_frost(&mut self, frost: Option<Frost>) {
        if let Some(contents) = self.contents.as_mut().filter(|_| frost.is_none()) {
            contents.opaque.clear();
        }
        self.frost = frost;
    }

    /// The same with nothing in it from what is behind it.
    pub fn without_frost(&self) -> Self {
        let mut sheet = self.clone();
        sheet.set_frost(None);
        sheet
    }
}

impl Element for Sheet {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.damage.current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size((1.0, 1.0).into())
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.mesh.bounds
    }

    fn damage_since(
        &self,
        _scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.damage.damage_since(commit).unwrap_or_else(|| {
            DamageSet::from_slice(&[Rectangle::from_size(self.mesh.bounds.size)])
        })
    }

    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let opaque = self.contents.as_ref().map(|it| it.opaque.as_slice());
        OpaqueRegions::from_slice(opaque.unwrap_or_default())
    }
}

impl RenderElement<GlesRenderer> for Sheet {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        _src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        let projection = *frame.projection();
        frame.with_context(|gl| unsafe {
            let mut viewport = [0; 4];
            gl.GetIntegerv(ffi::VIEWPORT, viewport.as_mut_ptr());
            let clip = Clip {
                projection,
                viewport: [viewport[2], viewport[3]],
            };

            // The mesh knows where it belongs on the output. A picture of only a
            // part of that starts somewhere else.
            let shift = dst.loc - self.mesh.bounds.loc;
            let projection = shifted(projection, shift.x as f32, shift.y as f32);
            let program = &self.program;
            program.bind(gl, &projection, self);

            let stride = size_of::<Vertex>() as i32;
            let start = self.mesh.vertices.as_ptr();
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.BindBuffer(ffi::ELEMENT_ARRAY_BUFFER, 0);
            for (attribute, pointer) in [
                (program.a_position, &raw const (*start).position),
                (program.a_local, &raw const (*start).local),
            ] {
                gl.EnableVertexAttribArray(attribute);
                gl.VertexAttribPointer(
                    attribute,
                    2,
                    ffi::FLOAT,
                    ffi::FALSE,
                    stride,
                    pointer.cast(),
                );
                // Smithay draws with instancing and leaves its divisors set.
                if gl.VertexAttribDivisor.is_loaded() {
                    gl.VertexAttribDivisor(attribute, 0);
                }
            }

            let indices = &self.mesh.indices;
            for rect in damage {
                let [x, y, w, h] = clip.scissor(Rectangle::new(rect.loc + dst.loc, rect.size));
                gl.Scissor(x, y, w, h);
                gl.DrawElements(
                    ffi::TRIANGLES,
                    indices.len() as i32,
                    ffi::UNSIGNED_SHORT,
                    indices.as_ptr().cast(),
                );
            }

            gl.Scissor(0, 0, viewport[2], viewport[3]);
            gl.DisableVertexAttribArray(program.a_position);
            gl.DisableVertexAttribArray(program.a_local);
            for unit in [ffi::TEXTURE3, ffi::TEXTURE2, ffi::TEXTURE1, ffi::TEXTURE0] {
                gl.ActiveTexture(unit);
                gl.BindTexture(ffi::TEXTURE_2D, 0);
            }
            gl.UseProgram(0);
        })
    }
}

/// Moves everything by (`x`, `y`) before it is projected.
fn shifted(mut projection: [f32; 9], x: f32, y: f32) -> [f32; 9] {
    for i in 0..3 {
        projection[6 + i] += projection[i] * x + projection[3 + i] * y;
    }
    projection
}

/// Turns a rectangle on the output into one on the framebuffer, which may be
/// flipped or rotated.
struct Clip {
    projection: [f32; 9],
    viewport: [i32; 2],
}

impl Clip {
    fn scissor(&self, rect: Rectangle<i32, Physical>) -> [i32; 4] {
        let project = |x: i32, y: i32| {
            let m = &self.projection;
            let (x, y) = (x as f32, y as f32);
            [
                (m[0] * x + m[3] * y + m[6] + 1.0) * 0.5 * self.viewport[0] as f32,
                (m[1] * x + m[4] * y + m[7] + 1.0) * 0.5 * self.viewport[1] as f32,
            ]
            .map(|v| v.round() as i32)
        };
        let a = project(rect.loc.x, rect.loc.y);
        let b = project(rect.loc.x + rect.size.w, rect.loc.y + rect.size.h);
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            (a[0] - b[0]).abs(),
            (a[1] - b[1]).abs(),
        ]
    }
}

/// The GL programs, one per [`Layer`].
#[derive(Debug)]
pub struct Painter {
    contents: Rc<Program>,
    fill: Rc<Program>,
    shadow: Rc<Program>,
}

impl Painter {
    pub fn new(renderer: &mut GlesRenderer) -> Result<Self> {
        renderer.with_context(|gl| {
            let program = |define| unsafe { Program::new(gl, define).map(Rc::new) };
            Ok(Self {
                contents: program("CONTENTS")?,
                fill: program("FILL")?,
                shadow: program("SHADOW")?,
            })
        })?
    }
}

/// Where a program has its uniforms, by the names they have in the shader.
macro_rules! uniforms {
    ($($name:ident)*) => {
        #[derive(Debug)]
        struct Uniforms {
            $($name: i32,)*
        }

        impl Uniforms {
            /// Those that a program does not have get location -1, which GL ignores when
            /// they are set.
            ///
            /// # Safety
            /// The context `gl` belongs to must be current.
            unsafe fn of(program: u32, gl: &ffi::Gles2) -> Self {
                let find = |name: &str| unsafe {
                    gl.GetUniformLocation(program, name.as_ptr().cast())
                };
                Self {
                    $($name: find(concat!(stringify!($name), "\0")),)*
                }
            }
        }
    };
}

uniforms! {
    u_projection u_size u_radius u_border u_color u_color_end u_fill u_alpha
    u_texture u_texture_size u_contents u_supersample u_holes u_opacity u_dim
    u_strip u_strip_size u_head
    u_past u_past_size u_past_part u_past_left
    u_frosted u_frost u_frost_size u_frost_part u_frost_start u_frost_ratio
    u_offset u_spread u_tilt u_glare
}

#[derive(Debug)]
struct Program {
    id: u32,
    a_position: u32,
    a_local: u32,
    uniforms: Uniforms,
}

impl Program {
    /// # Safety
    /// The context `gl` belongs to must be current.
    unsafe fn new(gl: &ffi::Gles2, define: &str) -> Result<Self> {
        unsafe {
            let head = format!("#version 100\n#define {define}\n");
            let vertex = compile(gl, ffi::VERTEX_SHADER, &head, include_str!("sheet.vert"))?;
            let fragment = compile(gl, ffi::FRAGMENT_SHADER, &head, include_str!("sheet.frag"))?;
            let id = gl.CreateProgram();
            gl.AttachShader(id, vertex);
            gl.AttachShader(id, fragment);
            gl.LinkProgram(id);
            gl.DeleteShader(vertex);
            gl.DeleteShader(fragment);

            let mut linked = 0;
            gl.GetProgramiv(id, ffi::LINK_STATUS, &mut linked);
            if linked == 0 {
                bail!("cannot link the {define} program");
            }

            let attribute = |name: &str| gl.GetAttribLocation(id, name.as_ptr().cast()) as u32;
            Ok(Self {
                id,
                a_position: attribute("a_position\0"),
                a_local: attribute("a_local\0"),
                uniforms: Uniforms::of(id, gl),
            })
        }
    }

    /// # Safety
    /// The context the program was made with must be current.
    unsafe fn bind(&self, gl: &ffi::Gles2, projection: &[f32; 9], sheet: &Sheet) {
        let (at, style) = (&self.uniforms, &sheet.style);
        let contents = sheet.contents.as_ref();
        let strip = contents.and_then(|contents| contents.strip.as_ref());
        let past = contents.and_then(|contents| contents.past.as_ref());
        let frost = sheet.frost.as_ref();
        unsafe {
            let color = |at, color: Color| gl.Uniform4fv(at, 1, color.0.as_ptr());
            let number = |at, v: f64| gl.Uniform1f(at, v as f32);
            let flag = |at, v: bool| gl.Uniform1f(at, f32::from(u8::from(v)));
            let point = |at, v: Vec2| gl.Uniform2f(at, v.x as f32, v.y as f32);

            gl.UseProgram(self.id);
            gl.UniformMatrix3fv(at.u_projection, 1, ffi::FALSE, projection.as_ptr());
            point(at.u_size, style.size);
            number(at.u_radius, style.radius);
            number(at.u_border, style.border);
            color(at.u_color, style.colors[0]);
            color(at.u_color_end, style.colors[1]);
            color(at.u_fill, style.fill);
            number(at.u_alpha, style.alpha);
            flag(at.u_supersample, style.supersample);
            point(at.u_contents, style.contents);
            point(at.u_tilt, style.tilt);
            number(at.u_glare, style.glare);
            point(at.u_offset, style.offset);
            number(at.u_spread, style.spread);
            number(at.u_opacity, style.opacity);
            number(at.u_dim, style.dim);
            flag(at.u_holes, style.has_holes);
            // Without a picture of the tabs there is nothing to show of them.
            number(at.u_head, strip.map_or(0.0, |_| style.head));
            number(at.u_past_left, past.map_or(0.0, Past::left));
            if let Some(size) = past.map(|past| past.size) {
                point(at.u_past_part, vec2(size.w.into(), size.h.into()));
            }
            flag(at.u_frosted, frost.is_some());
            if let Some(frost) = frost {
                let (part, start) = (frost.part, frost.start);
                point(at.u_frost_part, vec2(part.w.into(), part.h.into()));
                point(at.u_frost_start, vec2(start.x.into(), start.y.into()));
                number(at.u_frost_ratio, frost.ratio.into());
            }

            let textures = [
                (
                    contents.map(|it| &it.texture),
                    at.u_texture,
                    at.u_texture_size,
                ),
                (strip, at.u_strip, at.u_strip_size),
                (frost.map(|it| &it.texture), at.u_frost, at.u_frost_size),
                (past.map(|it| &it.texture), at.u_past, at.u_past_size),
            ];
            for (unit, (texture, sampler, whole)) in textures.into_iter().enumerate() {
                let Some(texture) = texture else { continue };
                let size = texture.size();
                point(whole, vec2(size.w.into(), size.h.into()));
                gl.Uniform1i(sampler, unit as i32);
                gl.ActiveTexture(ffi::TEXTURE0 + unit as u32);
                gl.BindTexture(ffi::TEXTURE_2D, texture.tex_id());
                for (name, value) in [
                    (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR),
                    (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
                    (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
                    (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
                ] {
                    gl.TexParameteri(ffi::TEXTURE_2D, name, value as i32);
                }
            }
        }
    }
}

unsafe fn compile(gl: &ffi::Gles2, kind: u32, head: &str, body: &str) -> Result<u32> {
    unsafe {
        let shader = gl.CreateShader(kind);
        let sources = [head.as_ptr().cast(), body.as_ptr().cast()];
        let lengths = [head.len() as i32, body.len() as i32];
        gl.ShaderSource(shader, 2, sources.as_ptr(), lengths.as_ptr());
        gl.CompileShader(shader);

        let mut compiled = 0;
        gl.GetShaderiv(shader, ffi::COMPILE_STATUS, &mut compiled);
        if compiled == 0 {
            let mut log = vec![0_u8; 4096];
            let mut length = 0;
            gl.GetShaderInfoLog(
                shader,
                log.len() as i32,
                &mut length,
                log.as_mut_ptr().cast(),
            );
            let log = String::from_utf8_lossy(&log[..length.max(0) as usize]);
            bail!("cannot compile a shader: {log}");
        }
        Ok(shader)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a mesh puts a point of the window, by the triangles it is made of.
    fn put(mesh: &Mesh, x: f64, y: f64) -> Vec2 {
        let cell = mesh.indices.chunks(6).find(|cell| {
            let corner = |i: usize| mesh.vertices[usize::from(cell[i])].local.map(f64::from);
            let ([left, top], [right, bottom]) = (corner(0), corner(5));
            (left..=right).contains(&x) && (top..=bottom).contains(&y)
        });
        let cell = cell.expect("the mesh covers the point");
        let corner = |i: usize| mesh.vertices[usize::from(cell[i])];
        let (first, last) = (corner(0), corner(5));
        let along = |axis: usize, at: f64| {
            let [from, to] = [first, last].map(|v| f64::from(v.local[axis]));
            let [start, end] = [first, last].map(|v| f64::from(v.position[axis]));
            start + (at - from) / (to - from) * (end - start)
        };
        vec2(along(0, x), along(1, y))
    }

    #[test]
    fn a_window_that_only_moves_looks_the_same_with_four_corners() {
        let size = vec2(640.0, 360.0);
        for (x, y, zoom, margin) in [
            (30.0, 50.0, 1.0, 3.0),
            (30.4, -7.7, 1.0, 3.0),
            (5.5, 9.2, 0.83, 41.3),
            (-200.1, 700.9, 1.07, 41.3),
        ] {
            let place = Rect::new(x, y, size.x * zoom, size.y * zoom);
            let simple = Mesh::straight(place, size, margin);
            let fine = Mesh::bent(&surface::flat(place), size, margin);
            assert_eq!(simple.vertices.len(), 4);
            // Rounding errors can make the fine one a pixel larger than it has to be.
            assert!(fine.bounds().contains_rect(simple.bounds()));
            let (bounds, beyond) = (simple.bounds().to_f64(), margin * zoom);
            assert!(bounds.loc.x <= x - beyond && bounds.loc.y <= y - beyond);
            assert!(bounds.loc.x + bounds.size.w >= place.max().x + beyond);
            assert!(bounds.loc.y + bounds.size.h >= place.max().y + beyond);
            let hollow = [&simple, &fine].map(|mesh| mesh.clone().hollow(size, 12.0));
            for (x, y) in [(0.0, 0.0), (640.0, 360.0), (-2.5, 100.0), (313.0, 362.5)] {
                let right = place.min() + vec2(x, y) * zoom;
                for mesh in [&simple, &fine, &hollow[0], &hollow[1]] {
                    let error = (put(mesh, x, y) - right).length();
                    assert!(error < 1e-3, "{x}, {y} is off by {error}");
                }
            }
        }
    }

    #[test]
    fn a_bent_mesh_of_a_flat_window_matches_the_flat_one() {
        let rect = Rect::new(30.0, 50.0, 640.0, 360.0);
        let mesh = Mesh::bent(&surface::flat(rect), rect.size(), 3.0);
        // Rounded outwards, so never too small, and at most a pixel too large.
        let exact = Rectangle::new((27, 47).into(), (646, 366).into());
        let larger = Rectangle::new((26, 46).into(), (648, 368).into());
        assert!(mesh.bounds().contains_rect(exact) && larger.contains_rect(mesh.bounds()));
        for vertex in &mesh.vertices {
            let offset = vec2(
                f64::from(vertex.position[0] - vertex.local[0]),
                f64::from(vertex.position[1] - vertex.local[1]),
            );
            assert!((offset - rect.min()).length() < 1e-3);
        }
        assert_eq!(mesh.indices.len(), (CELLS + 2) * (CELLS + 2) * 6);
        let exists = |i: &u16| usize::from(*i) < mesh.vertices.len();
        assert!(mesh.indices.iter().all(exists));
    }

    #[test]
    fn a_shadow_is_only_left_out_under_the_window() {
        let rect = Rect::new(30.0, 50.0, 640.0, 360.0);
        for (whole, most) in [
            (Mesh::straight(rect, rect.size(), 40.0), 0.4),
            (Mesh::bent(&surface::flat(rect), rect.size(), 40.0), 0.5),
        ] {
            // Whether something is drawn at a point of the window.
            let covers = |mesh: &Mesh, x: f64, y: f64| {
                mesh.indices.chunks(6).any(|cell| {
                    let corner = |i: usize| mesh.vertices[usize::from(cell[i])].local;
                    let ([left, top], [right, bottom]) = (corner(0), corner(5));
                    let (x, y) = (x as f32, y as f32);
                    (left..=right).contains(&x) && (top..=bottom).contains(&y)
                })
            };
            let hollow = whole.clone().hollow(rect.size(), 12.0);
            assert_eq!(hollow.bounds(), whole.bounds());
            let (mut drawn, mut points) = (0, 0);
            for x in (-39..680).step_by(7).map(f64::from) {
                for y in (-39..400).step_by(7).map(f64::from) {
                    let depth = x.min(y).min(640.0 - x).min(360.0 - y);
                    let shows = covers(&hollow, x, y);
                    assert!(shows || depth >= 12.0, "a hole at {x}, {y}");
                    assert!(covers(&whole, x, y));
                    drawn += usize::from(shows);
                    points += 1;
                }
            }
            assert!((drawn as f64) < most * points as f64, "{drawn} of {points}");
        }
        // Too small to have a middle.
        let size = vec2(30.0, 200.0);
        let small = Mesh::straight(Rect::from_min_size(Vec2::ZERO, size), size, 9.0);
        assert_eq!(small.clone().hollow(size, 12.0), small);
    }

    #[test]
    fn scissor_rectangles_follow_the_output_transform() {
        let rect = Rectangle::new((10, 20).into(), (30, 40).into());
        // Row 0 at the bottom of the framebuffer, as for textures.
        let plain = Clip {
            projection: [0.02, 0.0, 0.0, 0.0, 0.01, 0.0, -1.0, -1.0, 1.0],
            viewport: [100, 200],
        };
        assert_eq!(plain.scissor(rect), [10, 20, 30, 40]);
        let flipped = Clip {
            projection: [0.02, 0.0, 0.0, 0.0, -0.01, 0.0, -1.0, 1.0, 1.0],
            viewport: [100, 200],
        };
        assert_eq!(flipped.scissor(rect), [10, 140, 30, 40]);
    }
}
