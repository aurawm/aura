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
use crate::state::{App, Aura, pixels};

mod backdrop;
mod canvas;
pub mod cursor;
mod frost;
mod sheet;
mod strip;

pub use backdrop::Backdrop;
use canvas::Canvas;
use frost::{Frost, Lens, Order, Pane};
use sheet::{Behind, Contents, Layer, Memory, Mesh, Painter, Sheet, Style};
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
/// How fast a window that gets or loses the focus changes its looks, in 1/s.
const FOCUS_SPEED: f64 = 16.0;
/// How much darker a window gets that would share its slot with the one in the hand.
const INVITING_DIM: f64 = 0.45;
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
    /// What is behind the window, if it has that for itself.
    pane: Pane,
    /// 0 if it looks like an unfocused window, 1 if it looks like a focused one.
    focus: f64,
    /// 1 if it would share its slot with the window in the hand, 0 if not.
    inviting: f64,
}

impl Picture {
    /// Has to be called when the client changes the window.
    pub fn invalidate(&mut self) {
        self.canvas.invalidate();
    }

    /// Advances the looks by `dt` seconds and returns whether they still change.
    pub fn animate(&mut self, focused: bool, inviting: bool, dt: f64) -> bool {
        let mut moves = false;
        for (value, is_on) in [(&mut self.focus, focused), (&mut self.inviting, inviting)] {
            let target = f64::from(u8::from(is_on));
            *value += (target - *value) * (1.0 - (-FOCUS_SPEED * dt).exp());
            if (target - *value).abs() < 0.01 {
                *value = target;
            }
            moves |= *value != target;
        }
        moves
    }
}

