//! Window management: which windows exist, in which cell of which workspace and on which
//! screen, where each one belongs, and which has focus.
//!
//! The shell decides and the simulation moves. Whenever something changes, the
//! shell works out the slot of every window and tells its body to go there;
//! nothing here animates anything. There is no Wayland in here either: windows
//! are just ids, so all of it can be tested without a compositor running.

use std::cmp::Ordering;
use std::collections::{BTreeMap, VecDeque};

use crate::config::{Config, FullscreenKind, WORKSPACES};
use crate::geom::{Rect, Vec2, gently, vec2};
use crate::layout::{self, Place, Side, Tabs, Tree};
use crate::physics::surface::Nodes;
use crate::physics::{Body, Event, Impact, Travel, World};

mod drag;
mod resize;
mod scratchpad;
mod slide;
mod sticky;
#[cfg(test)]
mod tests;
mod view;

use drag::Drag;
pub use resize::Edges;
use resize::Resize;
use slide::{Rise, Slide};
pub use view::{CELLS, Camera, CellId};
use view::{Cells, SCRATCHPAD, Scroll};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(u32);

impl WindowId {
    /// What programs call it.
    pub fn number(self) -> u32 {
        self.0
    }
}

/// The outline that marks where a carried window will land. It is a body like
/// any window, so it moves like one.
pub const LANDING_SPOT: WindowId = WindowId(0);

/// Size a window opens from and closes to, relative to its slot.
const POP_SCALE: f64 = 0.82;
/// How long a new window takes to appear, and a closed one to disappear, in seconds.
const OPENING_TIME: f64 = 0.12;
const CLOSING_TIME: f64 = 0.16;
/// A window that is lifted higher than this is in the air. By the second one, there is all
/// to see of the tab behind it.
const AIRBORNE: f64 = 0.02;
const IN_SIGHT: f64 = 0.2;
/// How far a key moves a floating window or an edge, in px, when it is pressed, and each
/// time it repeats because it is held.
pub const KEY_STEP: f64 = 48.0;
pub const HELD_STEP: f64 = 16.0;
/// Part of a floating window that has to stay on screen, in px.
const REACHABLE: f64 = 48.0;

/// How a window that is not a tile opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Floating {
    /// Border included.
    pub size: Vec2,
    pub spot: Spot,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spot {
    /// How much of the space it leaves is to the left of it and above it, from 0 to 1.
    Share(Vec2),
    /// In front of the middle of the window it belongs to.
    Over(WindowId),
}

impl Spot {
    pub const MIDDLE: Self = Self::Share(vec2(0.5, 0.5));
}

#[derive(Debug)]
pub struct Window {
    cell: CellId,
    /// Outer rectangle, border included, as if its cell had the screen to itself. `None`
    /// while tiled.
    floating: Option<Rect>,
    /// Where it was floating before it became a tile, relative to the screen.
    floated: Option<Rect>,
    /// Whether it goes back to the scratchpad with the others from there.
    from_scratchpad: bool,
    /// Whether it does so by itself, because there is a key for this one.
    has_own_key: bool,
    /// Whether it stays in view, whatever cell and workspace its screen shows.
    sticky: bool,
    /// Where it was floating before it had to fit on a screen of another size.
    before: Option<Before>,
    slot: Rect,
    /// Everything in its slot in the order of the tabs, including the window
    /// itself and [`LANDING_SPOT`]. Empty if it has the slot to itself.
    tabs: Vec<WindowId>,
    /// Whether another tab is shown in its place.
    covered: bool,
    /// Whether it is about to cover the tab that was shown before.
    arriving: bool,
    visible: bool,
    /// Whether it can still be seen on its way to a workspace that is not on screen.
    leaving: bool,
    /// Seconds since the window was opened, for as long as it is still appearing.
    opening: Option<f64>,
    /// Seconds since the window was closed.
    closing: Option<f64>,
}

impl Window {
    /// Where the window belongs, border included, relative to a screen that shows the cell
    /// its workspace looks at. Input goes by this and not by the current position of the
    /// body.
    pub fn slot(&self) -> Rect {
        self.slot
    }

    pub fn cell(&self) -> CellId {
        self.cell
    }

    pub fn is_floating(&self) -> bool {
        self.floating.is_some()
    }

    /// Whether the window belongs on a screen as it is now, and is not a tab behind
    /// another one.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Everything that shares its slot, in order. Empty if nothing does.
    pub fn tabs(&self) -> &[WindowId] {
        &self.tabs
    }

    /// Whether another tab is shown in its place.
    pub fn is_covered(&self) -> bool {
        self.covered
    }

    pub fn opacity(&self) -> f64 {
        presence(self.opening, self.closing)
    }

    /// Takes a floating window from a screen that covered `from` to the same spot on
    /// `screen`, and all of it into view if the sizes differ. On a screen of the size it
    /// came from it is back where it was, unless somebody has moved it since.
    fn take_over(&mut self, screen: &Screen, from: Rect) {
        let Some(rect) = &mut self.floating else {
            return;
        };
        let (corner, size) = (screen.area.min(), screen.area.size());
        let position = rect.min() - from.min();
        if from.size() == size {
            *rect = Rect::from_min_size(corner + position, rect.size());
            return;
        }
        let is_there = |before: &Before| (before.moved_to - position).length() < 1.0;
        let before = self.before.take().filter(is_there).unwrap_or(Before {
            position,
            screen: from.size(),
            moved_to: position,
        });
        *rect = Rect::from_min_size(corner + before.position, rect.size());
        if before.screen != size {
            *rect = rect.moved_inside(screen.usable);
            self.before = Some(Before {
                moved_to: rect.min() - corner,
                ..before
            });
        }
    }
}

/// Opacity of something that was opened or closed so many seconds ago.
pub fn presence(opening: Option<f64>, closing: Option<f64>) -> f64 {
    let shown = opening.map_or(1.0, |age| gently(age / OPENING_TIME));
    shown * closing.map_or(1.0, |age| gently(1.0 - age / CLOSING_TIME))
}

/// Lets `dt` seconds pass for something that is opening or closing. Returns whether it is
/// gone now.
pub fn grow_older(opening: &mut Option<f64>, closing: &mut Option<f64>, dt: f64) -> bool {
    for age in [&mut *opening, &mut *closing] {
        *age = age.map(|age| age + dt);
    }
    opening.take_if(|age| *age >= OPENING_TIME);
    closing.is_some_and(|age| age >= CLOSING_TIME)
}

/// Positions are relative to the top left corner of the screen.
#[derive(Debug)]
struct Before {
    position: Vec2,
    /// The size of the screen it was on.
    screen: Vec2,
    /// Where it was put instead. If it is not there any more, somebody has moved it.
    moved_to: Vec2,
}

/// A part of a workspace that is as large as the screen.
#[derive(Debug, Default)]
struct Cell {
    tree: Tree<WindowId>,
    /// Least to most recently focused.
    focus: Vec<WindowId>,
    fullscreen: Option<Fullscreen>,
}

#[derive(Debug)]
struct Workspace {
    /// The cell it shows.
    view: CellId,
    /// What it looks at on the way there, in cells to the right and down.
    look: [Travel; 2],
    /// The screen it is on, or was on last.
    screen: usize,
    /// The screen it had to leave, for when that one comes back.
    home: Option<Home>,
}

impl Workspace {
    fn new(index: usize) -> Self {
        let view = CellId::middle_of(index);
        let place = view.place();
        Self {
            view,
            look: [place.x, place.y].map(Travel::at),
            screen: 0,
            home: None,
        }
    }
}

/// The window that covers the others of its cell.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fullscreen {
    id: WindowId,
    kind: FullscreenKind,
    /// Whether the user wants it to be that large.
    by_user: bool,
    /// Whether the program has asked for it, and shows something else than usual
    /// for as long as it lasts.
    by_program: bool,
}

impl Cell {
    /// Which window of a slot is shown: the one that had focus last.
    fn shown(&self, tabs: &[WindowId]) -> WindowId {
        let last = self.focus.iter().rev().find(|id| tabs.contains(id));
        *last.unwrap_or(&tabs[0])
    }

    /// Makes `id` the focused window, and with it the shown one of its slot.
    fn promote(&mut self, id: WindowId) {
        self.focus.retain(|other| *other != id);
        self.focus.push(id);
        if let Some(fullscreen) = &mut self.fullscreen
            && fullscreen.id != id
            && self.tree.tabs(id).contains(&fullscreen.id)
        {
            fullscreen.id = id;
            fullscreen.by_program = false;
        }
    }
}

#[derive(Debug)]
struct Home {
    screen: String,
    /// Whether that screen was showing the workspace.
    shown: bool,
}

/// What a workspace looks like from the outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    /// The screen it is on, or was on last.
    pub screen: usize,
    pub is_shown: bool,
    pub is_empty: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub name: String,
    /// The whole screen in the global coordinate space.
    pub area: Rect,
    /// The part that is not reserved by bars.
    pub usable: Rect,
    /// The workspace it shows.
    pub workspace: usize,
}

