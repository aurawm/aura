//! Turns the state of the compositor into a list of things to draw.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use smithay::backend::renderer::element::memory::{
    MemoryRenderBuffer, MemoryRenderBufferRenderElement,
};
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::utils::RescaleRenderElement;
use smithay::backend::renderer::element::{Element, Id, Kind, render_elements};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::{Color32F, Texture};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Physical, Point, Rectangle, Size};
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::shell::wlr_layer::Layer as WlrLayer;
use tracing::warn;

use crate::config::{Color, Theme};
use crate::geom::{Rect, Vec2, ease, vec2};
use crate::lock::Lock;
use crate::panels::{Host, Panels};
use crate::physics::surface::{self, NODES, Nodes};
use crate::shell::{CELLS, Screen, Shell, Window, WindowId};
use crate::state::{App, Aura, pixels};

mod backdrop;
mod canvas;
pub mod cursor;
mod frost;
mod list;
mod magnifier;
mod notice;
mod page;
mod paper;
mod sheet;
mod strip;

pub use backdrop::Backdrop;
use canvas::{Canvas, Past, covers, opaque_parts};
use frost::{Frost, Lens, Order, Pane};
use list::{Card, fitted};
pub use list::{ICON, List, Row};
pub use magnifier::Magnifier;
pub use notice::Slip;
pub use page::{Entry, Page};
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

/// How far the cursor and what hangs from it may reach onto the next screen, in px.
const REACH: f64 = 256.0;
/// How far a bent sheet reaches beyond the edges of the window, in px, to have
/// room for smooth edges.
const EDGE: f64 = 3.0;
/// A sheet whose nodes are off by less than this, in px, is not bent.
const STRAIGHT: f64 = 0.01;
/// At how many places along an edge to look where a tilted window ends, and how many px
/// it may go astray in between.
const LOOKS: u32 = 16;
const ASTRAY: f64 = 1.0;
/// Down to this size, relative to the pixels of the screen, one look at the contents is
/// enough for each of those.
const LIFE_SIZE: f64 = 0.88;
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
/// How well the cells can be seen in the overview, and how much lighter the one is that the
/// user would go to. Nothing else marks them.
const CELL_FILL: f32 = 0.4;
const CELL_CHOSEN: f32 = 0.14;
/// Dark, but nobody mistakes it for a screen that is off: the screen is locked,
/// and the program that should unlock it is gone.
const ALARM: Color32F = Color32F::new(0.2, 0.0, 0.0, 1.0);

/// In the list of windows, how wide the border of the chosen one is and how round the
/// corners of the pictures are, in px.
const CHOSEN_BORDER: f64 = 2.0;
const SMALL_RADIUS: f64 = 4.0;
/// It takes longer to go through more parts of a window than this than to draw all of it.
const MANY: usize = 16;
/// What programs see in place of something private.
const BLACK: Color = Color([0.0, 0.0, 0.0, 1.0]);

/// What the renderer remembers about a panel or a menu.
#[derive(Debug, Default)]
pub struct PanelPicture {
    canvas: Canvas,
    contents: Memory,
    veil: Memory,
    pane: Pane,
}

impl PanelPicture {
    /// Has to be called when the client changes it.
    pub fn invalidate(&mut self) {
        self.canvas.invalidate();
    }
}

/// What changes the looks of a window little by little.
#[derive(Debug, Clone, Copy)]
pub struct Mood {
    pub is_focused: bool,
    /// Whether the window in the hand would share its slot.
    pub is_inviting: bool,
    /// Whether it wants to be looked at.
    pub is_calling: bool,
    /// Whether a program goes on looking at it.
    pub is_seen: bool,
}

/// What the renderer remembers about a window.
#[derive(Debug, Default)]
pub struct Picture {
    canvas: Canvas,
    strip: Strip,
    contents: Memory,
    shadow: Memory,
    /// What marks it in the overview.
    outline: Memory,
    /// What takes its place in pictures if it is private.
    veil: Memory,
    small: Small,
    /// What has changed in the contents that the window itself has not been drawn with yet.
    missed: Vec<Rectangle<i32, Physical>>,
    /// What is behind the window, if it has that for itself.
    pane: Pane,
    /// 0 if it looks like an unfocused window, 1 if it looks like a focused one.
    focus: f64,
    /// 1 if it would share its slot with the window in the hand, 0 if not.
    inviting: f64,
    /// 1 if it wants to be looked at, 0 if not.
    calling: f64,
    /// 1 if a program goes on looking at it, 0 if not.
    seen: f64,
    /// Whether it could be seen in the last frame, and not another tab in its place.
    pub was_shown: bool,
}

/// What the renderer remembers about a small picture of a window in a list.
#[derive(Debug, Default)]
struct Small {
    contents: Memory,
    veil: Memory,
    /// Which version of the canvas it shows.
    version: u64,
}

impl Picture {
    /// Has to be called when the client changes the window.
    pub fn invalidate(&mut self) {
        self.canvas.invalidate();
    }

    /// Advances the looks by `dt` seconds and returns whether they still change.
    pub fn animate(&mut self, mood: Mood, dt: f64) -> bool {
        let mut moves = false;
        for (value, is_on) in [
            (&mut self.focus, mood.is_focused),
            (&mut self.inviting, mood.is_inviting),
            (&mut self.calling, mood.is_calling),
            (&mut self.seen, mood.is_seen),
        ] {
            moves |= ease(value, is_on, FOCUS_SPEED, dt);
        }
        moves | self.canvas.fade(dt)
    }

    /// Whether nothing shows through the contents, not even through what they are turning
    /// from.
    fn is_opaque(&self) -> bool {
        self.canvas.is_opaque() && self.canvas.past().is_none_or(|past| past.is_opaque)
    }

