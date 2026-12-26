//! Turns the state of the compositor into a list of things to draw.

use std::collections::BTreeMap;

use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::utils::RescaleRenderElement;
use smithay::backend::renderer::element::{Id, Kind, render_elements};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::{Color32F, Texture};
use smithay::desktop::{PopupManager, layer_map_for_output};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Physical, Point, Rectangle, Size};
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::shell::wlr_layer::Layer as WlrLayer;
use tracing::warn;

use crate::config::{Color, Theme};
use crate::geom::{Rect, Vec2, vec2};
use crate::lock::Lock;
use crate::physics::surface::{self, NODES, Nodes};
use crate::shell::{Screen, Shell, Window, WindowId};
use crate::state::{App, Aura};

mod backdrop;
mod canvas;
pub mod cursor;
mod sheet;
mod strip;

pub use backdrop::Backdrop;
use canvas::Canvas;
use sheet::{Contents, Layer, Memory, Mesh, Painter, Sheet, Style};
pub use strip::prepare as prepare_tabs;
use strip::{Look, Strip, Tab};

render_elements! {
    pub SceneElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Sheet=Sheet,
    Pointer=RescaleRenderElement<MemoryRenderBufferRenderElement<GlesRenderer>>,
    Solid=SolidColorRenderElement,
    Backdrop=Backdrop,
}

/// How far a bent sheet reaches beyond the edges of the window, in px, to have
/// room for smooth edges.
const EDGE: f64 = 3.0;
/// A sheet whose nodes are off by less than this, in px, is not bent.
const STRAIGHT: f64 = 0.01;
/// Nobody can tell a window that is more opaque than this from one that is opaque.
const OPAQUE: f64 = 0.997;
/// How fast a border takes on another colour, in 1/s.
const FOCUS_SPEED: f64 = 16.0;
/// A window going fullscreen loses its border over this many px.
const FRAME_FADE: f64 = 32.0;
/// Strength of the outline and of the inside of the landing spot.
const SPOT_BORDER: f32 = 0.6;
const SPOT_FILL: f32 = 0.09;
/// Dark, but nobody mistakes it for a screen that is off: the screen is locked,
/// and the program that should unlock it is gone.
const ALARM: Color32F = Color32F::new(0.2, 0.0, 0.0, 1.0);

/// What the renderer remembers about a window.
#[derive(Debug, Default)]
pub struct Picture {
    canvas: Canvas,
    strip: Strip,
    contents: Memory,
    shadow: Memory,
    /// 0 with the border of an unfocused window, 1 with that of a focused one.
    focus: f64,
}

impl Picture {
    /// Has to be called when the client changes the window.
    pub fn invalidate(&mut self) {
        self.canvas.invalidate();
    }

    /// Advances the border by `dt` seconds and returns whether it still changes.
    pub fn animate(&mut self, focused: bool, dt: f64) -> bool {
        let target = f64::from(u8::from(focused));
        self.focus += (target - self.focus) * (1.0 - (-FOCUS_SPEED * dt).exp());
        if (target - self.focus).abs() < 0.01 {
            self.focus = target;
        }
        self.focus != target
    }
}

/// What the renderer needs besides the windows.
#[derive(Debug)]
pub struct Stage {
    painter: Painter,
    landing_spot: Memory,
    /// The black behind a fullscreen window or whatever locks the screen.
    curtain: Id,
    /// What takes its place when nobody can unlock the screen.
    alarm: Id,
}

impl Stage {
    pub fn new(renderer: &mut GlesRenderer) -> anyhow::Result<Self> {
        Ok(Self {
            painter: Painter::new(renderer)?,
            landing_spot: Memory::default(),
            curtain: Id::new(),
            alarm: Id::new(),
        })
    }
}

/// Everything there is to see on an output, from front to back.
#[derive(Default)]
pub struct Scene {
    elements: Vec<SceneElement>,
    /// How many of them, at the front, are the cursor.
    cursor: usize,
}

impl Scene {
    pub fn elements(&self) -> &[SceneElement] {
        &self.elements
    }

    pub fn without_cursor(&self) -> &[SceneElement] {
        &self.elements[self.cursor..]
    }
}