impl Screen {
    /// Where the cursor is if it cannot get to `point` because the screen ends before.
    pub fn closest(&self, point: Vec2) -> Vec2 {
        let (min, max) = (self.area.min(), self.area.max());
        vec2(
            point.x.clamp(min.x, max.x - 1.0),
            point.y.clamp(min.y, max.y - 1.0),
        )
    }
}

/// What has happened in a step of time.
#[derive(Debug)]
pub struct Outcome {
    /// Windows whose closing animation is over. They no longer exist.
    pub closed: Vec<WindowId>,
    /// What has hit its slot or the edge of the screen where it can be seen.
    pub impacts: Vec<Impact>,
}

#[derive(Debug)]
pub struct Shell {
    windows: BTreeMap<WindowId, Window>,
    /// Back to front.
    stack: Vec<WindowId>,
    cells: Cells,
    /// The last one is the scratchpad.
    workspaces: Vec<Workspace>,
    screens: Vec<Screen>,
    active_screen: usize,
    /// The workspace the user was on before this one.
    last_workspace: Option<usize>,
    /// Where the pointer is, once somebody has moved it.
    pointer: Option<Vec2>,
    /// What the last screen covered, for as long as there is none.
    dark: Rect,
    world: World<WindowId>,
    /// Dialogs that have to be answered first, by the windows that wait for them.
    dialogs: BTreeMap<WindowId, WindowId>,
    drag: Option<Drag>,
    resize: Option<Resize>,
    scroll: Option<Scroll>,
    slide: Option<Slide>,
    rise: Option<Rise>,
    /// Whether all cells of the workspaces on screen are to be seen at once.
    is_overview: bool,
    /// How far that is, from 0 to 1.
    zoom: Travel,
    gap: f64,
    margin: f64,
    border: f64,
    tab_height: f64,
    drop_preview: bool,
    /// The workspaces that belong to a screen, by its name, even while it is not there.
    claims: BTreeMap<String, Vec<usize>>,
    last_id: u32,
}

/// Which workspaces belong to which screen, as far as the user cares.
fn claims(config: &Config) -> BTreeMap<String, Vec<usize>> {
    let claims = config.output.iter();
    let claims = claims.filter(|(_, output)| !output.workspaces.is_empty());
    claims
        .map(|(name, output)| (name.clone(), output.workspaces.clone()))
        .collect()
}

impl Shell {
    pub fn new(config: &Config) -> Self {
        Self {
            windows: BTreeMap::new(),
            stack: Vec::new(),
            cells: Cells::new(),
            workspaces: (0..=SCRATCHPAD).map(Workspace::new).collect(),
            screens: Vec::new(),
            active_screen: 0,
            last_workspace: None,
            pointer: None,
            dark: Rect::new(0.0, 0.0, 1280.0, 720.0),
            world: World::new(config.physics.clone()),
            dialogs: BTreeMap::new(),
            drag: None,
            resize: None,
            scroll: None,
            slide: None,
            rise: None,
            is_overview: false,
            zoom: Travel::at(0.0),
            gap: config.layout.gap.into(),
            margin: config.layout.margin.into(),
            border: config.theme.border_width.into(),
            tab_height: config.theme.tab_height.into(),
            drop_preview: config.layout.drop_preview,
            claims: claims(config),
            last_id: LANDING_SPOT.0,
        }
    }

    pub fn reconfigure(&mut self, config: &Config) {
        self.gap = config.layout.gap.into();
        self.margin = config.layout.margin.into();
        self.border = config.theme.border_width.into();
        self.tab_height = config.theme.tab_height.into();
        self.drop_preview = config.layout.drop_preview;
        self.world.set_params(config.physics.clone());
        let claims = claims(config);
        if claims != self.claims {
            self.claims = claims;
            self.sort_workspaces();
        }
        self.arrange();
    }