    /// The parts of a window that hide what is behind it, relative to the bounds of its
    /// mesh. With frost behind it, all of the inside does.
    fn opaque_parts(
        &self,
        pose: &Pose,
        mesh: &Mesh,
        is_frosted: bool,
    ) -> Vec<Rectangle<i32, Physical>> {
        let (border, head, mut inside) = pose.frame();
        let mut parts = vec![Rectangle::from_size(inside)];
        if !is_frosted {
            let size = self.canvas.size();
            inside = Size::from((size.w.min(inside.w), (size.h + head).min(inside.h)));
            parts = self.canvas.opaque().to_vec();
            for part in &mut parts {
                part.loc.y += head;
            }
        }
        let radius = (pose.radius - pose.border).max(0.0).ceil() as i32;
        (without_corners(&parts, inside, radius).into_iter())
            .filter_map(|mut part| {
                part.loc += (border, border).into();
                pose.pixels_within(part, mesh)
            })
            .collect()
    }

    /// What there is to see now, for something else to emerge from.
    pub fn as_past(&self) -> Option<Past> {
        self.canvas.as_past()
    }

    /// Has the contents emerge from what was there before.
    pub fn emerge_from(&mut self, past: Option<Past>) {
        self.canvas.emerge_from(past);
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
    /// The chosen window in the list.
    chosen: Memory,
    /// The cells of a workspace in the overview, for each output by its name.
    cells: BTreeMap<String, [Memory; CELLS]>,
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
            chosen: Memory::default(),
            cells: BTreeMap::new(),
            curtain: Id::new(),
            alarm: Id::new(),
        })
    }

    /// What there is to see of a private window by itself.
    pub fn blank(&self, size: Size<i32, Physical>) -> SceneElement {
        let (id, area) = (self.curtain.clone(), Rectangle::from_size(size));
        SolidColorRenderElement::new(id, area, 0_usize, Color32F::BLACK, Kind::Unspecified).into()
    }

    /// Has to be called when an output goes away.
    pub fn forget(&mut self, output: &Output) {
        self.grounds.remove(&output.name());
        self.cells.remove(&output.name());
    }
}

/// Everything there is to see on an output, from front to back.
#[derive(Default)]
pub struct Scene {
    elements: Vec<SceneElement>,
    /// How many of them, at the front, are the cursor.
    cursor: usize,
    /// What the screen shows instead if somebody looks closely, with the same cursor. That
    /// is not in pictures for programs.
    enlarged: Option<Vec<SceneElement>>,
    /// The window that covers everything and that the hardware may show as it is.
    pub covering: Option<WindowId>,
    /// What programs get to see in place of some elements, by where these are. `None` is
    /// nothing at all.
    instead: BTreeMap<usize, Option<SceneElement>>,
}

impl Scene {
    pub fn elements(&self) -> &[SceneElement] {
        self.enlarged.as_ref().unwrap_or(&self.elements)
    }

    /// Everything that may be in a picture for a program.
    pub fn for_programs(&self, with_cursor: bool) -> Vec<&SceneElement> {
        let start = if with_cursor { 0 } else { self.cursor };
        (self.elements.iter().enumerate().skip(start))
            .filter_map(|(index, element)| match self.instead.get(&index) {
                Some(other) => other.as_ref(),
                None => Some(element),
            })
            .collect()
    }

    pub fn without_cursor(&self) -> &[SceneElement] {
        &self.elements()[self.cursor..]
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
        let entries = self.guide.entries(&self.config, self.modifier());
        let private = self.apps.iter().filter(|(_, app)| app.is_private);
        let private = private.map(|(id, _)| *id).collect();
        let dragged = self.dragged_at().into();
        let mut director = Director {
            renderer: self.backend.renderer(),
            stage: &mut self.stage,
            shell: &self.shell,
            apps: &mut self.apps,
            panels: &mut self.panels,
            theme: &self.config.theme,
            backdrop: (self.wallpapers.get(&output.name())).and_then(|w| w.backdrop.as_ref()),
            output,
            screen,
            index,
            pixels: pixels(output).unwrap_or_default(),
            scale,
            scene: Vec::new(),
            covering: None,
            frosted: Vec::new(),
            private,
            instead: BTreeMap::new(),
        };

        let mut cursor = 0;
        let pointer = self.pointer.current_location().into();
        // On the next screen one can see the rest of what is at the edge of this one.
        let reaches = |point| screen.area.inset(-REACH).contains(point);
        if reaches(pointer) {
            let at = director.place(pointer);
            director.scene = (self.cursor).elements(director.renderer, (at.x, at.y).into(), scale);
            cursor = director.scene.len();
        }
        if let Some(icon) = self.drag_icon.as_ref().filter(|_| reaches(dragged)) {
            director.surface(&icon.surface, dragged + icon.offset.into());
        }
        match &self.lock {
            Some(lock) => director.lock(lock),
            None => {
                let width = f64::from(director.theme.border_width.max(2)) * scale;
                let color = director.theme.shared;
                director.frames(
                    self.captures
                        .audience
                        .frames(output, width.round() as i32, color),
                );
                if self.switcher.list.is_on(&output.name()) {
                    director.list(&mut self.switcher.list);
                }
                if self.shell.active_screen() == index {
                    let usable = screen.usable.translated(-screen.area.min());
                    let (text, slip) = self.notices.as_slip();
                    let (renderer, theme) = (&mut *director.renderer, director.theme);
                    let slip = slip.elements(renderer, text, usable, scale, theme);
                    director.scene.extend(slip);
                    let renderer = &mut *director.renderer;
                    let page = (self.guide.page).elements(renderer, entries, usable, scale, theme);
                    director.scene.extend(page);
                }
                let ground = director.desktop();
                director.frost(ground);
            }
        }
        let size = director.pixels;
        let mut scene = Scene {
            elements: director.scene,
            cursor,
            enlarged: None,
            covering: director.covering,
            instead: director.instead,
        };
        if self.magnifier.is_on() && screen.area.contains(pointer) {
            let at = (pointer - screen.area.min()) * scale;
            let background = self.config.theme.background.0;
            let renderer = self.backend.renderer();
            let around = scene.without_cursor();
            let part = (self.magnifier).enlarge(renderer, around, size, at, background);
            if let Some(part) = part {
                let mut all = (self.cursor).elements(renderer, (at.x, at.y).into(), scale);
                scene.cursor = all.len();
                all.push(part);
                scene.enlarged = Some(all);
                scene.covering = None;
            }
        }
        scene
    }
}