impl Aura {
    /// What an output should show now.
    pub fn scene(&mut self, output: &Output) -> Scene {
        let name = output.name();
        let Some(index) = self.shell.screens().iter().position(|s| s.name == name) else {
            return Scene::default();
        };
        let screen = &self.shell.screens()[index];
        let scale = output.current_scale().fractional_scale();
        let mut director = Director {
            renderer: self.backend.renderer(),
            stage: &mut self.stage,
            shell: &self.shell,
            apps: &mut self.apps,
            theme: &self.config.theme,
            backdrop: (self.wallpapers.get(&name)).and_then(|w| w.backdrop.as_ref()),
            output,
            screen,
            index,
            scale,
            scene: Vec::new(),
        };

        let mut cursor = 0;
        let pointer = self.pointer.current_location().into();
        if screen.area.contains(pointer) {
            let at = director.place(pointer);
            director.scene = (self.cursor).elements(director.renderer, (at.x, at.y).into(), scale);
            cursor = director.scene.len();
            if let Some(icon) = &self.drag_icon {
                director.surface(icon, pointer);
            }
        }
        match &self.lock {
            Some(lock) => director.lock(lock),
            None => director.desktop(),
        }
        Scene {
            elements: director.scene,
            cursor,
        }
    }
}

/// A window in one frame, in physical px relative to the output.
struct Pose {
    /// The exact pixels it covers, once it lies still.
    flat: Option<Rectangle<i32, Physical>>,
    /// Where it is as long as it is neither turned nor bent, even if it moves.
    upright: Option<Rect>,
    nodes: Nodes,
    size: Vec2,
    /// How far it is tilted in depth, in radians.
    tilt: Vec2,
    lift: f64,
    glow: f64,
    radius: f64,
    border: f64,
    /// Height of the tabs, and how much of that shows.
    tabs: f64,
    head: f64,
}

impl Pose {
    fn mesh(&self, margin: f64) -> Mesh {
        match self.flat {
            Some(rect) => Mesh::flat(rect, margin.ceil() as i32),
            None => Mesh::bent(&self.nodes, self.size, margin.max(EDGE)),
        }
    }

    /// Whether its pixels are as large as those of the screen.
    fn is_life_size(&self) -> bool {
        let is_close = |rect: Rect| (rect.size() - self.size).length() < 0.5;
        self.flat.is_some() || self.upright.is_some_and(is_close)
    }

    /// The pixels on the output that show nothing but `part` of the window, relative
    /// to the bounds of its mesh.
    fn pixels_within(
        &self,
        part: Rectangle<i32, Physical>,
        mesh: &Mesh,
    ) -> Option<Rectangle<i32, Physical>> {
        if self.flat.is_some() {
            return Some(part);
        }
        let place = self.upright?;
        let ratio = vec2(place.w / self.size.x, place.h / self.size.y);
        let (min, max) = (part.loc.to_f64(), (part.loc + part.size).to_f64());
        let min = place.min() + vec2(min.x, min.y).scale(ratio);
        let max = place.min() + vec2(max.x, max.y).scale(ratio);
        let loc: Point<i32, Physical> = (min.x.ceil() as i32, min.y.ceil() as i32).into();
        let end: Point<i32, Physical> = (max.x.floor() as i32, max.y.floor() as i32).into();
        let size = Size::from((end.x - loc.x, end.y - loc.y));
        (size.w > 0 && size.h > 0).then(|| Rectangle::new(loc - mesh.bounds().loc, size))
    }
}

/// The rectangle that a sheet covers exactly, if it is one.
fn upright(nodes: &Nodes) -> Option<Rect> {
    let (min, max) = (nodes[0], nodes[NODES - 1]);
    let rect = Rect::from_min_size(min, max - min);
    let is_in_place = |(node, home): (&Vec2, &Vec2)| (*node - *home).length() < STRAIGHT;
    let is_straight = (nodes.iter().zip(&surface::flat(rect))).all(is_in_place);
    (is_straight && rect.w > 0.0 && rect.h > 0.0).then_some(rect)
}

/// Arranges the picture for one output, front to back.
struct Director<'a> {
    renderer: &'a mut GlesRenderer,
    stage: &'a mut Stage,
    shell: &'a Shell,
    apps: &'a mut BTreeMap<WindowId, App>,
    theme: &'a Theme,
    backdrop: Option<&'a Backdrop>,
    output: &'a Output,
    screen: &'a Screen,
    index: usize,
    scale: f64,
    scene: Vec<SceneElement>,
}