    // --- what is on screen -------------------------------------------------

    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.windows.get(&id)
    }

    /// A window that is known to exist, because it was just looked at or has the focus.
    fn known(&mut self, id: WindowId) -> &mut Window {
        self.windows.get_mut(&id).expect("the window exists")
    }

    pub fn body(&self, id: WindowId) -> Option<&Body> {
        self.world.body(id)
    }

    /// The shape in which a window can be seen right now, and where on the screens.
    pub fn seen(&self, id: WindowId) -> Option<Nodes> {
        let (nodes, camera) = (self.world.seen(id)?, self.camera_of(id));
        Some(match camera.is_plain() {
            true => nodes,
            false => nodes.map(|node| camera.show(node)),
        })
    }

    pub fn is_animating(&self) -> bool {
        self.world.is_awake()
            || self.drag.is_some()
            || self.zoom.is_moving()
            || (self.workspaces.iter()).any(|w| w.look.iter().any(Travel::is_moving))
            || (self.windows.values()).any(|w| w.opening.is_some() || w.closing.is_some())
    }

    /// Whether a hand can take hold of a window. A program that asks for it may be late,
    /// and nobody would know what became of a window that has left the screen.
    fn is_at_hand(&self, id: WindowId) -> bool {
        self.present(id).is_some_and(|w| self.is_in_reach(w.cell))
    }

    /// A window, unless there is only a picture of it left.
    fn present(&self, id: WindowId) -> Option<&Window> {
        self.windows.get(&id).filter(|w| w.closing.is_none())
    }

    /// Whether there is one window that moves, and only one.
    pub fn is_one_moving(&self) -> bool {
        let bodies = self.windows.keys().filter_map(|id| self.world.body(*id));
        bodies.filter(|body| body.is_awake()).count() == 1
    }

    fn fullscreen(&self, id: WindowId) -> Option<Fullscreen> {
        let window = self.windows.get(&id)?;
        let fullscreen = self.cells[window.cell].fullscreen;
        fullscreen.filter(|fullscreen| fullscreen.id == id)
    }

    pub fn fullscreen_kind(&self, id: WindowId) -> Option<FullscreenKind> {
        self.fullscreen(id).map(|fullscreen| fullscreen.kind)
    }

    /// Whether it is fullscreen in one way or another.
    pub fn is_fullscreen(&self, id: WindowId) -> bool {
        self.fullscreen(id).is_some()
    }

    /// Whether a window has a whole screen to itself, without a border or tabs.
    pub fn covers_screen(&self, id: WindowId) -> bool {
        self.fullscreen_kind(id) == Some(FullscreenKind::Real)
    }

    /// Whether the program should know that its window is fullscreen. If only the
    /// user has made it larger it goes on as usual, with all of its controls.
    pub fn is_fullscreen_to_program(&self, id: WindowId) -> bool {
        self.covers_screen(id) || self.fullscreen(id).is_some_and(|f| f.by_program)
    }

    /// Whether a window is fullscreen and nobody but its program has wanted that. Programs
    /// are promised that nothing can be seen behind them then.
    pub fn is_fullscreen_by_itself(&self, id: WindowId) -> bool {
        self.fullscreen(id)
            .is_some_and(|f| f.by_program && !f.by_user)
    }

    /// The window that covers a whole screen, if any.
    pub fn covering(&self, screen: usize) -> Option<WindowId> {
        let screen = self.screens.get(screen).filter(|_| !self.is_overview)?;
        let fullscreen = self.cells[self.view(screen.workspace)].fullscreen?;
        (fullscreen.kind == FullscreenKind::Real).then_some(fullscreen.id)
    }

    /// The screen whose workspace a window is on.
    pub fn screen_of(&self, id: WindowId) -> Option<usize> {
        let window = self.windows.get(&id)?;
        Some(self.workspaces[window.cell.workspace].screen)
    }

    /// Whether a window is in the hand, or still on its way down from there.
    pub fn is_airborne(&self, id: WindowId) -> bool {
        self.world
            .body(id)
            .is_some_and(|body| body.lift() > AIRBORNE)
    }

    /// Whether any window is, so that it may hit something soon.
    pub fn is_any_airborne(&self) -> bool {
        self.windows.keys().any(|id| self.is_airborne(*id))
    }

    /// Whether a window belongs in front of the tiles.
    pub fn is_raised(&self, id: WindowId) -> bool {
        let floats = |w: &Window| w.is_floating() || w.closing.is_some();
        self.windows.get(&id).is_some_and(floats) || self.is_fullscreen(id)
    }

    /// Windows from front to back: first whatever is up in the air, then
    /// floating and fullscreen windows, then tiles.
    pub fn stacking(&self) -> Vec<WindowId> {
        let layer = |id: WindowId| match () {
            _ if self.is_airborne(id) => 0,
            _ if self.is_raised(id) => 1,
            _ => 2,
        };
        let mut order: Vec<_> = self.stack.iter().rev().copied().collect();
        order.sort_by_key(|id| layer(*id));
        order
    }

    /// The tab to draw behind a window that does not cover its slot at the
    /// moment: the one that was shown before, or will be once it is gone.
    pub fn tab_behind(&self, id: WindowId) -> Option<WindowId> {
        let window = self.windows.get(&id)?;
        if window.covered || !(window.arriving || self.is_dragging(id)) {
            return None;
        }
        let focus = &self.cells[window.cell].focus;
        (focus.iter().rev())
            .find(|other| **other != id && window.tabs.contains(other))
            .copied()
    }

    /// How much there is to see of the tab behind a window, from 0 to 1. One can look through
    /// a window in the air at what else is in its slot, but not through a tile. If that tab
    /// did not fade meanwhile, the window would get brighter all at once when it lands.
    pub fn opacity_behind(&self, id: WindowId) -> f64 {
        match self.world.body(id) {
            Some(body) if self.is_dragging(id) || self.is_airborne(id) => {
                gently((body.lift() - AIRBORNE) / (IN_SIGHT - AIRBORNE))
            }
            _ => 1.0,
        }
    }

    /// Whether the layout shows that the window in the hand would become a tab.
    pub fn is_landing_among_tabs(&self) -> bool {
        self.offered().is_some()
    }

    /// The window in the hand.
    pub fn carried(&self) -> Option<WindowId> {
        self.drag.as_ref().map(|drag| drag.id)
    }

    /// The window whose tab is at `point`. In the overview tabs are too small for that.
    pub fn tab_at(&self, point: Vec2) -> Option<WindowId> {
        let id = self.window_at(point).filter(|_| !self.is_overview)?;
        let window = &self.windows[&id];
        let height = self.tab_height(id);
        let is_above = point.y < window.slot.y + self.border + height;
        if height == 0.0 || !is_above || self.covers_screen(id) {
            return None;
        }
        let index = layout::tab_index(window.slot, window.tabs.len(), point.x);
        Some(window.tabs[index]).filter(|id| *id != LANDING_SPOT)
    }

    /// The topmost window at `point`, going by where windows belong. The one in the hand is
    /// in front of all of them, but nobody points at that.
    pub fn window_at(&self, point: Vec2) -> Option<WindowId> {
        let screen = self.screen_at(point)?;
        let point = (self.lies_at(self.screens[screen].workspace)).find(point);
        self.stacking().into_iter().find(|id| {
            let window = &self.windows[id];
            window.visible
                && !self.is_dragging(*id)
                && window.closing.is_none()
                && window.slot.contains(point)
                && self.workspaces[window.cell.workspace].screen == screen
        })
    }

    // --- screens -----------------------------------------------------------

    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }

    /// A screen that was here before gets its workspaces back, except for those
    /// that are shown somewhere else by now. It gets all that belong to it.
    pub fn add_screen(&mut self, name: String, area: Rect) {
        self.stop_slide(0.0);
        let taken = |ws: usize| self.screens.iter().any(|s| s.workspace == ws);
        let free = (0..WORKSPACES).filter(|ws| !taken(*ws));
        let own = self.claims.get(&name);
        let rank = |ws: &usize| match own.is_some_and(|own| own.contains(ws)) {
            true => 0,
            false if self.own_screen(*ws).is_none() => 1,
            false => 2,
        };
        let Some(mut workspace) = free.min_by_key(rank) else {
            return;
        };
        let mut arriving = Vec::new();
        for index in (0..=SCRATCHPAD).filter(|index| !taken(*index)) {
            let home = &mut self.workspaces[index].home;
            let home = home.take_if(|home| home.screen == name);
            if home.as_ref().is_some_and(|home| home.shown) {
                workspace = index;
            }
            if home.is_some() || self.screens.is_empty() {
                arriving.push(index);
            }
        }
        if !arriving.contains(&workspace) {
            arriving.push(workspace);
        }
        let origins: Vec<_> = (arriving.iter())
            .map(|index| self.area_around(*index))
            .collect();
        let screen = self.screens.len();
        self.screens.push(Screen {
            name,
            area,
            usable: area,
            workspace,
        });
        for (index, from) in arriving.into_iter().zip(origins) {
            self.workspaces[index].screen = screen;
            self.take_over_floating(index, from);
        }
        self.sort_workspaces();
        self.arrange();
    }

    /// The screen a workspace belongs to by the configuration, if it is there.
    fn own_screen(&self, workspace: usize) -> Option<usize> {
        let claims = |screen: &Screen| self.claims.get(&screen.name);
        (self.screens.iter())
            .position(|it| claims(it).is_some_and(|claims| claims.contains(&workspace)))
    }

    /// Whether no other screen has a claim to this workspace.
    fn is_free_for(&self, workspace: usize, screen: usize) -> bool {
        self.own_screen(workspace).is_none_or(|own| own == screen)
    }

    /// Takes workspaces to the screens they belong to.
    fn sort_workspaces(&mut self) {
        let active = self.active_screen;
        for index in 0..WORKSPACES {
            let screen = self.workspaces[index].screen;
            let Some(own) = self.own_screen(index).filter(|own| *own != screen) else {
                continue;
            };
            let was_shown = self.is_shown(index);
            if was_shown {
                let Some(next) = self.next_on(screen) else {
                    continue;
                };
                self.active_screen = screen;
                self.bring(next);
            }
            let from = self.area_around(index);
            self.workspaces[index].screen = own;
            self.workspaces[index].home = None;
            self.take_over_floating(index, from);
            // Whoever was looking at it finds it there.
            if was_shown && self.workspace(self.screens[own].workspace).is_empty {
                self.active_screen = own;
                self.bring(index);
            }
        }
        // One that shows nothing yet starts with one of its own.
        for screen in 0..self.screens.len() {
            let shown = self.screens[screen].workspace;
            if self.own_screen(shown) == Some(screen) || !self.workspace(shown).is_empty {
                continue;
            }
            let own = (0..WORKSPACES).find(|ws| self.own_screen(*ws) == Some(screen));
            if let Some(own) = own.filter(|own| !self.is_shown(*own)) {
                self.active_screen = screen;
                self.bring(own);
            }
        }
        self.active_screen = active;
    }

    pub fn screen_named(&self, name: &str) -> Option<usize> {
        self.screens.iter().position(|screen| screen.name == name)
    }

    pub fn update_screen(&mut self, name: &str, area: Rect, usable: Rect) {
        let Some(index) = self.screen_named(name) else {
            return;
        };
        let screen = &mut self.screens[index];
        if (screen.area, screen.usable) == (area, usable) {
            return;
        }
        let old = std::mem::replace(&mut screen.area, area);
        screen.usable = usable;
        self.stop_slide(0.0);
        for workspace in 0..=SCRATCHPAD {
            if self.workspaces[workspace].screen == index {
                self.take_over_floating(workspace, old);
            }
        }
        self.arrange();
    }

    /// Workspaces of a removed screen stay around, on the first one left.
    pub fn remove_screen(&mut self, name: &str) {
        let Some(removed) = self.screen_named(name) else {
            return;
        };
        self.stop_slide(0.0);
        let gone = self.screens.remove(removed);
        self.dark = gone.area;
        self.active_screen = match self.active_screen.cmp(&removed) {
            Ordering::Less => self.active_screen,
            Ordering::Equal => 0,
            Ordering::Greater => self.active_screen - 1,
        };
        for index in 0..=SCRATCHPAD {
            let workspace = &mut self.workspaces[index];
            if workspace.screen == removed {
                workspace.screen = 0;
                workspace.home.get_or_insert_with(|| Home {
                    screen: gone.name.clone(),
                    shown: gone.workspace == index,
                });
                self.take_over_floating(index, gone.area);
            } else if workspace.screen > removed {
                workspace.screen -= 1;
            }
        }
        // Another one may have a claim as well.
        self.sort_workspaces();
        self.arrange();
    }

    /// The area of the screen a workspace is on.
    fn area_around(&self, workspace: usize) -> Rect {
        let screen = self.screens.get(self.workspaces[workspace].screen);
        screen.map_or(self.dark, |screen| screen.area)
    }

    /// Fits the floating windows of a workspace to the screen it is on now,
    /// after it was on one that covered `from`.
    fn take_over_floating(&mut self, index: usize, from: Rect) {
        let Some(screen) = self.screens.get(self.workspaces[index].screen) else {
            return;
        };
        for window in (self.windows.values_mut()).filter(|w| w.cell.workspace == index) {
            window.take_over(screen, from);
        }
    }

    /// The middle of the focused window, or of the screen if there is none. That is where
    /// the cursor goes when something else than the mouse picks a window.
    pub fn middle(&self) -> Option<Vec2> {
        let screen = self.screens.get(self.active_screen)?;
        let contents = self.focused().and_then(|id| self.contents(id));
        let center = contents.unwrap_or(screen.area).center();
        Some(screen.closest(self.lies_at(screen.workspace).show(center)))
    }

    /// The screen at `point`, or the closest one.
    pub fn screen_at(&self, point: Vec2) -> Option<usize> {
        (0..self.screens.len()).min_by(|a, b| {
            let distance = |i: usize| self.screens[i].area.distance_sq(point);
            distance(*a).total_cmp(&distance(*b))
        })
    }

    /// New windows and workspaces appear on the screen the pointer is on, and tiles on
    /// its side of the one they divide.
    pub fn pointer_moved(&mut self, point: Vec2) {
        self.pointer = Some(point);
        if let Some(screen) = self.screen_at(point) {
            self.active_screen = screen;
        }
    }

    /// The screen the user is using.
    pub fn active_screen(&self) -> usize {
        self.active_screen
    }

    /// The workspace the user is looking at, on the screen they are using.
    pub fn active_workspace(&self) -> usize {
        self.screens
            .get(self.active_screen)
            .map_or(0, |screen| screen.workspace)
    }

    /// The part of a screen that tiles share.
    pub fn tiling_area(&self, screen: usize) -> Rect {
        self.screens[screen].usable.inset(self.margin)
    }

    /// What the tiles of a workspace share while it is on screen. Nothing if every screen
    /// is off.
    fn area_of(&self, workspace: usize) -> Option<Rect> {
        let screen = self.workspaces[workspace].screen;
        (screen < self.screens.len()).then(|| self.tiling_area(screen))
    }

    /// Slots of a cell while it has the screen to itself, by the window shown there.
    fn tiles(&self, cell: CellId) -> Vec<(WindowId, Rect)> {
        let Some(area) = self.area_of(cell.workspace) else {
            return Vec::new();
        };
        let cell = &self.cells[cell];
        let slots = cell.tree.arrange(area, self.gap).into_iter();
        slots.map(|(ids, slot)| (cell.shown(ids), slot)).collect()
    }

    // --- what is around the contents ---------------------------------------

    /// Where the contents of a window belong on screen.
    pub fn contents(&self, id: WindowId) -> Option<Rect> {
        let window = self.windows.get(&id)?;
        Some(match self.covers_screen(id) {
            true => window.slot,
            false => self.inside(window.slot, !window.tabs.is_empty()),
        })
    }

    /// The part of its contents that can be seen, and where on the screens, unless they are
    /// shown smaller than they are.
    pub fn contents_in_view(&self, id: WindowId) -> Option<Rect> {
        let window = self.windows.get(&id)?;
        let screen = self.screens.get(self.screen_of(id)?)?;
        let camera = self.lies_at(screen.workspace);
        let is_here = !window.covered && window.cell == self.view(screen.workspace);
        let contents = self
            .contents(id)
            .filter(|_| is_here && camera.is_life_size())?;
        camera.show_rect(contents).round().within(screen.area)
    }

    /// Where those of a new window will belong, so that the client can draw at the right
    /// size before it is shown. Only a floating window that is not fullscreen may choose
    /// for itself, and gets none.
    pub fn contents_for_new(
        &self,
        cell: CellId,
        over: Option<WindowId>,
        floats: bool,
        fullscreen: Option<FullscreenKind>,
    ) -> Option<Rect> {
        let index = self.workspaces[cell.workspace].screen;
        let screen = self.screens.get(index)?;
        let tile = (!floats).then(|| self.slot_for_new(cell, over)).flatten();
        // It takes that from the one it opens over.
        let given = over
            .filter(|_| !floats)
            .and_then(|over| self.fullscreen_kind(over));
        let fullscreen = fullscreen.or(given);
        match fullscreen {
            Some(FullscreenKind::Real) => Some(screen.area),
            Some(FullscreenKind::Pseudo) => {
                let has_tabs = tile.is_some_and(|(_, has_tabs)| has_tabs);
                Some(self.inside(self.tiling_area(index), has_tabs))
            }
            None => tile.map(|(slot, has_tabs)| self.inside(slot, has_tabs)),
        }
    }

    /// The part of a screen that windows of a workspace can use for their contents.
    pub fn room_on(&self, workspace: usize) -> Option<Rect> {
        let screen = self.screens.get(self.workspaces[workspace].screen)?;
        Some(self.inside(screen.usable, false))
    }

    /// Size of a window including the border around `contents`.
    pub fn with_border(&self, contents: Vec2) -> Vec2 {
        contents + vec2(self.border, self.border) * 2.0
    }

    /// How much room a window leaves for tabs, below the border.
    pub fn tab_height(&self, id: WindowId) -> f64 {
        let window = self.windows.get(&id).filter(|w| !w.tabs.is_empty());
        window.map_or(0.0, |window| self.tab_height_in(window.slot))
    }

    fn tab_height_in(&self, slot: Rect) -> f64 {
        // Something has to be left for the window.
        self.tab_height.min((slot.h * 0.4).floor())
    }

    /// The part of a slot that is left for the client.
    fn inside(&self, slot: Rect, has_tabs: bool) -> Rect {
        let mut inside = slot.inset(self.border);
        if has_tabs {
            let tabs = self.tab_height_in(slot);
            inside.y += tabs;
            inside.h -= tabs;
        }
        inside
    }

    // --- opening and closing -----------------------------------------------

    /// Where a new tile goes in a cell whose tiles share `area`: next to the one the user
    /// works in, or to the pointer if that is somewhere else.
    fn place_for_new(&self, cell: CellId, area: Rect) -> Place<WindowId> {
        let focused = self.cells[cell].focus.last().copied();
        let beside =
            focused.filter(|id| cell == self.active_cell() && self.windows[id].floating.is_none());
        let point = self.pointer_in_cell().unwrap_or(area.max());
        (self.cells[cell].tree).place_for_new(beside, point, area, self.gap)
    }

    /// Where the pointer is in the cell it is over.
    fn pointer_in_cell(&self) -> Option<Vec2> {
        let pointer = self.pointer?;
        Some(self.locate(pointer).map_or(pointer, |(_, _, point)| point))
    }

    /// The slot a new tile will get in a cell, and whether it will be a tab there.
    fn slot_for_new(&self, cell: CellId, over: Option<WindowId>) -> Option<(Rect, bool)> {
        let area = self.area_of(cell.workspace)?;
        let mut tree = self.cells[cell].tree.clone();
        let place = (over.and_then(|over| tree.place_among(over)))
            .unwrap_or_else(|| self.place_for_new(cell, area));
        tree.insert(LANDING_SPOT, &place);
        tree.arrange(area, self.gap)
            .into_iter()
            .find(|(ids, _)| ids.contains(&LANDING_SPOT))
            .map(|(ids, slot)| (slot, ids.len() > 1))
    }

    /// Adds a window to a cell, as the focused one there. The user stays where they are.
    pub fn open(&mut self, index: CellId, floating: Option<Floating>) -> WindowId {
        let screen = self.workspaces[index.workspace].screen;
        let usable = self.screens.get(screen).map_or(self.dark, |s| s.usable);
        let area = usable.inset(self.margin);
        let owner = floating.and_then(|floating| match floating.spot {
            Spot::Over(owner) => self.windows.get(&owner),
            Spot::Share(_) => None,
        });
        let from_scratchpad = owner.is_some_and(|owner| owner.from_scratchpad);
        let floating = floating.map(|Floating { size, spot }| {
            let rect = match (owner, spot) {
                (Some(owner), _) => {
                    let middle = owner.slot.center() - self.offset(owner.cell);
                    Rect::from_center_size(middle, size)
                }
                (None, Spot::Share(share)) => {
                    Rect::from_min_size(area.min() + (area.size() - size).scale(share), size)
                }
                (None, Spot::Over(_)) => Rect::from_center_size(area.center(), size),
            };
            rect.round().moved_inside(usable)
        });
        let place = (floating.is_none()).then(|| self.place_for_new(index, area));
        let id = self.add(index, floating, floating.unwrap_or(usable));
        self.known(id).from_scratchpad = from_scratchpad;
        if let Some(place) = place {
            let cell = &mut self.cells[index];
            cell.tree.insert(id, &place);
            // One that floats is in front of whatever is fullscreen.
            cell.fullscreen = None;
        }
        self.arrange();
        id
    }

    /// Opens a tile as a tab in front of another one, if that is a tile as well. It gets the
    /// focus if that one has it.
    pub fn open_over(&mut self, other: WindowId) -> Option<WindowId> {
        let is_free = !self.is_dragging(other);
        let window = self.windows.get(&other).filter(|_| is_free)?;
        let (index, slot) = (window.cell, window.slot);
        let place = self.cells[index].tree.place_among(other)?;
        let before = self.cells[index].focus.clone();
        let id = self.add(index, None, slot);
        let cell = &mut self.cells[index];
        cell.tree.insert(id, &place);
        if before.last() == Some(&other) {
            // Now that both are in the same slot it takes over whatever the other one was.
            cell.promote(id);
        } else {
            cell.focus = before;
            cell.focus.insert(0, id);
        }
        self.arrange();
        Some(id)
    }

    /// Adds a window that still needs a place in the tree, if it does not float.
    fn add(&mut self, index: CellId, floating: Option<Rect>, slot: Rect) -> WindowId {
        self.last_id += 1;
        let id = WindowId(self.last_id);
        self.cells[index].promote(id);
        self.windows.insert(
            id,
            Window {
                cell: index,
                floating,
                floated: None,
                from_scratchpad: false,
                has_own_key: false,
                sticky: false,
                before: None,
                slot,
                tabs: Vec::new(),
                covered: false,
                arriving: false,
                visible: true,
                leaving: false,
                opening: Some(0.0),
                closing: None,
            },
        );
        self.stack.push(id);
        id
    }

    /// Takes a window off the workspace. It stays in the simulation until its
    /// closing animation is over, which [`Shell::tick`] reports.
    pub fn close(&mut self, id: WindowId) {
        if self.is_dragging(id) {
            let in_hand = self.camera_of(id);
            self.drag = None;
            self.world.remove(LANDING_SPOT);
            self.keep_in_place(id, in_hand);
        }
        if self.resize.as_ref().is_some_and(|resize| resize.id == id) {
            self.resize = None;
        }
        self.leave(id);
        let Some(window) = self.windows.get_mut(&id) else {
            return;
        };
        window.closing = Some(0.0);
        if let Some(body) = self.world.body_mut(id) {
            let rect = body.upright_rect();
            body.tangible = false;
            body.send_to(rect);
            body.recede(POP_SCALE);
        }
        self.arrange();
    }

    /// Removes a window from its cell for good. If it is the focused tile, what
    /// takes its place gets the focus as in Hyprland, and not the last one that had it:
    /// that is where the cursor is.
    fn leave(&mut self, id: WindowId) {
        let Some(index) = self.windows.get(&id).map(|window| window.cell) else {
            return;
        };
        let is_focused = self.cells[index].focus.last() == Some(&id);
        let tiles = self.tiles(index);
        let tile = tiles.iter().find(|(shown, _)| *shown == id);
        let mut tabs = self.cells[index].tree.tabs(id).to_vec();
        tabs.retain(|other| *other != id);
        // Among tabs it is the slot that fills the screen, unless it is only for this one, or
        // nobody but its program wanted that.
        let large = self
            .fullscreen(id)
            .filter(|it| it.kind == FullscreenKind::Pseudo && it.by_user);
        self.detach(id);
        if !tabs.is_empty()
            && let Some(large) = large
        {
            let cell = &mut self.cells[index];
            let next = cell.shown(&tabs);
            cell.fullscreen = Some(Fullscreen {
                id: next,
                by_program: false,
                ..large
            });
            cell.promote(next);
        }
        let middle = tile.filter(|_| is_focused).map(|(_, slot)| slot.center());
        // Nobody sees what is behind a fullscreen window.
        let Some(middle) = middle.filter(|_| self.cells[index].fullscreen.is_none()) else {
            return;
        };
        let distance = |slot: Rect| slot.distance_sq(middle);
        let next = (self.tiles(index).into_iter())
            .min_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b)));
        if let Some((next, _)) = next {
            self.cells[index].promote(next);
        }
    }

    /// Removes a window from its cell without forgetting about it.
    fn detach(&mut self, id: WindowId) {
        for cell in self.cells.iter_mut() {
            cell.tree.remove(id);
            cell.focus.retain(|other| *other != id);
            cell.fullscreen.take_if(|f| f.id == id);
        }
    }

    /// Makes a window part of a cell where it can be seen once it has the focus. If it is a
    /// tile, it still needs a place in the tree.
    fn move_to_cell(&mut self, id: WindowId, index: CellId) {
        self.detach(id);
        self.known(id).cell = index;
        self.make_way(id);
    }

    /// Ends the fullscreen of another window that would hide this one. One that floats can
    /// be in front of it instead.
    fn make_way(&mut self, id: WindowId) -> bool {
        let window = &self.windows[&id];
        let is_tile = window.floating.is_none();
        let large = &mut self.cells[window.cell].fullscreen;
        large.take_if(|large| is_tile && large.id != id).is_some()
    }

    /// Whether another window of the same cell is fullscreen and in front of this one. Among
    /// tabs it goes from one to the other, so none of them is behind it.
    fn is_behind_fullscreen(&self, id: WindowId) -> bool {
        let window = &self.windows[&id];
        let place = |id| self.stack.iter().position(|other| *other == id);
        let cell = &self.cells[window.cell];
        cell.fullscreen.is_some_and(|large| match window.floating {
            Some(_) => place(id) < place(large.id),
            None => !cell.tree.tabs(id).contains(&large.id),
        })
    }

    // --- focus -------------------------------------------------------------

    pub fn focused(&self) -> Option<WindowId> {
        self.cells[self.active_cell()].focus.last().copied()
    }

    /// Focuses a window and brings it to the front, even if another one is fullscreen.
    pub fn focus(&mut self, id: WindowId) {
        let first = self.in_charge(id);
        if first != id {
            // It is the one to go back to afterwards.
            self.give_focus(id);
            self.raise(id);
        }
        let id = first;
        self.give_focus(id);
        self.raise(id);
    }

    fn raise(&mut self, id: WindowId) {
        if let Some(index) = self.stack.iter().position(|other| *other == id) {
            self.stack.remove(index);
            self.stack.push(id);
        }
    }

    /// Focuses a window that is pointed at, but leaves it where it is in the stack. That
    /// is not meant if only an edge of it looks out from behind a fullscreen one.
    pub fn hover(&mut self, id: WindowId) {
        if self.windows.contains_key(&id) && !self.is_behind_fullscreen(id) {
            self.give_focus(self.in_charge(id));
        }
    }

    /// Lets the border of a window light up.
    pub fn light_up(&mut self, id: WindowId) {
        if let Some(body) = self.world.body_mut(id) {
            body.light_up();
        }
    }

    /// Which dialogs have to be answered before their windows go on, by those windows.
    pub fn set_dialogs(&mut self, dialogs: BTreeMap<WindowId, WindowId>) {
        self.dialogs = dialogs;
        if let Some(id) = self.focused().filter(|id| self.in_charge(*id) != *id) {
            self.focus(id);
        }
    }

    /// The dialog that has to be answered first, or the window itself.
    fn in_charge(&self, id: WindowId) -> WindowId {
        let is_there = |id: &WindowId, dialog: &WindowId| {
            let (Some(window), Some(dialog)) = (self.windows.get(id), self.windows.get(dialog))
            else {
                return false;
            };
            dialog.closing.is_none() && dialog.cell == window.cell
        };
        let next = |id: &WindowId| {
            let dialog = self.dialogs.get(id).copied();
            dialog.filter(|dialog| is_there(id, dialog))
        };
        // Whatever a program says, this comes to an end.
        let chain = std::iter::successors(Some(id), next).take(self.dialogs.len() + 1);
        chain.last().unwrap_or(id)
    }

    /// If it is a tab behind another one, it is shown now.
    fn give_focus(&mut self, id: WindowId) {
        let Some(window) = self.present(id) else {
            return;
        };
        let (index, covered) = (window.cell, window.covered);
        self.cells[index].promote(id);
        self.active_screen = self.workspaces[index.workspace].screen;
        let was_hidden = self.make_way(id);
        // One in the hand does not know that another tab is shown in its place.
        if covered || was_hidden || self.is_dragging(id) {
            self.arrange();
        }
        if self.is_overview {
            self.look_at(index);
        }
    }

    /// Shows the next tab in the focused slot, or the previous one.
    pub fn focus_tab(&mut self, forward: bool) {
        let Some(id) = self.focused().filter(|id| !self.is_dragging(*id)) else {
            return;
        };
        let tabs = self.cells[self.windows[&id].cell].tree.tabs(id);
        let Some(index) = tabs.iter().position(|other| *other == id) else {
            return;
        };
        let step = if forward { 1 } else { tabs.len() - 1 };
        self.focus(tabs[(index + step) % tabs.len()]);
    }

    /// Focuses the next window on the given side, even if it is in another cell of the
    /// workspace. Says whether there is one.
    pub fn focus_side(&mut self, side: Side) -> bool {
        let next = (self.focused()).and_then(|id| self.neighbor(id, side, |_| true));
        let next = next.or_else(|| self.beyond(side));
        if let Some(id) = next {
            self.look_at(self.windows[&id].cell);
            self.focus(id);
        }
        next.is_some()
    }

    /// The next window in the cells on a side of the one that the user is looking at. That
    /// is the one next to the focused window, or else the one that was used last there.
    fn beyond(&self, side: Side) -> Option<WindowId> {
        let cells = std::iter::successors(Some(self.active_cell()), |cell| cell.beside(side));
        let there = (cells.skip(1)).find(|cell| !self.cells[*cell].focus.is_empty())?;
        let cell = &self.cells[there];
        if let Some(fullscreen) = cell.fullscreen {
            return Some(fullscreen.id);
        }
        let from = self.focused();
        let windows: Vec<_> = (self.windows.iter())
            .filter(|(_, w)| w.cell == there && w.closing.is_none() && !w.covered)
            .map(|(id, _)| *id)
            .chain(from)
            .map(|id| (id, self.windows[&id].slot))
            .collect();
        from.and_then(|from| layout::neighbor(&windows, from, side))
            .or(cell.focus.last().copied())
    }

    /// The window next to `from`, on whatever screen that is, out of those that
    /// can be seen and that `counts` is true for.
    fn neighbor(
        &self,
        from: WindowId,
        side: Side,
        counts: impl Fn(WindowId) -> bool,
    ) -> Option<WindowId> {
        // Whatever a fullscreen window covers cannot be seen. In the overview the other cells
        // can, but one after the other.
        let hidden = |id: WindowId, window: &Window| {
            self.is_behind_fullscreen(id) || self.view(window.cell.workspace) != window.cell
        };
        let windows: Vec<_> = (self.windows.iter())
            .filter(|(id, w)| {
                let seen = w.visible && w.closing.is_none() && !hidden(**id, w);
                **id == from || (seen && counts(**id))
            })
            .map(|(id, window)| (*id, window.slot))
            .collect();
        layout::neighbor(&windows, from, side)
    }

    // --- rearranging -------------------------------------------------------

    /// Moves the focused window: a tab leaves its slot, and other tiles go past their
    /// neighbour or divide it, as [`Tree::shift`] says. At the edge of a screen they go
    /// on to the next one, or to the next cell of the workspace once there is nothing left
    /// to go past. One that floats moves by `step` px. Says whether there is a window to
    /// move.
    pub fn move_side(&mut self, side: Side, step: f64) -> bool {
        // Nobody would see it behind a fullscreen window. Hyprland does not move one either.
        let is_free = |id: &WindowId| !self.is_dragging(*id) && !self.is_fullscreen(*id);
        let Some(id) = self.focused().filter(is_free) else {
            return false;
        };
        let index = self.windows[&id].cell;
        if let Some(rect) = self.windows[&id].floating {
            self.move_floating(id, rect.translated(side.direction() * step), side);
        } else if self.cells[index].tree.tabs(id).len() > 1 {
            let tree = &mut self.cells[index].tree;
            if let Some(place) = tree.remove(id) {
                tree.insert(id, &place.outside(side));
            }
        } else {
            let tiles = self.tiles(index);
            let Some((_, tile)) = tiles.iter().find(|(other, _)| *other == id) else {
                return false;
            };
            let screen = self.workspaces[index.workspace].screen;
            let is_last = layout::neighbor(&tiles, id, side).is_none();
            match self.screen_beside(screen, side).filter(|_| is_last) {
                Some(next) => self.carry_over(id, self.screens[next].workspace, tile.center()),
                None => {
                    let area = self.tiling_area(screen);
                    let before = self.cells[index].tree.clone();
                    (self.cells[index].tree).shift(id, side, area, self.gap);
                    if is_last
                        && self.cells[index].tree == before
                        && let Some(next) = index.beside(side)
                    {
                        // It comes in on the side that is closest to where it was.
                        let way = self.offset(next) - self.offset(index);
                        self.detach(id);
                        self.attach(id, next, Some(tile.center() - way));
                        self.look_at(next);
                    }
                }
            }
        }
        self.focus(id);
        self.arrange();
        true
    }

    /// Has a tile go to the screen that shows a workspace, `from` a point beside it.
    fn carry_over(&mut self, id: WindowId, workspace: usize, from: Vec2) {
        self.detach(id);
        self.attach(id, self.view(workspace), Some(from));
    }

    /// Moves a floating window to `rect`. Once most of it is beyond the edge of the screen it
    /// belongs to what is there: another screen, or else the next cell.
    fn move_floating(&mut self, id: WindowId, rect: Rect, side: Side) {
        let index = self.windows[&id].cell;
        let (area, center) = (self.area_around(index.workspace), rect.center());
        let is_beyond = (center - area.nearest(center)).dot(side.direction()) > 0.0;
        let is_on_screen = self.screens.iter().any(|s| s.area.contains(center));
        let next = index.beside(side).filter(|_| is_beyond && !is_on_screen);
        if let Some(next) = next {
            let way = self.offset(next) - self.offset(index);
            self.move_to_cell(id, next);
            self.float(id, rect.translated(-way));
            self.look_at(next);
            return;
        }
        if let Some(screen) = self.screen_at(center) {
            let before = self.camera_of(id);
            self.move_to_cell(id, self.view(self.screens[screen].workspace));
            self.keep_in_place(id, before);
        }
        self.float(id, rect);
    }

    /// Puts the focused tile and what it shares a split with above each other if they
    /// are side by side, and the other way round.
    pub fn toggle_split(&mut self) {
        // Nobody would see it behind a fullscreen window.
        let Some(id) = self.focused().filter(|id| !self.is_fullscreen(*id)) else {
            return;
        };
        self.cells[self.windows[&id].cell].tree.turn(id);
        self.arrange();
    }

    /// Makes the focused tile a tab in the slot on the given side. Says whether there is
    /// one.
    pub fn join_side(&mut self, side: Side) -> bool {
        let is_tile = |id: WindowId| self.windows[&id].floating.is_none() && !self.is_dragging(id);
        let Some(id) = self.focused().filter(|id| is_tile(*id)) else {
            return false;
        };
        let Some(other) = self.neighbor(id, side, is_tile) else {
            return false;
        };
        let index = self.windows[&other].cell;
        let Some(place) = self.cells[index].tree.place_among(other) else {
            return false;
        };
        let before = self.camera_of(id);
        self.detach(id);
        self.cells[index].tree.insert(id, &place);
        self.known(id).cell = index;
        self.keep_in_place(id, before);
        self.focus(id);
        self.arrange();
        true
    }

    fn screen_beside(&self, screen: usize, side: Side) -> Option<usize> {
        let areas: Vec<_> = self.screens.iter().map(|s| s.area).enumerate().collect();
        layout::neighbor(&areas, screen, side)
    }

    /// Makes a tile of a window that floats, and the other way round. It floats again where
    /// it did the last time.
    pub fn toggle_floating(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let index = window.cell;
        let Some(area) = (self.area_of(index.workspace)).filter(|_| !self.is_dragging(id)) else {
            return;
        };
        let pointer = self.pointer_in_cell();
        let place = self.place_to_float(id);
        let corner = self.area_around(index.workspace).min();
        let mut floated = window.floated;
        self.cells[index].fullscreen = None;
        let tree = &mut self.cells[index].tree;
        let floating = match window.floating {
            Some(rect) => {
                let point = pointer.unwrap_or(rect.center());
                let place = tree.place_at(point, area, self.gap, None);
                tree.insert(id, &place);
                floated = Some(rect.translated(-corner));
                None
            }
            None => {
                tree.remove(id);
                place
            }
        };
        let window = self.known(id);
        (window.floating, window.floated) = (floating, floated);
        window.from_scratchpad &= floating.is_some();
        window.sticky &= floating.is_some();
        self.focus(id);
        self.arrange();
    }

    /// Where a tile goes when it is to float: where it did the last time, or else around the
    /// middle of its slot. Nothing if every screen is off.
    fn place_to_float(&self, id: WindowId) -> Option<Rect> {
        let window = self.windows.get(&id)?;
        let (index, workspace) = (window.cell, window.cell.workspace);
        let (area, screen) = (self.area_of(workspace)?, self.workspaces[workspace].screen);
        let (corner, usable) = (self.screens[screen].area.min(), self.screens[screen].usable);
        let fit = |size: Vec2, max: Vec2| vec2(size.x.min(max.x), size.y.min(max.y));
        Some(match window.floated {
            Some(last) => {
                let size = fit(last.size(), usable.size());
                Rect::from_min_size(corner + last.min(), size).moved_inside(usable)
            }
            None => {
                let slot = window.slot.translated(-self.offset(index));
                let size = fit(slot.size(), area.size() * 0.7);
                Rect::from_center_size(slot.center(), size).round()
            }
        })
    }

    /// Called when a floating client picks a new size for itself.
    pub fn resize_floating(&mut self, id: WindowId, size: Vec2) {
        if let Some(rect) = self.windows.get(&id).and_then(|window| window.floating)
            && rect.size() != size
        {
            self.float(id, Rect::from_min_size(rect.min(), size));
            self.arrange();
        }
    }

    /// Gives a floating window its place on the screen it is on, or the closest one where
    /// enough of it can be seen to take hold of it. Says which one that is.
    fn float(&mut self, id: WindowId, rect: Rect) -> Rect {
        let screen = self.screen_of(id).and_then(|index| self.screens.get(index));
        let rect = screen.map_or(rect, |screen| reachable(rect, screen.usable));
        self.known(id).floating = Some(rect);
        rect
    }

    /// What the user wants, which is also what happens.
    pub fn set_fullscreen(&mut self, id: WindowId, kind: Option<FullscreenKind>) {
        let by_program = self.fullscreen(id).is_some_and(|now| now.by_program);
        let next = kind.map(|kind| Fullscreen {
            id,
            kind,
            by_user: true,
            by_program,
        });
        self.change_fullscreen(id, next);
    }

    /// What the program asks for. It cannot take away the room that the user has
    /// given it.
    pub fn request_fullscreen(&mut self, id: WindowId, kind: Option<FullscreenKind>) {
        let now = self.fullscreen(id);
        let next = match kind {
            Some(kind) => Some(Fullscreen {
                id,
                kind: match now {
                    Some(now) if now.kind == FullscreenKind::Real => now.kind,
                    _ => kind,
                },
                by_user: now.is_some_and(|now| now.by_user),
                by_program: true,
            }),
            None => now
                .filter(|now| now.by_user && now.kind == FullscreenKind::Pseudo)
                .map(|now| Fullscreen {
                    by_program: false,
                    ..now
                }),
        };
        self.change_fullscreen(id, next);
    }

    fn change_fullscreen(&mut self, id: WindowId, next: Option<Fullscreen>) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        if self.fullscreen(id) == next {
            return;
        }
        let cell = &mut self.cells[window.cell];
        cell.fullscreen = next;
        if next.is_some() {
            // Nobody could see any more what else has the focus. Floating windows go below
            // it, until somebody wants to see them.
            cell.promote(id);
            self.raise(id);
        }
        self.arrange();
    }

    // --- workspaces --------------------------------------------------------

    pub fn workspace(&self, index: usize) -> Summary {
        Summary {
            screen: self.workspaces[index].screen,
            is_shown: self.is_shown(index),
            is_empty: CellId::of(index).all(|cell| self.cells[cell].focus.is_empty()),
        }
    }

    /// Shows a workspace. One that is already on another screen is focused there rather than
    /// pulled over, and one that belongs to a screen is shown on that. Says whether the user
    /// is on another screen now.
    pub fn switch_to(&mut self, index: usize) -> bool {
        self.go_to(index, self.active_screen)
    }

    /// The same, but on the screen where the workspace is or was last.
    pub fn show_workspace(&mut self, index: usize) -> bool {
        self.go_to(index, self.workspaces[index].screen)
    }

    /// The next workspace of this screen that has a window, or the previous one. After the
    /// last one comes the first.
    pub fn workspace_beside(&self, back: bool) -> Option<usize> {
        let here = self.active_workspace();
        (1..WORKSPACES)
            .map(|steps| if back { WORKSPACES - steps } else { steps })
            .map(|steps| (here + steps) % WORKSPACES)
            .find(|index| self.is_used_here(*index))
    }

    /// Whether a workspace of this screen has a window.
    fn is_used_here(&self, index: usize) -> bool {
        let workspace = self.workspace(index);
        workspace.screen == self.active_screen && !workspace.is_empty
    }

    /// The workspace the user was on before this one.
    pub fn last_workspace(&self) -> Option<usize> {
        self.last_workspace
    }

    fn go_to(&mut self, index: usize, screen: usize) -> bool {
        let last = self.active_workspace();
        let screen = self.own_screen(index).unwrap_or(screen);
        let before = std::mem::replace(&mut self.active_screen, screen);
        match self.screens.iter().position(|s| s.workspace == index) {
            Some(screen) => self.active_screen = screen,
            None => self.bring(index),
        }
        if self.active_workspace() != last {
            self.last_workspace = Some(last);
        }
        self.active_screen != before
    }

    /// Shows a workspace that is on no screen on the one the user is using.
    fn bring(&mut self, index: usize) {
        let Some(last) = self.screens.get(self.active_screen) else {
            return;
        };
        let last = last.workspace;
        // Fingers that still pull at it have to let go.
        self.stop_slide(0.0);
        self.look_at(self.view(last));
        // What was only passing by leaves as well.
        for id in self.windows.keys().copied().collect::<Vec<_>>() {
            let window = &self.windows[&id];
            if window.cell.workspace == last && !window.covered && self.is_in_sight(window.cell) {
                self.known(id).visible = true;
            }
        }
        self.look_at(self.view(index));
        self.screens[self.active_screen].workspace = index;
        let from = self.area_around(index);
        self.workspaces[index].screen = self.active_screen;
        self.take_over_floating(index, from);
        self.arrange();
    }

    /// Takes the workspace the user is on to the screen on a side, and the user with it.
    /// Says whether there is one.
    pub fn move_workspace(&mut self, side: Side) -> bool {
        let from = self.active_screen;
        let to = match self.screens.is_empty() {
            true => None,
            false => self.screen_beside(from, side),
        };
        let index = self.active_workspace();
        let Some((to, next)) = to.zip(self.next_on(from)) else {
            return false;
        };
        self.bring(next);
        self.active_screen = to;
        self.bring(index);
        // Whoever puts it somewhere wants it there, and not where it came from once.
        self.workspaces[index].home = None;
        true
    }

    /// What a screen shows once its workspace is gone: what was there before, or else
    /// something that is in use, or else an empty one.
    fn next_on(&self, screen: usize) -> Option<usize> {
        let rank = |index: &usize| {
            let workspace = self.workspace(*index);
            match workspace.screen == screen && !workspace.is_empty {
                true if self.last_workspace == Some(*index) => 0,
                true => 1,
                false => 2,
            }
        };
        let is_free = |index: &usize| {
            let workspace = self.workspace(*index);
            !workspace.is_shown
                && (workspace.is_empty || workspace.screen == screen)
                && self.is_free_for(*index, screen)
        };
        (0..WORKSPACES).filter(is_free).min_by_key(rank)
    }

    /// Focuses a window wherever it is, going to another cell or workspace if need be.
    /// Says whether the user is on another screen now.
    pub fn show(&mut self, id: WindowId) -> bool {
        let Some(window) = self.windows.get(&id) else {
            return false;
        };
        let cell = window.cell;
        if cell.workspace == SCRATCHPAD {
            match window.has_own_key {
                true => self.toggle_own(id),
                false => self.fetch(),
            }
            self.focus(id);
            return false;
        }
        self.look_at(cell);
        let is_elsewhere = self.show_workspace(cell.workspace);
        self.focus(id);
        is_elsewhere
    }

    /// Sends the focused window to another workspace, to the cell that one shows, without
    /// following it.
    pub fn send_to(&mut self, index: usize) {
        let Some(id) = self.focused().filter(|id| self.can_go(*id, index)) else {
            return;
        };
        // From now on it belongs there, and neither stays in view nor comes when it is called.
        let window = self.known(id);
        (window.from_scratchpad, window.sticky) = (false, false);
        self.send(id, index);
    }

    /// Takes a window to what another screen shows, because its program wants it there. It is
    /// still as sticky and as large as before. Whoever uses it comes along. Says whether the
    /// user is on another screen now.
    pub fn move_to_screen(&mut self, id: WindowId, screen: usize) -> bool {
        let is_there = self.screen_of(id) == Some(screen) || self.is_stowed(id);
        let to = self.screens.get(screen).map(|screen| screen.workspace);
        let Some(to) = to.filter(|to| !is_there && self.can_go(id, *to)) else {
            return false;
        };
        let was_focused = self.focused() == Some(id);
        let fullscreen = self.fullscreen(id);
        self.send(id, to);
        self.change_fullscreen(id, fullscreen);
        was_focused && self.show(id)
    }

    /// The window that would lose the focus if another one came to a screen by itself.
    /// Nobody expects that while they type.
    pub fn interrupted_by(&self, id: WindowId, screen: usize) -> Option<WindowId> {
        let is_new = self.active_screen == screen && self.screen_of(id) != Some(screen);
        self.focused().filter(|focused| is_new && *focused != id)
    }

    /// While every screen is off there is no other place for a window.
    fn can_go(&self, id: WindowId, index: usize) -> bool {
        let is_elsewhere = (self.windows.get(&id)).is_some_and(|w| w.cell.workspace != index);
        is_elsewhere && !self.is_dragging(id) && !self.screens.is_empty()
    }

    fn send(&mut self, id: WindowId, index: usize) {
        let was_focused = self.focused() == Some(id);
        let floating = self.windows[&id].floating.filter(|_| was_focused);
        self.leave(id);
        let to = self.workspace(index);
        if to.is_empty && !to.is_shown {
            // As in Hyprland, where it only comes into being now. So it is on this screen,
            // unless it belongs to another one.
            let own = self.own_screen(index);
            self.workspaces[index].screen = own.unwrap_or(self.active_screen);
        }
        self.attach(id, self.view(index), None);
        self.arrange();
        // The next one is what was behind it.
        if let Some(next) = floating.and_then(|rect| self.window_at(rect.center())) {
            self.hover(next);
        }
    }

    /// Puts a detached window into another cell. A tile that comes `from` the next screen or
    /// cell divides what is closest to it there.
    fn attach(&mut self, id: WindowId, index: CellId, from: Option<Vec2>) {
        let before = self.camera_of(id);
        let to = self.workspaces[index.workspace].screen;
        let Some(screen) = self.screens.get(to) else {
            return;
        };
        let area = self.tiling_area(to);
        let place = match from {
            Some(point) => (self.cells[index].tree).place_at(point, area, self.gap, None),
            None => self.place_for_new(index, area),
        };
        let old_area = self.area_around(self.windows[&id].cell.workspace);
        let window = self.windows.get_mut(&id).expect("the window exists");
        window.cell = index;
        let cell = &mut self.cells[index];
        if window.is_floating() {
            window.take_over(screen, old_area);
        } else {
            cell.tree.insert(id, &place);
        }
        self.make_way(id);
        self.cells[index].promote(id);
        self.raise(id);
        self.keep_in_place(id, before);
    }

    // --- putting it all in place -------------------------------------------

    /// Works out the slot of every window and sends the bodies there.
    fn arrange(&mut self) {
        self.take_along();
        for cell in CellId::all() {
            self.arrange_cell(cell);
        }
        if self.previewed().is_none() {
            self.world.remove(LANDING_SPOT);
        }
    }

    fn arrange_cell(&mut self, index: CellId) {
        let Some(area) = self.area_of(index.workspace) else {
            return;
        };
        let cell = &self.cells[index];
        let screen = &self.screens[self.workspaces[index.workspace].screen];
        let visible = self.is_in_reach(index);
        let shift = self.offset(index);

        let mut tree = cell.tree.clone();
        if let Some(target) = self.previewed().filter(|target| target.cell == index) {
            tree.insert(LANDING_SPOT, &target.place);
        }
        let tiles: Vec<_> = (tree.arrange(area, self.gap).into_iter())
            .map(|(ids, slot)| (ids, cell.shown(ids), slot))
            .collect();
        let floating: Vec<_> = (self.windows.iter())
            .filter(|(_, w)| w.cell == index && w.closing.is_none())
            .filter_map(|(id, window)| Some((*id, window.floating?)))
            .collect();
        let large = (cell.fullscreen).map(|fullscreen| match fullscreen.kind {
            FullscreenKind::Pseudo => (fullscreen.id, area),
            FullscreenKind::Real => (fullscreen.id, screen.area),
        });
        let settle = |id: WindowId, slot: Rect| {
            let large = large.filter(|(large, _)| *large == id);
            large.map_or(slot, |(_, slot)| slot).translated(shift)
        };

        for (ids, shown, slot) in tiles {
            if visible {
                self.change_tabs(ids, shown);
            }
            for id in ids {
                let covered = ![shown, LANDING_SPOT].contains(id);
                let tabs = if ids.len() > 1 { ids } else { &[] };
                self.place(*id, settle(*id, slot), tabs, covered, visible);
            }
        }
        for (id, slot) in floating {
            self.place(id, settle(id, slot), &[], false, visible);
        }
    }

    /// Prepares for showing another window of a slot that is on screen.
    fn change_tabs(&mut self, tabs: &[WindowId], shown: WindowId) {
        let is_shown =
            |id: &&WindowId| **id != shown && self.windows.get(id).is_some_and(|w| w.visible);
        let Some(last) = tabs.iter().find(is_shown).copied() else {
            return;
        };
        let was_there = self.windows[&last].tabs.contains(&shown);
        if !was_there {
            // It is on its way, so the last one stays in sight for now.
            self.known(shown).arriving = true;
        } else if self.world.body(last).is_some_and(|body| !body.is_held()) {
            // Only what is on it changes, the sheet stays the same.
            self.world.take_over(last, shown);
        }
    }

    fn place(&mut self, id: WindowId, slot: Rect, tabs: &[WindowId], covered: bool, visible: bool) {
        let is_held = self.is_dragging(id);
        let body = self.world.body(id);
        let (is_new, is_gliding) = (body.is_none(), body.is_some_and(Body::is_gliding));
        let visible = visible && !covered;
        let is_passing =
            !covered && (self.windows.get(&id)).is_some_and(|window| self.is_in_sight(window.cell));
        let mut leaves = false;
        // There is none for the landing spot.
        if let Some(window) = self.windows.get_mut(&id) {
            window.tabs = tabs.to_vec();
            if is_held {
                return;
            }
            window.covered = covered;
            window.arriving &= visible;
            let was_visible = std::mem::replace(&mut window.visible, visible);
            leaves = !visible && !covered && (was_visible || window.leaving);
            if leaves && window.leaving {
                // It goes on to where it was going, even if it belongs on the other side
                // by now. Nobody would understand why it turns around or disappears.
                window.slot = slot;
                return;
            }
            window.leaving = leaves;
            let old = std::mem::replace(&mut window.slot, slot);
            // A thrown window flies on until it is given another place.
            let is_as_before =
                (old.min() - slot.min()).length() < 1e-6 && old.size() == slot.size();
            if visible && is_as_before && is_gliding {
                return;
            }
            if is_new && !visible {
                window.opening = None;
            }
        }
        let Some(body) = self.world.body_mut(id) else {
            let mut body = Body::new(slot, POP_SCALE);
            if !visible {
                body.tangible = false;
                body.teleport(slot);
            }
            self.world.insert(id, body);
            return;
        };
        body.tangible = visible && id != LANDING_SPOT;
        if self.resize.is_some() && visible {
            body.follow(slot);
        } else if visible || leaves || is_passing || id == LANDING_SPOT {
            body.send_to(slot);
        } else {
            // Nobody sees it move, so it must not fly across the screen.
            body.teleport(slot);
        }
    }

    /// What has left the screen waits next to it from then on, on the side it belongs to.
    fn put_away(&mut self) {
        let leaving = |(id, window): (&WindowId, &Window)| window.leaving.then_some(*id);
        let leaving: Vec<_> = self.windows.iter().filter_map(leaving).collect();
        for id in leaving {
            let window = &self.windows[&id];
            let around = self.in_view(window.cell.workspace);
            let slot = window.slot;
            let Some(body) = self.world.body_mut(id) else {
                continue;
            };
            // It may have gone to where that was before its monitor was unplugged.
            if !body.upright_rect().overlaps(around) || !body.is_awake() {
                body.teleport(slot);
            }
            let is_out = !body.is_awake();
            self.known(id).leaving = !is_out;
        }
    }

    /// Where the contents of a window are at the moment, which is what its menus go by.
    pub fn contents_now(&self, id: WindowId) -> Option<Vec2> {
        let frame = self.contents(id)?.min() - self.windows.get(&id)?.slot.min();
        let corner = self.world.body(id)?.upright_rect().min() + frame;
        Some(self.camera_of(id).show(corner))
    }

    /// Windows that fly freely, and where they are.
    fn gliding(&self) -> Vec<(WindowId, Rect)> {
        let body = |id: &WindowId| self.world.body(*id).filter(|body| body.is_gliding());
        (self.windows.keys())
            .filter_map(|id| Some((*id, body(id)?.upright_rect())))
            .collect()
    }

    /// Advances everything by `dt` seconds.
    pub fn tick(&mut self, dt: f64, now: f64) -> Outcome {
        self.retarget(now);
        self.look_on(dt);

        let in_the_air: Vec<_> = (self.windows.keys().copied())
            .filter(|id| self.is_airborne(*id))
            .collect();
        let mut impacts = Vec::new();
        for (id, event) in self.world.advance(dt) {
            let Some(offset) = self.windows.get(&id).map(|w| self.offset(w.cell)) else {
                continue;
            };
            let window = self.known(id);
            match event {
                Event::Impact(impact) | Event::Bounce(impact) if window.visible => {
                    let slot = impact.slot.translated(-offset);
                    impacts.push(Impact { slot, ..impact });
                }
                Event::Impact(_) | Event::Bounce(_) => {}
                Event::CameToRest(rect) => {
                    window.floating = Some(rect.translated(-offset));
                    window.slot = rect;
                }
            }
        }
        // A gliding window can be caught wherever it currently is.
        for (id, rect) in self.gliding() {
            let offset = self.offset(self.windows[&id].cell);
            let window = self.known(id);
            window.slot = rect;
            window.floating = Some(rect.translated(-offset));
        }
        let mut closed = Vec::new();
        for (id, window) in &mut self.windows {
            if grow_older(&mut window.opening, &mut window.closing, dt) {
                closed.push(*id);
            }
            let landed = |body: &Body| {
                body.covers_slot() || in_the_air.contains(id) && body.lift() <= AIRBORNE
            };
            window.arriving &= !self.world.body(*id).is_none_or(landed);
        }

        self.put_away();
        for id in &closed {
            self.windows.remove(id);
            self.stack.retain(|other| other != id);
            self.world.remove(*id);
        }
        Outcome { closed, impacts }
    }
}