/// Shows a picture that was made in the pixels of the screen, and would get larger again if
/// the scale counted.
fn as_painted(
    renderer: &mut GlesRenderer,
    picture: &MemoryRenderBuffer,
    at: Point<i32, Physical>,
    alpha: Option<f32>,
    scale: f64,
    kind: Kind,
) -> Option<SceneElement> {
    let place = at.to_f64();
    let element = MemoryRenderBufferRenderElement::from_buffer(
        renderer, place, picture, alpha, None, None, kind,
    );
    let element = element
        .inspect_err(|err| warn!("cannot draw a picture of ours: {err}"))
        .ok()?;
    Some(RescaleRenderElement::from_element(element, at, 1.0 / scale).into())
}

/// A surface and everything that belongs to it, as the client has drawn it.
pub fn surface_elements(
    renderer: &mut GlesRenderer,
    root: &WlSurface,
    at: Point<i32, Physical>,
    scale: f64,
) -> Vec<SceneElement> {
    render_elements_from_surface_tree(renderer, root, at, scale, 1.0, Kind::Unspecified)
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
    /// A sheet without anything around it that is seen as it is.
    fn plain(nodes: Nodes, size: Vec2) -> Self {
        Self {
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

    /// How wide the border is, how much of the tabs shows, and the size of all that is
    /// inside of the border.
    fn frame(&self) -> (i32, i32, Size<i32, Physical>) {
        let border = self.border.round() as i32;
        let inside = |side: f64| (side as i32 - 2 * border).max(0);
        let inside = (inside(self.size.x), inside(self.size.y)).into();
        (border, self.head as i32, inside)
    }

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

    /// Whether its pixels are about as large as those of the screen, or larger. That
    /// includes windows that only lean a little.
    fn is_life_size(&self) -> bool {
        let corner = |i: usize| self.nodes[i];
        let (right, down) = (surface::SIDE - 1, NODES - surface::SIDE);
        let is_long = |from, to, length| (corner(to) - corner(from)).length() >= length * LIFE_SIZE;
        self.flat.is_some()
            || is_long(0, right, self.size.x)
                && is_long(down, NODES - 1, self.size.x)
                && is_long(0, down, self.size.y)
                && is_long(right, NODES - 1, self.size.y)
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
        let (min, max) = (part.loc.to_f64(), (part.loc + part.size).to_f64());
        let (min, max) = (vec2(min.x, min.y), vec2(max.x, max.y));
        let (min, max) = match self.upright {
            Some(place) => {
                let ratio = vec2(place.w / self.size.x, place.h / self.size.y);
                (
                    place.min() + min.scale(ratio),
                    place.min() + max.scale(ratio),
                )
            }
            None => self.surely_within(min, max),
        };
        let loc: Point<i32, Physical> = (min.x.ceil() as i32, min.y.ceil() as i32).into();
        let end: Point<i32, Physical> = (max.x.floor() as i32, max.y.floor() as i32).into();
        (end.x > loc.x && end.y > loc.y)
            .then(|| Rectangle::from_extremities(loc, end))
            .map(|place| Rectangle::new(place.loc - mesh.bounds().loc, place.size))
    }

    /// The corners of a rectangle on the output that is covered by the part of the window
    /// from `min` to `max`, however the window is tilted and bent: it begins where all of
    /// the left edge is over, ends before any of the right one, and so on. If it is empty
    /// they are the wrong way round.
    fn surely_within(&self, min: Vec2, max: Vec2) -> (Vec2, Vec2) {
        let at =
            |x: f64, y: f64| surface::eval(&self.nodes, vec2(x / self.size.x, y / self.size.y));
        let mut near = vec2(f64::MIN, f64::MIN);
        let mut far = vec2(f64::MAX, f64::MAX);
        for look in 0..=LOOKS {
            let along = min.lerp(max, f64::from(look) / f64::from(LOOKS));
            near.x = near.x.max(at(min.x, along.y).x);
            near.y = near.y.max(at(along.x, min.y).y);
            far.x = far.x.min(at(max.x, along.y).x);
            far.y = far.y.min(at(along.x, max.y).y);
        }
        let astray = vec2(ASTRAY, ASTRAY);
        (near + astray, far - astray)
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

/// What a sheet belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Owner {
    Window(WindowId),
    Panel(u32),
}

/// A sheet in the scene that needs a picture of what is behind it.
struct Frosted {
    owner: Owner,
    sheet: usize,
    behind: Behind,
    /// Where the elements begin that are behind it.
    rest: usize,
    /// Whether it is the only window that moves, so that all behind it lies still.
    roams: bool,
}

/// Arranges the picture for one output, front to back.
struct Director<'a> {
    renderer: &'a mut GlesRenderer,
    stage: &'a mut Stage,
    shell: &'a Shell,
    apps: &'a mut BTreeMap<WindowId, App>,
    panels: &'a mut Panels,
    theme: &'a Theme,
    backdrop: Option<&'a Backdrop>,
    output: &'a Output,
    screen: &'a Screen,
    index: usize,
    /// The size of the output.
    pixels: Size<i32, Physical>,
    scale: f64,
    scene: Vec<SceneElement>,
    covering: Option<WindowId>,
    /// Front to back.
    frosted: Vec<Frosted>,
    /// The windows that programs get no pictures of.
    private: BTreeSet<WindowId>,
    /// As in [`Scene`].
    instead: BTreeMap<usize, Option<SceneElement>>,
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

    /// Shows the user what programs keep looking at. Those do not have to see that.
    fn frames(&mut self, frames: Vec<SolidColorRenderElement>) {
        let start = self.scene.len();
        self.scene
            .extend(frames.into_iter().map(SceneElement::from));
        self.hide(start..self.scene.len(), None);
    }

    /// Fills the whole screen with one colour.
    fn cover(&mut self, id: Id, color: Color32F) {
        let area = Rectangle::from_size(self.pixels);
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
            .filter(|id| shell.is_airborne(*id) || self.is_here(*id))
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
            && shell.camera_of(id).is_plain()
            && let Some(root) = self.root_of(id)
        {
            for front in grounded.iter().take_while(|other| **other != id) {
                self.lone(*front, Behind::Everything);
            }
            let start = self.scene.len();
            // Nothing of ours is around it, which allows the hardware to put it on the screen
            // without us copying it.
            let (surface, contents) = &root;
            self.surface(surface, self.screen.area.min() - *contents);
            if !shell.is_fullscreen_by_itself(id) && self.is_see_through(id, start) {
                // Then it needs a picture of what is behind it, as if it was the only tile.
                self.scene.truncate(start);
                self.lone(id, Behind::Ground);
                return self.ground();
            }
            self.cover(self.stage.curtain.clone(), Color32F::BLACK);
            if self.private.contains(&id) {
                // The black behind it is all there is to see.
                self.hide(start..self.scene.len() - 1, None);
            }
            self.covering = Some(id);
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
            self.window(*id, Behind::Ground, self.presence(*id));
        }
        // A tab that is not in its slot yet lets another one be seen.
        for front in airborne.iter().chain(&tiled) {
            if let Some(id) = shell.tab_behind(*front)
                && self.is_here(id)
            {
                let alpha = solid(self.presence(id) * shell.opacity_behind(*front));
                self.window(id, Behind::Ground, alpha);
            }
        }
        for id in &tiled {
            self.shadow(*id);
        }
        if !shell.is_landing_among_tabs() {
            self.landing_spot();
        }
        self.cells();
        self.ground()
    }

    /// What is behind all tiles. Returns where it begins.
    fn ground(&mut self) -> usize {
        let ground = self.scene.len();
        self.layer(WlrLayer::Bottom);
        self.layer(WlrLayer::Background);
        if let Some(backdrop) = self.backdrop {
            self.scene.push(backdrop.covering(self.pixels).into());
        }
        ground
    }

    /// Whether a window belongs to this screen and may be seen there right now.
    fn is_here(&self, id: WindowId) -> bool {
        self.shell.screen_of(id) == Some(self.index) && self.shell.is_around(id)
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
        let (size, scale, output) = (self.pixels, self.scale, self.output.name());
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
            let picture = match window.owner {
                Owner::Window(id) => (self.apps.get_mut(&id))
                    .map(|app| (&mut app.picture.pane, &mut app.picture.contents)),
                Owner::Panel(id) => (self.panels.get_mut(id))
                    .map(|panel| (&mut panel.picture.pane, &mut panel.picture.contents)),
            };
            let (Some(SceneElement::Sheet(sheet)), Some((pane, contents))) =
                (front.get_mut(window.sheet), picture)
            else {
                continue;
            };
            // If the picture covers all of the screen, it stays the same wherever the window
            // goes. That is only worth it as long as nothing behind it moves.
            let place = match window.roams && !pane.is_restless() {
                true => Rectangle::from_size(size),
                false => sheet.bounds(),
            };
            let (changed, frost) = match window.behind {
                Behind::Everything => &look(pane, place, rest),
                Behind::Ground | Behind::Clear => &shared,
            };
            contents.uncover(sheet, changed);
            sheet.set_frost(frost.clone());
            // Out of focus it may still give something away, even next to it.
            let around = order(sheet.bounds()).around();
            let start = match window.behind {
                Behind::Everything => window.rest,
                Behind::Ground | Behind::Clear => ground,
            };
            let shines_through = (self.instead.range(start..)).any(|(at, _)| {
                let hidden = rest[at - window.rest].geometry(scale.into());
                hidden.overlaps(around)
            });
            if shines_through {
                let clear = sheet.without_frost();
                (self.instead.entry(window.sheet)).or_insert_with(|| Some(clear.into()));
            }
        }
    }

    /// A window in front of others, and its shadow, which cannot be seen through it.
    fn lone(&mut self, id: WindowId, behind: Behind) {
        self.window(id, behind, self.presence(id));
        self.shadow(id);
        if let Some(window) =
            (self.frosted.last_mut()).filter(|window| window.owner == Owner::Window(id))
        {
            window.rest = self.scene.len();
        }
    }

    /// The windows that one can choose from.
    fn list(&mut self, list: &mut List) {
        let cards = list.cards();
        for card in &cards {
            self.small(card, list.presence());
        }
        let theme = self.theme;
        if let Some(card) = cards.iter().find(|card| card.is_chosen) {
            let [min, max] = [card.place.min(), card.place.max()].map(|p| (p * self.scale).round());
            let place = Rect::from_min_size(min, max - min);
            let style = Style {
                size: place.size(),
                radius: f64::from(theme.corner_radius) * self.scale * 0.5,
                border: (CHOSEN_BORDER * self.scale).round(),
                colors: theme.border_focused,
                fill: fade(theme.border_focused[0], CELL_CHOSEN),
                alpha: list.presence(),
                ..Style::default()
            };
            let mesh = Pose::plain(surface::flat(place), place.size()).mesh(0.0);
            let painter = &self.stage.painter;
            let sheet = (self.stage.chosen).sheet(painter, Layer::Fill, mesh, style);
            self.scene.push(sheet.into());
        }
        let paper = list.element(self.renderer, self.scale, theme);
        self.scene.extend(paper);
    }

    /// A picture of a window as small as it has to be, wherever the window is.
    fn small(&mut self, card: &Card, presence: f64) {
        let Some(App {
            window, picture, ..
        }) = self.apps.get_mut(&card.id)
        else {
            return;
        };
        let canvas = &mut picture.canvas;
        // The scale of its own screen may be another one.
        let scale = canvas.scale().unwrap_or(self.scale);
        if let Some(window) = window
            && let Some(surface) = window.wl_surface()
        {
            let changed = canvas.update(self.renderer, &surface, window.geometry(), scale, false);
            picture.missed.extend(changed);
        }
        let Some(texture) = picture.canvas.texture().cloned() else {
            return;
        };
        let size = picture.canvas.size();
        if picture.missed.len() > MANY {
            picture.missed = vec![Rectangle::from_size(size)];
        }
        let size = vec2(size.w.into(), size.h.into());
        let place = fitted(size / scale, card.picture);
        let place = Rect::from_min_size(
            (place.min() * self.scale).round(),
            place.size() * self.scale,
        );
        let pose = Pose::plain(surface::flat(place), size);
        let mesh = pose.mesh(0.0);
        let small = &mut picture.small;
        let version = picture.canvas.version();
        let is_new = std::mem::replace(&mut small.version, version) != version;
        let changed = is_new.then(|| Rectangle::from_size(mesh.bounds().size));
        let style = Style {
            size,
            radius: SMALL_RADIUS * self.scale * size.x / place.w.max(1.0),
            contents: size,
            alpha: presence,
            supersample: !pose.is_life_size(),
            ..Style::default()
        };
        let painter = &self.stage.painter;
        let veil = self.private.contains(&card.id).then(|| {
            let style = Style {
                fill: BLACK,
                ..style
            };
            small.veil.sheet(painter, Layer::Fill, mesh.clone(), style)
        });
        let contents = Layer::Contents(Contents {
            texture,
            strip: None,
            past: None,
            changed: changed.into_iter().collect(),
            opaque: Vec::new(),
        });
        let sheet = small.contents.sheet(painter, contents, mesh, style);
        let at = self.scene.len();
        self.scene.push(sheet.into());
        if veil.is_some() {
            self.hide(at..at + 1, veil);
        }
    }

    fn surface(&mut self, root: &WlSurface, at: Vec2) {
        let at = self.pixel(at);
        (self.scene).extend(surface_elements(self.renderer, root, at, self.scale));
    }

    fn layer(&mut self, layer: WlrLayer) {
        self.panels_on(&Host::Layer(self.output.name(), layer));
    }

    fn menus(&mut self, id: WindowId) {
        self.panels_on(&Host::Window(id));
    }

    fn panels_on(&mut self, host: &Host) {
        let is_private = matches!(host, Host::Window(id) if self.private.contains(id));
        for id in self.panels.on(host) {
            self.panel(id, is_private);
        }
    }

    /// A panel or a menu. The picture of it is what is left to see when it is taken away.
    fn panel(&mut self, id: u32, is_private: bool) {
        let Some((nodes, is_still)) = self.panels.seen(id) else {
            return;
        };
        let nodes = nodes.map(|node| self.place(node));
        let Some(panel) = self.panels.get_mut(id) else {
            return;
        };
        let has_glass = self.theme.blur > 0 && panel.is_frosted(self.theme.frosted_panels);
        let is_left_out = panel.is_private();
        let start = self.scene.len();
        let (bounds, alpha) = (panel.bounds(), solid(panel.opacity()));
        let surface = panel.surface().cloned();
        if panel.is_plain() {
            panel.picture = PanelPicture::default();
            if let Some(surface) = surface {
                let corner = nodes[0] / self.scale + self.screen.area.min();
                self.surface(&surface, corner - bounds.loc.into());
            }
            if is_left_out {
                self.hide(start..self.scene.len(), None);
            }
            return;
        }

        let canvas = &mut panel.picture.canvas;
        let mut changed = Vec::new();
        if let Some(surface) = surface {
            changed = canvas.update(self.renderer, &surface, bounds, self.scale, false);
        }
        let Some(texture) = canvas.texture().cloned() else {
            return;
        };
        let size = vec2(canvas.size().w.into(), canvas.size().h.into());
        let pose = Pose {
            flat: is_still.then(|| Rect::from_min_size(nodes[0].round(), size)),
            ..Pose::plain(nodes, size)
        };
        let mesh = pose.mesh(0.0);
        if !mesh.bounds().overlaps(Rectangle::from_size(self.pixels)) {
            return;
        }
        let behind = match has_glass && !canvas.is_opaque() {
            true => Behind::Everything,
            false => Behind::Clear,
        };
        let opaque = match alpha >= 1.0 {
            true => canvas.opaque().to_vec(),
            false => Vec::new(),
        };
        let opaque = (opaque.into_iter())
            .filter_map(|rect| pose.pixels_within(rect, &mesh))
            .collect();
        let style = Style {
            size,
            alpha,
            behind,
            has_holes: true,
            contents: size,
            supersample: !pose.is_life_size(),
            ..Style::default()
        };
        let contents = Layer::Contents(Contents {
            texture,
            strip: None,
            past: None,
            changed,
            opaque,
        });
        let painter = &self.stage.painter;
        let veil = is_private.then(|| {
            let style = Style {
                size,
                alpha,
                fill: BLACK,
                ..Style::default()
            };
            (panel.picture.veil).sheet(painter, Layer::Fill, mesh.clone(), style)
        });
        let sheet = panel.picture.contents.sheet(painter, contents, mesh, style);
        if behind == Behind::Clear {
            panel.picture.pane = Pane::default();
        }
        self.glass(Owner::Panel(id), sheet, behind, false);
        // Something black in place of a notification would tell that there is one.
        if is_left_out || veil.is_some() {
            self.hide(start..start + 1, veil);
        }
    }

    /// Adds a sheet to the scene, with a picture of what is behind it if it needs one.
    /// It `roams` if it is the only thing that moves.
    fn glass(&mut self, owner: Owner, sheet: Sheet, behind: Behind, roams: bool) {
        if behind != Behind::Clear {
            self.frosted.push(Frosted {
                owner,
                sheet: self.scene.len(),
                behind,
                rest: self.scene.len() + 1,
                roams,
            });
        }
        self.scene.push(sheet.into());
    }

    /// Has pictures for programs show something else than these elements.
    fn hide(&mut self, elements: Range<usize>, instead: Option<Sheet>) {
        self.instead.extend(elements.clone().map(|at| (at, None)));
        if let Some(sheet) = instead {
            self.instead.insert(elements.start, Some(sheet.into()));
        }
    }

    /// The surface of a window, and where its contents begin on that.
    fn root_of(&self, id: WindowId) -> Option<(WlSurface, Vec2)> {
        let window = self.apps.get(&id)?.window.as_ref()?;
        Some((
            window.wl_surface()?.into_owned(),
            window.geometry().loc.into(),
        ))
    }

    /// Whether anything could be seen through a window that covers the screen, and that is
    /// what the scene has from `start` on. What it does not reach to is not a part of it.
    fn is_see_through(&self, id: WindowId, start: usize) -> bool {
        let window = self.apps.get(&id).and_then(|app| app.window.as_ref());
        let Some(size) = window.map(|window| window.geometry().size) else {
            return false;
        };
        let size: Size<i32, Physical> = size.to_physical_precise_round(self.scale);
        let size = Size::from((size.w.min(self.pixels.w), size.h.min(self.pixels.h)));
        !covers(&opaque_parts(&self.scene[start..], size, self.scale), size)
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
                    Some(window) if window.is_covered() => match self.apps[&id].is_urgent() {
                        true => Look::Calling,
                        false => Look::Hidden,
                    },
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
        let lies_still = !body.is_awake() && self.shell.camera_of(id).is_plain();
        let flat = lies_still.then(|| {
            let rect = body.upright_rect();
            let [min, max] = [rect.min(), rect.max()].map(|corner| self.place(corner).round());
            let size = max - min;
            Rect::from_min_size(min, vec2(size.x.max(1.0), size.y.max(1.0)))
        });

        let mut framed = 1.0;
        if self.shell.covers_screen(id) {
            let area = self.shell.whole_screen(id)?;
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
        mesh.bounds().overlaps(Rectangle::from_size(self.pixels))
    }

    /// `behind` is what shows through it where it is not opaque, and `alpha` the opacity of
    /// all of it.
    fn window(&mut self, id: WindowId, behind: Behind, alpha: f64) {
        let Some(pose) = self.pose(id) else { return };
        let mesh = pose.mesh(0.0);
        if !self.is_in_sight(&mesh) {
            return;
        }
        let tabs = self.tabs(id).filter(|tabs| !tabs.is_empty());
        let slot = self.shell.window(id).map_or(Rect::default(), |w| w.slot());
        let full_border = self.border();
        // Whoever pulls at an edge wants to see what comes of it, and not what was before.
        let gradual = !self.shell.is_resizing(id);
        let Some(App {
            window,
            picture,
            opacity: own,
            ..
        }) = self.apps.get_mut(&id)
        else {
            return;
        };
        let mut changed = std::mem::take(&mut picture.missed);
        if let Some(window) = window
            && let Some(surface) = window.wl_surface()
        {
            let (canvas, geometry) = (&mut picture.canvas, window.geometry());
            changed.extend(canvas.update(self.renderer, &surface, geometry, self.scale, gradual));
        }
        let Some(texture) = picture.canvas.texture().cloned() else {
            return;
        };

        let size = picture.canvas.size();
        let (border, head, inside) = pose.frame();
        for rect in &mut changed {
            rect.loc += (border, border + head).into();
        }
        let is_short = size.w < inside.w || size.h + head < inside.h;
        if let Some(tabs) = tabs {
            // They are as wide as the slot already, and the client catches up.
            let width = (slot.w * self.scale).round() - full_border * 2.0;
            let size = Size::from(((width as i32).max(1), (pose.tabs as i32).max(1)));
            if (picture.strip).update(self.renderer, tabs, size, self.scale, self.theme) {
                let place = Rectangle::new((border, border).into(), (size.w, head).into());
                changed.push(place);
            }
        }
        // What is beyond the contents takes after them. In the overview, all of it is somewhere
        // else on the sheet.
        if !changed.is_empty() && (is_short || pose.flat.is_none()) {
            changed.push(Rectangle::from_size(mesh.bounds().size));
        }
        let opacity = opacity(self.theme, *own, picture.focus, &pose);
        let is_opaque = opacity >= 1.0 && picture.is_opaque();
        let behind = match is_opaque || self.theme.blur == 0 {
            true => Behind::Clear,
            false => behind,
        };
        if behind != Behind::Everything {
            picture.pane = Pane::default();
        }
        let is_frosted = behind != Behind::Clear;
        let opaque = match alpha >= 1.0 && (is_frosted || opacity >= 1.0) {
            true => picture.opaque_parts(&pose, &mesh, is_frosted),
            false => Vec::new(),
        };
        let past = picture.canvas.past();
        let shown = match pose.flat {
            Some(_) => vec2(size.w.into(), size.h.into()),
            // While it changes size, what is left from before will do.
            None => vec2(texture.size().w.into(), texture.size().h.into()),
        };
        let theme = self.theme;
        let dim = match own {
            Some(_) => 0.0,
            None => theme.unfocused_dim * (1.0 - picture.focus),
        };
        let dim = dim + (INVITING_DIM - dim).max(0.0) * picture.inviting;
        let flash = fade(theme.border_impact, pose.glow as f32);
        // In the overview only the window that is pointed at has a border, as wide as ever.
        let far = self.shell.far();
        let border_color = |i: usize| {
            let (off, on) = (theme.border_unfocused[i], theme.border_focused[i]);
            let color = mix(off, on, picture.focus as f32);
            let color = over(fade(theme.shared, picture.seen as f32), color);
            let color = over(flash, mix(color, theme.alert, picture.calling as f32));
            fade(color, (1.0 - far) as f32)
        };
        let style = Style {
            size: pose.size,
            radius: pose.radius,
            border: pose.border,
            colors: [border_color(0), border_color(1)],
            alpha,
            opacity,
            dim: dim * pose.framed,
            behind,
            past: past.map_or(0.0, Past::left),
            contents: shown,
            head: pose.head,
            supersample: !pose.is_life_size(),
            tilt: pose.tilt,
            glare: theme.glare,
            ..Style::default()
        };
        let painter = &self.stage.painter;
        let contents = Layer::Contents(Contents {
            texture,
            strip: picture.strip.texture().cloned(),
            past: past.cloned(),
            changed,
            opaque,
        });
        if picture.focus * far > 0.0 {
            let zoom = self.shell.camera_of(id).zoom;
            let outline = Pose::plain(pose.nodes, pose.size.scale(zoom));
            let style = Style {
                size: outline.size,
                radius: pose.radius * zoom.y,
                border: full_border,
                colors: theme.border_focused,
                alpha: alpha * picture.focus * far,
                ..Style::default()
            };
            let outline = (picture.outline).sheet(painter, Layer::Fill, outline.mesh(0.0), style);
            self.scene.push(outline.into());
        }
        let is_private = self.private.contains(&id) || past.is_some_and(|past| past.is_private);
        let veil = is_private.then(|| {
            let style = Style {
                size: pose.size,
                radius: pose.radius,
                alpha,
                fill: BLACK,
                ..Style::default()
            };
            (picture.veil).sheet(painter, Layer::Fill, mesh.clone(), style)
        });
        let sheet = picture.contents.sheet(painter, contents, mesh, style);
        let roams = is_frosted && pose.flat.is_none() && self.shell.is_one_moving();
        let at = self.scene.len();
        self.glass(Owner::Window(id), sheet, behind, roams);
        if veil.is_some() {
            self.hide(at..at + 1, veil);
        }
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
        // In the overview only what is in front of something has one.
        let near = 1.0 - self.shell.far();
        let is_in_front = self.shell.is_airborne(id)
            || (self.shell.window(id)).is_some_and(|window| window.is_floating());
        let there = if is_in_front { 1.0 } else { near };
        let alpha = self.presence(id) * (1.0 - 0.25 * pose.lift) * there;
        if alpha <= 0.0 {
            return;
        }
        let Some(App { picture, .. }) = self.apps.get_mut(&id) else {
            return;
        };
        // The border shines on it if it has the focus or has just been hit. A window that
        // covers the screen has none.
        let theme = self.theme;
        let shine = |strength: f64| (strength * theme.glow * pose.framed * near) as f32;
        let color = |i: usize| {
            let lit = mix(theme.shadow, theme.border_focused[i], shine(picture.focus));
            over(fade(theme.border_impact, shine(pose.glow)), lit)
        };
        let style = Style {
            size: pose.size,
            radius: pose.radius,
            colors: [color(0), color(1)],
            alpha,
            offset: vec2(0.0, fall),
            spread,
            ..Style::default()
        };
        let painter = &self.stage.painter;
        let sheet = picture.shadow.sheet(painter, Layer::Shadow, mesh, style);
        self.scene.push(sheet.into());
    }

    /// Shows where the cells of the workspace are, and which one the user would go to.
    fn cells(&mut self) {
        let Some(cells) = self.shell.cells_seen(self.index) else {
            self.stage.cells.remove(&self.output.name());
            return;
        };
        let theme = self.theme;
        let zoom = self.shell.camera(self.screen.workspace).zoom;
        let radius = f64::from(theme.corner_radius) * self.scale * zoom.y;
        let memories = self.stage.cells.entry(self.output.name()).or_default();
        for ((place, is_marked), memory) in cells.into_iter().zip(memories) {
            let corner = (place.min() - self.screen.area.min()) * self.scale;
            let place = Rect::from_min_size(corner, place.size() * self.scale);
            let mesh = Pose::plain(surface::flat(place), place.size()).mesh(0.0);
            if !mesh.bounds().overlaps(Rectangle::from_size(self.pixels)) {
                continue;
            }
            let light = if is_marked { CELL_CHOSEN } else { 0.0 };
            let light = fade(theme.border_focused[0], light);
            let style = Style {
                size: place.size(),
                radius,
                fill: over(light, fade(theme.border_unfocused[0], CELL_FILL)),
                alpha: self.shell.far(),
                ..Style::default()
            };
            let sheet = memory.sheet(&self.stage.painter, Layer::Fill, mesh, style);
            self.scene.push(sheet.into());
        }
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
            ..Style::default()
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

/// Opacity of what is in a window. `own` is what a rule says about it, and `focus` as in
/// [`Picture`].
fn opacity(theme: &Theme, own: Option<f64>, focus: f64, pose: &Pose) -> f64 {
    let rest = theme.unfocused_opacity + (theme.focused_opacity - theme.unfocused_opacity) * focus;
    let rest = own.unwrap_or(rest);
    let opacity = rest * (1.0 + (theme.carried_opacity - 1.0) * pose.lift);
    // Through a window that covers the screen one sees only as much as its program wants.
    solid(1.0 + (opacity - 1.0) * pose.framed)
}

fn solid(opacity: f64) -> f64 {
    if opacity > OPAQUE { 1.0 } else { opacity }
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
    // A window may be smaller than its corners.
    let (between_x, between_y) = ((w - 2 * radius).max(0), (h - 2 * radius).max(0));
    let bands = [
        Rectangle::new((0, radius).into(), (w, between_y).into()),
        Rectangle::new((radius, 0).into(), (between_x, radius).into()),
        Rectangle::new((radius, h - radius).into(), (between_x, radius).into()),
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

    #[test]
    fn a_window_may_be_smaller_than_its_corners() {
        let parts = |w: i32, h: i32| {
            let size = Size::from((w, h));
            without_corners(&[Rectangle::from_size(size)], size, 10)
        };
        let covered = |parts: Vec<Rectangle<i32, Physical>>| -> i32 {
            parts.iter().map(|part| part.size.w * part.size.h).sum()
        };
        assert_eq!(covered(parts(100, 50)), 100 * 50 - 4 * 10 * 10);
        // Only what is between the corners, or nothing at all.
        let low = parts(100, 6);
        assert!(!low.is_empty());
        assert!(low.iter().all(|it| it.loc.x == 10 && it.size.w == 80));
        assert!(parts(12, 6).is_empty() && parts(0, 0).is_empty());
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
        let mut pose = Pose::plain(surface::flat(place), place.size());
        let mut check = |focus, lift, framed, expected: f64| {
            (pose.lift, pose.framed) = (lift, framed);
            assert!((opacity(&theme, None, focus, &pose) - expected).abs() < 1e-9);
        };
        check(1.0, 0.0, 1.0, 0.9);
        check(0.0, 0.0, 1.0, 0.5);
        check(0.5, 0.0, 1.0, 0.7);
        check(1.0, 1.0, 1.0, 0.72);
        check(0.0, 0.0, 0.5, 0.75);
        check(0.0, 0.0, 0.0, 1.0);

        // A rule for the window has the last word, but not on what is in the hand.
        (pose.lift, pose.framed) = (0.0, 1.0);
        for focus in [0.0, 0.5, 1.0] {
            assert_eq!(opacity(&theme, Some(1.0), focus, &pose), 1.0);
        }
        pose.lift = 1.0;
        assert_eq!(opacity(&theme, Some(1.0), 0.0, &pose), 0.8);
    }

    #[test]
    fn a_window_that_moves_hides_only_the_pixels_it_covers() {
        let part = Rectangle::new((2, 2).into(), (396, 296).into());
        for (x, y, zoom) in [(0.0, 0.0, 1.0), (13.4, -7.7, 1.0), (5.5, 9.2, 0.83)] {
            let place = Rect::new(x, y, 400.0 * zoom, 300.0 * zoom);
            let pose = Pose::plain(surface::flat(place), vec2(400.0, 300.0));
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
    fn a_window_that_is_bent_or_turned_hides_only_what_is_surely_behind_it() {
        let part = Rectangle::new((2, 2).into(), (396, 296).into());
        let place = Rect::new(20.0, 30.0, 400.0, 300.0);
        let flat = surface::flat(place);
        let middle = place.center();
        let mut bent = flat;
        bent[1] += vec2(0.0, 9.0);
        bent[7] += vec2(-14.0, 3.0);
        let turned = |by: f64| flat.map(|node| node + (node - middle).perp() * by);
        // The right side goes away from the eye.
        let leaning = flat.map(|node| {
            let shrink = 1.0 + (node.x - middle.x) / 3000.0;
            middle + (node - middle) / shrink
        });
        for (nodes, least) in [
            (bent, 0.8),
            (turned(0.02), 0.8),
            (turned(-0.3), 0.1),
            (leaning, 0.85),
        ] {
            let pose = Pose::plain(nodes, place.size());
            assert_eq!(pose.upright, None);
            let mesh = pose.mesh(0.0);
            let hidden = pose.pixels_within(part, &mesh).unwrap();
            let covered = f64::from(hidden.size.w * hidden.size.h);
            assert!(covered >= least * place.w * place.h, "{hidden:?}");

            // Going around the part, everything that is hidden is on the same side.
            let steps = (0..400).map(f64::from).map(|step| step / 100.0);
            let outline: Vec<_> = (steps)
                .map(|step| match step {
                    ..1.0 => (step, 0.0),
                    ..2.0 => (1.0, step - 1.0),
                    ..3.0 => (3.0 - step, 1.0),
                    _ => (0.0, 4.0 - step),
                })
                .map(|(x, y)| vec2(2.0 + 396.0 * x, 2.0 + 296.0 * y))
                .map(|p| surface::eval(&nodes, vec2(p.x / place.w, p.y / place.h)))
                .collect();
            let min = hidden.loc + mesh.bounds().loc;
            let min = vec2(min.x.into(), min.y.into());
            let size = vec2(hidden.size.w.into(), hidden.size.h.into());
            for corner in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let corner = min + size.scale(vec2(corner.0, corner.1));
                let next = outline.iter().cycle().skip(1);
                let turns = (outline.iter().zip(next))
                    .map(|(a, b)| {
                        let (a, b) = (*a - corner, *b - corner);
                        a.perp().dot(b).atan2(a.dot(b))
                    })
                    .sum::<f64>();
                assert!(turns.abs() > 6.0, "{corner:?} is outside");
            }
        }
        // Standing on its corner, there is little that is certain, and at the side nothing.
        let narrow = Rectangle::new((2, 2).into(), (20, 296).into());
        let pose = Pose::plain(turned(1.0), place.size());
        assert_eq!(pose.pixels_within(narrow, &pose.mesh(0.0)), None);
    }

    #[test]
    fn only_a_window_that_is_shown_smaller_needs_more_than_one_look_for_each_pixel() {
        let place = Rect::new(20.0, 30.0, 400.0, 300.0);
        let away = |by: f64| {
            surface::flat(place).map(|node| {
                let depth = 1.0 + by * (node.x - place.x) / place.w;
                place.center() + (node - place.center()) / depth
            })
        };
        for (by, expected) in [(0.0, true), (0.05, true), (0.3, false)] {
            assert_eq!(Pose::plain(away(by), place.size()).is_life_size(), expected);
        }
    }
}