impl Director<'_> {
    /// Position on the output in physical px.
    fn place(&self, p: Vec2) -> Vec2 {
        (p - self.screen.area.min()) * self.scale
    }

    fn pixel(&self, p: Vec2) -> Point<i32, Physical> {
        let p = self.place(p);
        (p.x.round() as i32, p.y.round() as i32).into()
    }

    /// The curtain is there even if the surface covers everything. Clients can
    /// make holes in their surfaces.
    fn lock(&mut self, lock: &Lock) {
        if let Some(surface) = lock.surface_on(self.output) {
            self.surface(surface, self.screen.area.min());
        }
        match lock.is_abandoned() {
            true => self.cover(self.stage.alarm.clone(), ALARM),
            false => self.cover(self.stage.curtain.clone(), Color32F::BLACK),
        }
    }

    fn size(&self) -> Size<i32, Physical> {
        let mode = self.output.current_mode();
        let size = mode.map_or_else(Size::default, |mode| mode.size);
        self.output.current_transform().transform_size(size)
    }

    /// Fills the whole screen with one colour.
    fn cover(&mut self, id: Id, color: Color32F) {
        let area = Rectangle::from_size(self.size());
        let cover = SolidColorRenderElement::new(id, area, 0_usize, color, Kind::Unspecified);
        self.scene.push(cover.into());
    }

    fn desktop(&mut self) {
        self.layer(WlrLayer::Overlay);

        // A window in the hand may still belong to another screen.
        let shell = self.shell;
        let covered = |id: WindowId| shell.window(id).is_some_and(Window::is_covered);
        let (airborne, grounded): (Vec<_>, Vec<_>) = (shell.stacking().into_iter())
            .filter(|id| !covered(*id))
            .filter(|id| shell.is_airborne(*id) || shell.screen_of(*id) == Some(self.index))
            .partition(|id| shell.is_airborne(*id));
        for id in &airborne {
            self.window(*id);
            self.shadow(*id);
        }
        for id in airborne.iter().chain(&grounded) {
            self.menus(*id);
        }

        let fullscreen = shell.covering(self.index);
        if let Some(id) = fullscreen
            && shell.body(id).is_some_and(|body| !body.is_awake())
            && self.fullscreen(id)
        {
            return;
        }

        if fullscreen.is_none() {
            self.layer(WlrLayer::Top);
        }
        let (raised, tiled): (Vec<_>, Vec<_>) =
            (grounded.into_iter()).partition(|id| shell.is_raised(*id));
        for id in raised {
            self.window(id);
            self.shadow(id);
        }
        if fullscreen.is_some() {
            self.layer(WlrLayer::Top);
        }
        if shell.is_landing_among_tabs() {
            self.landing_spot();
        }
        for id in &tiled {
            self.window(*id);
        }
        // A tab that is not in its slot yet lets another one be seen.
        for id in (airborne.iter().chain(&tiled)).filter_map(|id| shell.tab_behind(*id)) {
            if shell.screen_of(id) == Some(self.index) {
                self.window(id);
            }
        }
        for id in &tiled {
            self.shadow(*id);
        }
        if !shell.is_landing_among_tabs() {
            self.landing_spot();
        }
        self.layer(WlrLayer::Bottom);
        self.layer(WlrLayer::Background);
        if let Some(backdrop) = self.backdrop {
            self.scene.push(backdrop.covering(self.size()).into());
        }
    }

    fn surface(&mut self, root: &WlSurface, at: Vec2) {
        self.scene
            .extend(render_elements_from_surface_tree::<_, SceneElement>(
                self.renderer,
                root,
                self.pixel(at),
                self.scale,
                1.0,
                Kind::Unspecified,
            ));
    }

    /// Popups that belong to a surface whose geometry starts at `origin`.
    fn popups(&mut self, root: &WlSurface, origin: Vec2) {
        for (popup, offset) in PopupManager::popups_for_surface(root) {
            let at = origin + (offset - popup.geometry().loc).into();
            self.surface(popup.wl_surface(), at);
        }
    }

    fn layer(&mut self, layer: WlrLayer) {
        let map = layer_map_for_output(self.output);
        for surface in map.layers_on(layer).rev() {
            if let Some(geometry) = map.layer_geometry(surface) {
                let at = self.screen.area.min() + geometry.loc.into();
                self.popups(surface.wl_surface(), at);
                self.surface(surface.wl_surface(), at);
            }
        }
    }

    fn menus(&mut self, id: WindowId) {
        let window = self.apps.get(&id).and_then(|app| app.window.as_ref());
        let root = window
            .and_then(|window| window.wl_surface())
            .map(|s| s.into_owned());
        if let (Some(root), Some(body)) = (root, self.shell.body(id)) {
            let mut origin = body.upright_rect().min();
            if !self.shell.covers_screen(id) {
                let border = self.theme.border_width.into();
                origin += vec2(border, border + self.tab_height(id));
            }
            self.popups(&root, origin);
        }
    }

    /// Shows a window without anything of ours around it, which allows the
    /// hardware to put it on the screen without us copying it.
    fn fullscreen(&mut self, id: WindowId) -> bool {
        let window = self.apps.get(&id).and_then(|app| app.window.clone());
        let Some(window) = window else { return false };
        let Some(root) = window.wl_surface() else {
            return false;
        };
        let at = self.screen.area.min() - window.geometry().loc.into();
        self.surface(&root, at);
        self.cover(self.stage.curtain.clone(), Color32F::BLACK);
        true
    }

    /// How much room a window leaves for tabs, in logical px.
    fn tab_height(&self, id: WindowId) -> f64 {
        let window = self.shell.window(id);
        let window = window.filter(|window| !window.tabs().is_empty());
        window.map_or(0.0, |window| self.shell.tab_height_in(window.slot()))
    }

    /// The tabs in the slot of a window. Once its client is gone they stay as
    /// they were.
    fn tabs(&self, id: WindowId) -> Option<Vec<Tab>> {
        self.apps.get(&id)?.window.as_ref()?;
        let tab = |tab: &WindowId| {
            let is_landing = *tab == crate::shell::LANDING_SPOT;
            let id = if is_landing {
                self.shell.carried()?
            } else {
                *tab
            };
            Some(Tab {
                title: self.apps.get(&id)?.title(),
                look: match self.shell.window(*tab) {
                    None => Look::Landing,
                    Some(window) if window.is_covered() => Look::Hidden,
                    Some(_) => Look::Shown,
                },
            })
        };
        let tabs = self.shell.window(id)?.tabs();
        Some(tabs.iter().filter_map(tab).collect())
    }

    fn pose(&self, id: WindowId) -> Option<Pose> {
        let body = self.shell.body(id)?;
        let nodes = self.shell.seen(id)?.map(|node| self.place(node));
        let flat = (!body.is_awake()).then(|| {
            let rect = body.upright_rect();
            let (min, max) = (self.pixel(rect.min()), self.pixel(rect.max()));
            let size = Size::from(((max.x - min.x).max(1), (max.y - min.y).max(1)));
            Rectangle::new(min, size)
        });

        let mut framed = 1.0;
        if self.shell.covers_screen(id) {
            let area = self.screen.area;
            let missing = (body.upright_rect().min() - area.min()).length()
                + (body.upright_rect().max() - area.max()).length();
            framed = (missing / FRAME_FADE).min(1.0);
        }
        let border = (f64::from(self.theme.border_width) * self.scale).round();
        let radius = f64::from(self.theme.corner_radius) * self.scale;
        let tabs = (self.tab_height(id) * self.scale).round();
        Some(Pose {
            flat,
            upright: upright(&nodes),
            nodes,
            tilt: body.swung(),
            size: match flat {
                Some(rect) => vec2(rect.size.w.into(), rect.size.h.into()),
                None => body.extent() * self.scale,
            },
            lift: body.lift(),
            glow: body.glow(),
            radius: radius * framed,
            border: border * framed,
            tabs,
            head: (tabs * framed).round(),
        })
    }

    fn opacity(&self, id: WindowId, lift: f64) -> f64 {
        let opacity = self.shell.window(id).map_or(1.0, |window| window.opacity());
        let opacity = opacity * (1.0 + (f64::from(self.theme.carried_opacity) - 1.0) * lift);
        if opacity > OPAQUE { 1.0 } else { opacity }
    }

    fn is_in_sight(&self, mesh: &Mesh) -> bool {
        let screen = Rectangle::from_size(Size::from((
            self.pixel(self.screen.area.max()).x,
            self.pixel(self.screen.area.max()).y,
        )));
        mesh.bounds().overlaps(screen)
    }

    fn window(&mut self, id: WindowId) {
        let Some(pose) = self.pose(id) else { return };
        let mesh = pose.mesh(0.0);
        if !self.is_in_sight(&mesh) {
            return;
        }
        let alpha = self.opacity(id, pose.lift);
        let tabs = self.tabs(id).filter(|tabs| !tabs.is_empty());
        let slot = self.shell.window(id).map_or(Rect::default(), |w| w.slot());
        let Some(App { window, picture }) = self.apps.get_mut(&id) else {
            return;
        };
        let mut changed = Vec::new();
        if let Some(window) = window {
            let backdrop = self.theme.background.0.into();
            match (picture.canvas).update(self.renderer, window, self.scale, backdrop) {
                Ok(damage) => changed = damage,
                Err(err) => warn!("cannot draw a window: {err:#}"),
            }
        }
        let Some(texture) = picture.canvas.texture().cloned() else {
            return;
        };

        let size = picture.canvas.size();
        let border = pose.border.round() as i32;
        let head = pose.head as i32;
        let mut opaque = Vec::new();
        for rect in &mut changed {
            rect.loc += (border, border + head).into();
        }
        if let Some(tabs) = tabs {
            // They are as wide as the slot already, and the client catches up.
            let frame = 2.0 * (f64::from(self.theme.border_width) * self.scale).round();
            let width = (slot.w * self.scale).round() - frame;
            let size = Size::from(((width as i32).max(1), (pose.tabs as i32).max(1)));
            match (picture.strip).update(self.renderer, tabs, size, self.scale, self.theme) {
                Ok(true) => changed.push(Rectangle::new(
                    (border, border).into(),
                    (size.w, head).into(),
                )),
                Ok(false) => {}
                Err(err) => warn!("cannot draw the tabs of a window: {err:#}"),
            }
        }
        if pose.upright.is_some() && alpha >= 1.0 {
            let radius = (pose.radius - pose.border).max(0.0).ceil() as i32;
            let inside = Size::from((
                size.w.min(pose.size.x as i32 - 2 * border),
                (size.h + head).min(pose.size.y as i32 - 2 * border),
            ));
            opaque = picture.canvas.opaque().to_vec();
            for rect in &mut opaque {
                rect.loc.y += head;
            }
            opaque = without_corners(&opaque, inside, radius);
            for rect in &mut opaque {
                rect.loc += (border, border).into();
            }
            opaque = (opaque.into_iter())
                .filter_map(|rect| pose.pixels_within(rect, &mesh))
                .collect();
        }
        let shown = match pose.flat {
            Some(_) => vec2(size.w.into(), size.h.into()),
            // While it changes size, what is left from before will do.
            None => vec2(texture.size().w.into(), texture.size().h.into()),
        };
        let theme = self.theme;
        let flash = fade(theme.border_impact, pose.glow as f32);
        let border_color = |i: usize| {
            let (off, on) = (theme.border_unfocused[i], theme.border_focused[i]);
            over(flash, mix(off, on, picture.focus as f32))
        };
        let style = Style {
            size: pose.size,
            radius: pose.radius,
            border: pose.border,
            colors: [border_color(0), border_color(1)],
            fill: theme.background,
            alpha,
            contents: shown,
            head: pose.head,
            supersample: !pose.is_life_size(),
            tilt: pose.tilt,
            glare: f64::from(theme.glare).clamp(0.0, 1.0),
            offset: Vec2::ZERO,
            spread: 0.0,
        };
        let painter = &self.stage.painter;
        let contents = Layer::Contents(Contents {
            texture,
            strip: picture.strip.texture().cloned(),
            changed,
            opaque,
        });
        let sheet = picture.contents.sheet(painter, contents, mesh, style);
        self.scene.push(sheet.into());
    }

    /// The higher a window is lifted the larger and softer its shadow gets.
    fn shadow(&mut self, id: WindowId) {
        let Some(pose) = self.pose(id) else { return };
        let spread = f64::from(self.theme.shadow_size) * self.scale * (1.0 + 1.1 * pose.lift);
        let fall = spread * (0.2 + 0.45 * pose.lift);
        if spread <= 0.0 || self.theme.shadow.0[3] <= 0.0 {
            return;
        }
        let mesh = pose.mesh(spread + fall).hollow(pose.size, pose.radius);
        if !self.is_in_sight(&mesh) {
            return;
        }
        let style = Style {
            size: pose.size,
            radius: pose.radius,
            border: 0.0,
            colors: [self.theme.shadow; 2],
            fill: self.theme.shadow,
            alpha: self.opacity(id, 0.0) * (1.0 - 0.25 * pose.lift),
            contents: Vec2::ZERO,
            head: 0.0,
            supersample: false,
            tilt: Vec2::ZERO,
            glare: 0.0,
            offset: vec2(0.0, fall),
            spread,
        };
        let Some(App { picture, .. }) = self.apps.get_mut(&id) else {
            return;
        };
        let painter = &self.stage.painter;
        let sheet = picture.shadow.sheet(painter, Layer::Shadow, mesh, style);
        self.scene.push(sheet.into());
    }

    /// Marks where the window in the hand would go.
    fn landing_spot(&mut self) {
        let Some(pose) = self.pose(crate::shell::LANDING_SPOT) else {
            return;
        };
        let mesh = pose.mesh(0.0);
        if !self.is_in_sight(&mesh) {
            return;
        }
        let colors = self.theme.border_focused;
        let style = Style {
            size: pose.size,
            radius: pose.radius,
            border: pose.border,
            colors: colors.map(|color| fade(color, SPOT_BORDER)),
            fill: fade(mix(colors[0], colors[1], 0.5), SPOT_FILL),
            alpha: 1.0,
            contents: Vec2::ZERO,
            head: 0.0,
            supersample: false,
            tilt: Vec2::ZERO,
            glare: 0.0,
            offset: Vec2::ZERO,
            spread: 0.0,
        };
        let Stage {
            painter,
            landing_spot,
            ..
        } = &mut *self.stage;
        let sheet = landing_spot.sheet(painter, Layer::Fill, mesh, style);
        self.scene.push(sheet.into());
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color(std::array::from_fn(|i| a.0[i] + (b.0[i] - a.0[i]) * t))
}