/// Moves a window so far that enough of it stays on screen to grab it again.
fn reachable(rect: Rect, screen: Rect) -> Rect {
    let keep = vec2(REACHABLE.min(rect.w), REACHABLE.min(rect.h));
    let min = screen.min() - rect.size() + keep;
    let max = screen.max() - keep;
    Rect::from_min_size(
        vec2(
            rect.x.clamp(min.x, max.x.max(min.x)),
            rect.y.clamp(min.y, max.y.max(min.y)),
        ),
        rect.size(),
    )
}

/// Recent cursor positions, to know how fast it was moving when a button was
/// released. Single events are too noisy for that.
#[derive(Debug, Default)]
struct Trail(VecDeque<(f64, Vec2)>);

impl Trail {
    /// How far back to look, in seconds.
    const WINDOW: f64 = 0.08;
    /// A cursor that has not moved for this long is not moving.
    const PAUSE: f64 = 0.05;

    fn push(&mut self, now: f64, point: Vec2) {
        self.0.push_back((now, point));
        while self.0.front().is_some_and(|(t, _)| now - t > Self::WINDOW) {
            self.0.pop_front();
        }
    }

    fn velocity(&self, now: f64) -> Vec2 {
        match (self.0.front(), self.0.back()) {
            (Some((t0, p0)), Some((t1, p1))) if now - t1 < Self::PAUSE && t1 - t0 > 0.008 => {
                (*p1 - *p0) / (t1 - t0)
            }
            _ => Vec2::ZERO,
        }
    }
}