/// What the renderer needs besides the windows.
#[derive(Debug)]
pub struct Stage {
    painter: Painter,
    lens: Lens,
    /// What is behind all tiles, for each output by its name.
    grounds: BTreeMap<String, Pane>,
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
            lens: Lens::new(renderer)?,
            grounds: BTreeMap::new(),
            landing_spot: Memory::default(),
            curtain: Id::new(),
            alarm: Id::new(),
        })
    }

    /// Has to be called when an output goes away.
    pub fn forget(&mut self, output: &Output) {
        self.grounds.remove(&output.name());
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
        let Some(index) = self.screen_on(output) else {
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
            backdrop: (self.wallpapers.get(&output.name())).and_then(|w| w.backdrop.as_ref()),
            output,
            screen,
            index,
            scale,
            scene: Vec::new(),
            frosted: Vec::new(),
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
            None => {
                let ground = director.desktop();
                director.frost(ground);
            }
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
    flat: Option<Rect>,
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
    /// 0 if it covers the whole screen, where nothing but the contents shows.
    framed: f64,
}

impl Pose {
    fn mesh(&self, margin: f64) -> Mesh {
        let margin = match self.flat {
            Some(_) => margin.ceil(),
            None => margin.max(EDGE),
        };
        match self.flat.or(self.upright) {
            Some(place) => Mesh::straight(place, self.size, margin),
            None => Mesh::bent(&self.nodes, self.size, margin),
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

/// A sheet in the scene that needs a picture of what is behind it.
struct Frosted {
    id: WindowId,
    sheet: usize,
    behind: Behind,
    /// Where the elements begin that are behind it.
    rest: usize,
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
    /// Front to back.
    frosted: Vec<Frosted>,
}

impl Director<'_> {
    /// Position on the output in physical px.
    fn place(&self, p: Vec2) -> Vec2 {
        (p - self.screen.area.min()) * self.scale
    }

    fn pixel(&self, p: Vec2) -> Point<i32, Physical> {
        let p = self.place(p).round();
        (p.x as i32, p.y as i32).into()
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
        pixels(self.output).unwrap_or_default()
    }

    /// Fills the whole screen with one colour.
    fn cover(&mut self, id: Id, color: Color32F) {
        let area = Rectangle::from_size(self.size());
        let cover = SolidColorRenderElement::new(id, area, 0_usize, color, Kind::Unspecified);
        self.scene.push(cover.into());
    }

    /// Returns where the elements begin that are behind all tiles.
    fn desktop(&mut self) -> usize {
        self.layer(WlrLayer::Overlay);

        // A window in the hand may still belong to another screen.
        let shell = self.shell;
        let covered = |id: WindowId| shell.window(id).is_some_and(Window::is_covered);
        let (airborne, grounded): (Vec<_>, Vec<_>) = (shell.stacking().into_iter())
            .filter(|id| !covered(*id))
            .filter(|id| shell.is_airborne(*id) || shell.screen_of(*id) == Some(self.index))
            .partition(|id| shell.is_airborne(*id));
        for id in &airborne {
            self.lone(*id, Behind::Everything);
        }
        for id in airborne.iter().chain(&grounded) {
            self.menus(*id);
        }

        let fullscreen = shell.covering(self.index);
        if let Some(id) = fullscreen
            && shell.body(id).is_some_and(|body| !body.is_awake())
            && self.fullscreen(id)
        {
            return self.scene.len();
        }

        if fullscreen.is_none() {
            self.layer(WlrLayer::Top);
        }
        let (raised, tiled): (Vec<_>, Vec<_>) =
            (grounded.into_iter()).partition(|id| shell.is_raised(*id));
        for id in raised {
            // What a fullscreen window hides may go on changing, but it is as if it was
            // the only tile.
            let behind = match shell.is_fullscreen(id) {
                true => Behind::Ground,
                false => Behind::Everything,
            };
            self.lone(id, behind);
        }
        if fullscreen.is_some() {
            self.layer(WlrLayer::Top);
        }
        if shell.is_landing_among_tabs() {
            self.landing_spot();
        }
        for id in &tiled {
            self.window(*id, Behind::Ground);
        }
        // A tab that is not in its slot yet lets another one be seen.
        for id in (airborne.iter().chain(&tiled)).filter_map(|id| shell.tab_behind(*id)) {
            if shell.screen_of(id) == Some(self.index) {
                self.window(id, Behind::Ground);
            }
        }
        for id in &tiled {
            self.shadow(*id);
        }
        if !shell.is_landing_among_tabs() {
            self.landing_spot();
        }
        let ground = self.scene.len();
        self.layer(WlrLayer::Bottom);
        self.layer(WlrLayer::Background);
        if let Some(backdrop) = self.backdrop {
            self.scene.push(backdrop.covering(self.size()).into());
        }
        ground
    }

    /// Makes the pictures of what is behind the windows that need one. The scene has to
    /// be complete, and this has to happen from back to front, because one window may
    /// be behind another one.
    fn frost(&mut self, ground: usize) {
        if self.theme.blur == 0 {
            self.stage.lens.put_away();
            self.stage.grounds.clear();
            return;
        }
        let (size, scale, output) = (self.size(), self.scale, self.output.name());
        let order = |place| Order {
            output: &output,
            scale,
            size,
            place,
            blur: f64::from(self.theme.blur) * scale,
            background: self.theme.background.0.into(),
        };
        let Stage { lens, grounds, .. } = &mut *self.stage;
        let mut look = |pane: &mut Pane, place, behind: &[SceneElement]| {
            let changed = pane.update(self.renderer, lens, &order(place), behind);
            let changed = changed.unwrap_or_else(|err| {
                warn!("cannot draw what is behind a window: {err:#}");
                Vec::new()
            });
            (changed, pane.frost())
        };
        let mut shared: (Vec<_>, Option<Frost>) = Default::default();
        if (self.frosted.iter()).any(|window| window.behind == Behind::Ground) {
            let pane = grounds.entry(output.clone()).or_default();
            shared = look(pane, Rectangle::from_size(size), &self.scene[ground..]);
        }
        for window in self.frosted.drain(..).rev() {
            let (front, rest) = self.scene.split_at_mut(window.rest);
            let app = self.apps.get_mut(&window.id);
            let (Some(SceneElement::Sheet(sheet)), Some(App { picture, .. })) =
                (front.get_mut(window.sheet), app)
            else {
                continue;
            };
            let (changed, frost) = match window.behind {
                Behind::Everything => &look(&mut picture.pane, sheet.bounds(), rest),
                Behind::Ground | Behind::Clear => &shared,
            };
            picture.contents.uncover(sheet, changed);
            sheet.set_frost(frost.clone());
        }
    }

    /// A window in front of others, and its shadow, which cannot be seen through it.
    fn lone(&mut self, id: WindowId, behind: Behind) {
        self.window(id, behind);
        self.shadow(id);
        if let Some(window) = self.frosted.last_mut().filter(|window| window.id == id) {
            window.rest = self.scene.len();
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
        let root = self.apps.get(&id).and_then(App::surface);
        let root = root.map(|surface| surface.into_owned());
        if let (Some(root), Some(body)) = (root, self.shell.body(id)) {
            let slot = self.shell.window(id).map(|window| window.slot());
            let frame = (self.shell.contents(id).zip(slot))
                .map_or(Vec2::ZERO, |(contents, slot)| contents.min() - slot.min());
            self.popups(&root, body.upright_rect().min() + frame);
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

    /// How wide the border of a window is, in physical px.
    fn border(&self) -> f64 {
        (f64::from(self.theme.border_width) * self.scale).round()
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
            let [min, max] = [rect.min(), rect.max()].map(|corner| self.place(corner).round());
            let size = max - min;
            Rect::from_min_size(min, vec2(size.x.max(1.0), size.y.max(1.0)))
        });

        let mut framed = 1.0;
        if self.shell.covers_screen(id) {
            let area = self.screen.area;
            let missing = (body.upright_rect().min() - area.min()).length()
                + (body.upright_rect().max() - area.max()).length();
            framed = (missing / FRAME_FADE).min(1.0);
        }
        let border = self.border();
        let radius = f64::from(self.theme.corner_radius) * self.scale;
        let tabs = (self.shell.tab_height(id) * self.scale).round();
        Some(Pose {
            flat,
            upright: upright(&nodes),
            nodes,
            tilt: body.swung(),
            size: flat.map_or(body.extent() * self.scale, Rect::size),
            lift: body.lift(),
            glow: body.glow(),
            radius: radius * framed,
            border: border * framed,
            tabs,
            head: (tabs * framed).round(),
            framed,
        })
    }

    /// Opacity of the whole window, while it opens and closes.
    fn presence(&self, id: WindowId) -> f64 {
        solid(self.shell.window(id).map_or(1.0, |window| window.opacity()))
    }

    fn is_in_sight(&self, mesh: &Mesh) -> bool {
        let screen = Rectangle::from_size(Size::from((
            self.pixel(self.screen.area.max()).x,
            self.pixel(self.screen.area.max()).y,
        )));
        mesh.bounds().overlaps(screen)
    }

    /// `behind` is what shows through it where it is not opaque.
    fn window(&mut self, id: WindowId, behind: Behind) {
        let Some(pose) = self.pose(id) else { return };
        let mesh = pose.mesh(0.0);
        if !self.is_in_sight(&mesh) {
            return;
        }
        let alpha = self.presence(id);
        let tabs = self.tabs(id).filter(|tabs| !tabs.is_empty());
        let slot = self.shell.window(id).map_or(Rect::default(), |w| w.slot());
        let full_border = self.border();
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
            let width = (slot.w * self.scale).round() - full_border * 2.0;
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
        let opacity = opacity(self.theme, picture.focus, &pose);
        let is_opaque = opacity >= 1.0 && covers(picture.canvas.opaque(), size);
        let behind = match behind {
            _ if is_opaque || self.theme.blur == 0 => Behind::Clear,
            behind => behind,
        };
        if behind != Behind::Everything {
            picture.pane = Pane::default();
        }
        // With frost behind it, all of the window is.
        let is_frosted = behind != Behind::Clear;
        if pose.upright.is_some() && alpha >= 1.0 && (is_frosted || opacity >= 1.0) {
            let radius = (pose.radius - pose.border).max(0.0).ceil() as i32;
            let mut inside = Size::from((
                (pose.size.x as i32 - 2 * border).max(0),
                (pose.size.y as i32 - 2 * border).max(0),
            ));
            if is_frosted {
                opaque = vec![Rectangle::from_size(inside)];
            } else {
                inside = Size::from((size.w.min(inside.w), (size.h + head).min(inside.h)));
                opaque = picture.canvas.opaque().to_vec();
                for rect in &mut opaque {
                    rect.loc.y += head;
                }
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
        let dim = theme.unfocused_dim * (1.0 - picture.focus);
        let dim = dim + (INVITING_DIM - dim).max(0.0) * picture.inviting;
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
            opacity,
            dim: dim * pose.framed,
            behind,
            contents: shown,
            head: pose.head,
            supersample: !pose.is_life_size(),
            tilt: pose.tilt,
            glare: theme.glare,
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
        if is_frosted {
            self.frosted.push(Frosted {
                id,
                sheet: self.scene.len(),
                behind,
                rest: self.scene.len() + 1,
            });
        }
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
            alpha: self.presence(id) * (1.0 - 0.25 * pose.lift),
            opacity: 1.0,
            dim: 0.0,
            behind: Behind::Clear,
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
            opacity: 1.0,
            dim: 0.0,
            behind: Behind::Clear,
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

/// Opacity of what is in a window. `focus` is as in [`Picture`].
fn opacity(theme: &Theme, focus: f64, pose: &Pose) -> f64 {
    let rest = theme.unfocused_opacity + (theme.focused_opacity - theme.unfocused_opacity) * focus;
    let opacity = rest * (1.0 + (theme.carried_opacity - 1.0) * pose.lift);
    // There is nothing behind a window that covers the screen.
    solid(1.0 + (opacity - 1.0) * pose.framed)
}

fn solid(opacity: f64) -> f64 {
    if opacity > OPAQUE { 1.0 } else { opacity }
}

/// Whether `parts` leave nothing out of something with this size.
fn covers(parts: &[Rectangle<i32, Physical>], size: Size<i32, Physical>) -> bool {
    let whole = Rectangle::from_size(size);
    whole.subtract_rects(parts.iter().copied()).is_empty()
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
            framed: 1.0,
        }
    }

    #[test]
    fn the_focus_decides_how_opaque_a_window_is_unless_it_covers_the_screen() {
        let theme = Theme {
            focused_opacity: 0.9,
            unfocused_opacity: 0.5,
            carried_opacity: 0.8,
            ..Theme::default()
        };
        let place = Rect::new(0.0, 0.0, 400.0, 300.0);
        let mut pose = pose(surface::flat(place), place.size());
        let mut check = |focus, lift, framed, expected: f64| {
            (pose.lift, pose.framed) = (lift, framed);
            assert!((opacity(&theme, focus, &pose) - expected).abs() < 1e-9);
        };
        check(1.0, 0.0, 1.0, 0.9);
        check(0.0, 0.0, 1.0, 0.5);
        check(0.5, 0.0, 1.0, 0.7);
        check(1.0, 1.0, 1.0, 0.72);
        check(0.0, 0.0, 0.5, 0.75);
        check(0.0, 0.0, 0.0, 1.0);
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