/// Puts a translucent colour on top of another one.
fn over(top: Color, bottom: Color) -> Color {
    Color(std::array::from_fn(|i| {
        top.0[i] + bottom.0[i] * (1.0 - top.0[3])
    }))
}

fn fade(color: Color, strength: f32) -> Color {
    Color(color.0.map(|c| c * strength))
}

/// The parts of `opaque` that rounded corners do not cut into.
fn without_corners(
    opaque: &[Rectangle<i32, Physical>],
    size: Size<i32, Physical>,
    radius: i32,
) -> Vec<Rectangle<i32, Physical>> {
    let (w, h) = (size.w, size.h);
    let bands = [
        Rectangle::new((0, radius).into(), (w, h - 2 * radius).into()),
        Rectangle::new((radius, 0).into(), (w - 2 * radius, radius).into()),
        Rectangle::new((radius, h - radius).into(), (w - 2 * radius, radius).into()),
    ];
    let mut parts = Vec::new();
    for rect in opaque {
        for band in bands
            .iter()
            .filter(|band| band.size.w > 0 && band.size.h > 0)
        {
            parts.extend(rect.intersection(*band));
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(nodes: Nodes, size: Vec2) -> Pose {
        Pose {
            flat: None,
            upright: upright(&nodes),
            nodes,
            size,
            tilt: Vec2::ZERO,
            lift: 0.0,
            glow: 0.0,
            radius: 0.0,
            border: 0.0,
            tabs: 0.0,
            head: 0.0,
        }
    }

    #[test]
    fn a_window_that_moves_hides_only_the_pixels_it_covers() {
        let part = Rectangle::new((2, 2).into(), (396, 296).into());
        for (x, y, zoom) in [(0.0, 0.0, 1.0), (13.4, -7.7, 1.0), (5.5, 9.2, 0.83)] {
            let place = Rect::new(x, y, 400.0 * zoom, 300.0 * zoom);
            let pose = pose(surface::flat(place), vec2(400.0, 300.0));
            assert_eq!(pose.is_life_size(), zoom == 1.0);
            let mesh = pose.mesh(0.0);
            let hidden = pose.pixels_within(part, &mesh).unwrap();
            let min = hidden.loc + mesh.bounds().loc;
            let max = min + hidden.size;
            // Where the part is in truth, which no pixel may reach beyond.
            let left = x + 2.0 * zoom - f64::from(min.x);
            let top = y + 2.0 * zoom - f64::from(min.y);
            let right = f64::from(max.x) - (x + 398.0 * zoom);
            let bottom = f64::from(max.y) - (y + 298.0 * zoom);
            for beyond in [left, top, right, bottom] {
                assert!((-1.0..1e-6).contains(&beyond), "off by {beyond}");
            }
        }
    }

    #[test]
    fn a_window_that_is_bent_or_turned_hides_nothing() {
        let part = Rectangle::new((2, 2).into(), (396, 296).into());
        let place = Rect::new(20.0, 30.0, 400.0, 300.0);
        let mut bent = surface::flat(place);
        bent[1] += vec2(0.0, 1.5);
        let turned = surface::flat(place).map(|node| node + (node - place.center()).perp() * 0.02);
        for nodes in [bent, turned] {
            let pose = pose(nodes, place.size());
            assert!(!pose.is_life_size());
            assert_eq!(pose.pixels_within(part, &pose.mesh(0.0)), None);
        }
    }
}
