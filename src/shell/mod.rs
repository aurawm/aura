//! Window management: which windows exist, on which workspace and screen, where
//! each one belongs, and which has focus.
//!
//! The shell decides and the simulation moves. Whenever something changes, the
//! shell works out the slot of every window and tells its body to go there;
//! nothing here animates anything. There is no Wayland in here either: windows
//! are just ids, so all of it can be tested without a compositor running.

use std::cmp::Ordering;
use std::collections::{BTreeMap, VecDeque};

use crate::config::{Config, FullscreenKind, WORKSPACES};
use crate::geom::{Rect, Vec2, vec2};
use crate::layout::{self, Place, Side, Tabs, Tree};
use crate::physics::surface::Nodes;
use crate::physics::{Body, Event, Impact, World};

mod drag;
mod resize;
#[cfg(test)]
mod tests;

use drag::Drag;
use resize::Resize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(u32);

/// The outline that marks where a carried window will land. It is a body like
/// any window, so it moves like one.
pub const LANDING_SPOT: WindowId = WindowId(0);

/// Space between neighbouring workspaces, in px.
const WORKSPACE_GAP: f64 = 80.0;
/// Size a window opens from and closes to, relative to its slot.
const POP_SCALE: f64 = 0.82;
/// How long a new window takes to appear, and a closed one to disappear, in seconds.
const OPENING_TIME: f64 = 0.12;
const CLOSING_TIME: f64 = 0.16;
/// A window that is lifted higher than this is in the air. By the second one, there is all
/// to see of the tab behind it.
const AIRBORNE: f64 = 0.02;
const IN_SIGHT: f64 = 0.2;
/// Step of the move and resize key bindings, in px.
const KEY_STEP: f64 = 48.0;
/// Part of a floating window that has to stay on screen, in px.
const REACHABLE: f64 = 48.0;

/// How a window that is not a tile opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Floating {
    /// Border included.
    pub size: Vec2,
    /// How much of the space it leaves is to the left of it and above it, from 0
    /// to 1.
    pub position: Vec2,
}

#[derive(Debug)]
pub struct Window {
    workspace: usize,
    /// Outer rectangle, border included. `None` while tiled.
    floating: Option<Rect>,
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
    /// Where the window belongs on screen, border included. Input goes by this
    /// and not by the current position of the body.
    pub fn slot(&self) -> Rect {
        self.slot
    }

    pub fn workspace(&self) -> usize {
        self.workspace
    }

    pub fn is_floating(&self) -> bool {
        self.floating.is_some()
    }

    /// Whether the window is on a workspace that is on screen, and not a tab
    /// behind another one.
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

/// Opacity of something that was opened or closed so many seconds ago. It starts and ends
/// gently, because the eye is quick to notice when something stops changing.
pub fn presence(opening: Option<f64>, closing: Option<f64>) -> f64 {
    let gentle = |t: f64| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let shown = opening.map_or(1.0, |age| gentle(age / OPENING_TIME));
    shown * closing.map_or(1.0, |age| gentle(1.0 - age / CLOSING_TIME))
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

#[derive(Debug, Default)]
struct Workspace {
    tree: Tree<WindowId>,
    /// Least to most recently focused.
    focus: Vec<WindowId>,
    fullscreen: Option<Fullscreen>,
    /// The screen it is on, or was on last.
    screen: usize,
    /// The screen it had to leave, for when that one comes back.
    home: Option<Home>,
}

/// The window that covers the others of its workspace.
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

impl Workspace {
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
            *fullscreen = Fullscreen {
                id,
                kind: fullscreen.kind,
                by_user: true,
                by_program: false,
            };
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
pub struct Overview {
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
    workspaces: Vec<Workspace>,
    screens: Vec<Screen>,
    active_screen: usize,
    /// Where the pointer is, once somebody has moved it.
    pointer: Option<Vec2>,
    /// What the last screen covered, for as long as there is none.
    dark: Rect,
    world: World<WindowId>,
    drag: Option<Drag>,
    resize: Option<Resize>,
    gap: f64,
    margin: f64,
    border: f64,
    tab_height: f64,
    drop_preview: bool,
    last_id: u32,
}

impl Shell {
    pub fn new(config: &Config) -> Self {
        Self {
            windows: BTreeMap::new(),
            stack: Vec::new(),
            workspaces: (0..WORKSPACES).map(|_| Workspace::default()).collect(),
            screens: Vec::new(),
            active_screen: 0,
            pointer: None,
            dark: Rect::new(0.0, 0.0, 1280.0, 720.0),
            world: World::new(config.physics.clone()),
            drag: None,
            resize: None,
            gap: config.layout.gap.into(),
            margin: config.layout.margin.into(),
            border: config.theme.border_width.into(),
            tab_height: config.theme.tab_height.into(),
            drop_preview: config.layout.drop_preview,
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
        self.arrange();
    }

    // --- what is on screen -------------------------------------------------

    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.windows.get(&id)
    }

    pub fn body(&self, id: WindowId) -> Option<&Body> {
        self.world.body(id)
    }

    /// The shape in which a window can be seen right now.
    pub fn seen(&self, id: WindowId) -> Option<Nodes> {
        self.world.seen(id)
    }

    pub fn is_animating(&self) -> bool {
        self.world.is_awake()
            || self.drag.is_some()
            || (self.windows.values()).any(|w| w.opening.is_some() || w.closing.is_some())
    }

    /// Whether a hand can take hold of a window. A program that asks for it may be late,
    /// and nobody would know what became of a window that has left the screen.
    fn is_at_hand(&self, id: WindowId) -> bool {
        (self.windows.get(&id))
            .is_some_and(|w| w.closing.is_none() && self.workspace(w.workspace).is_shown)
    }

    /// Whether there is one window that moves, and only one.
    pub fn is_one_moving(&self) -> bool {
        let bodies = self.windows.keys().filter_map(|id| self.world.body(*id));
        bodies.filter(|body| body.is_awake()).count() == 1
    }

    fn fullscreen(&self, id: WindowId) -> Option<Fullscreen> {
        let window = self.windows.get(&id)?;
        let fullscreen = self.workspaces[window.workspace].fullscreen;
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

    /// The window that covers a whole screen, if any.
    pub fn covering(&self, screen: usize) -> Option<WindowId> {
        let fullscreen = self.workspaces[self.screens.get(screen)?.workspace].fullscreen?;
        (fullscreen.kind == FullscreenKind::Real).then_some(fullscreen.id)
    }

    /// The screen whose workspace a window is on.
    pub fn screen_of(&self, id: WindowId) -> Option<usize> {
        let window = self.windows.get(&id)?;
        Some(self.workspaces[window.workspace].screen)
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
        let focus = &self.workspaces[window.workspace].focus;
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
                let t = ((body.lift() - AIRBORNE) / (IN_SIGHT - AIRBORNE)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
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

    /// The window whose tab is at `point`.
    pub fn tab_at(&self, point: Vec2) -> Option<WindowId> {
        let id = self.window_at(point)?;
        let window = &self.windows[&id];
        let height = self.tab_height(id);
        let is_above = point.y < window.slot.y + self.border + height;
        if height == 0.0 || !is_above || self.covers_screen(id) {
            return None;
        }
        let index = layout::tab_index(window.slot, window.tabs.len(), point.x);
        Some(window.tabs[index]).filter(|id| *id != LANDING_SPOT)
    }

    /// The topmost window at `point`, going by where windows belong.
    pub fn window_at(&self, point: Vec2) -> Option<WindowId> {
        let screen = self.screen_at(point)?;
        self.stacking().into_iter().find(|id| {
            let window = &self.windows[id];
            window.visible
                && window.closing.is_none()
                && window.slot.contains(point)
                && self.workspaces[window.workspace].screen == screen
        })
    }

    // --- screens -----------------------------------------------------------

    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }

    /// A screen that was here before gets its workspaces back, except for those
    /// that are shown somewhere else by now.
    pub fn add_screen(&mut self, name: String, area: Rect) {
        let taken = |ws: usize| self.screens.iter().any(|s| s.workspace == ws);
        let Some(mut workspace) = (0..WORKSPACES).find(|ws| !taken(*ws)) else {
            return;
        };
        let mut arriving = Vec::new();
        for index in (0..WORKSPACES).filter(|index| !taken(*index)) {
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
        self.arrange();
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
        for workspace in 0..WORKSPACES {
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
        let gone = self.screens.remove(removed);
        self.dark = gone.area;
        self.active_screen = match self.active_screen.cmp(&removed) {
            Ordering::Less => self.active_screen,
            Ordering::Equal => 0,
            Ordering::Greater => self.active_screen - 1,
        };
        for index in 0..WORKSPACES {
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
        for window in self.windows.values_mut().filter(|w| w.workspace == index) {
            window.take_over(screen, from);
        }
    }

    /// The middle of the focused window, or of the screen if there is none. That is where
    /// the cursor goes when something else than the mouse picks a window.
    pub fn middle(&self) -> Option<Vec2> {
        let screen = self.screens.get(self.active_screen)?;
        let contents = self.focused().and_then(|id| self.contents(id));
        Some(screen.closest(contents.unwrap_or(screen.area).center()))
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

    /// Slots of a workspace while it is on screen, by the window shown there.
    fn tiles(&self, workspace: usize) -> Vec<(WindowId, Rect)> {
        let workspace = &self.workspaces[workspace];
        if self.screens.get(workspace.screen).is_none() {
            return Vec::new();
        }
        let area = self.tiling_area(workspace.screen);
        let slots = workspace.tree.arrange(area, self.gap).into_iter();
        slots
            .map(|(ids, slot)| (workspace.shown(ids), slot))
            .collect()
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

    /// Where those of a new window will belong, so that the client can draw at the right
    /// size before it is shown. Only a floating window that is not fullscreen may choose
    /// for itself, and gets none.
    pub fn contents_for_new(
        &self,
        workspace: usize,
        floats: bool,
        fullscreen: Option<FullscreenKind>,
    ) -> Option<Rect> {
        let index = self.workspaces[workspace].screen;
        let screen = self.screens.get(index)?;
        let tile = (!floats).then(|| self.slot_for_new(workspace)).flatten();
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

    /// Where a new tile goes on a workspace whose tiles share `area`: next to the one
    /// the user works in, or to the pointer if that is somewhere else.
    fn place_for_new(&self, index: usize, area: Rect) -> Place<WindowId> {
        let workspace = &self.workspaces[index];
        let focused = workspace.focus.last().copied();
        let beside = focused
            .filter(|id| index == self.active_workspace() && self.windows[id].floating.is_none());
        let point = self.pointer.unwrap_or(area.max());
        (workspace.tree).place_for_new(beside, point, area, self.gap)
    }

    /// The slot a new tile will get on a workspace, and whether it will be a tab
    /// there.
    fn slot_for_new(&self, index: usize) -> Option<(Rect, bool)> {
        let workspace = &self.workspaces[index];
        self.screens.get(workspace.screen)?;
        let area = self.tiling_area(workspace.screen);
        let mut tree = workspace.tree.clone();
        tree.insert(LANDING_SPOT, &self.place_for_new(index, area));
        tree.arrange(area, self.gap)
            .into_iter()
            .find(|(ids, _)| ids.contains(&LANDING_SPOT))
            .map(|(ids, slot)| (slot, ids.len() > 1))
    }

    /// Adds a window to a workspace, as the focused one there. The user stays
    /// where they are.
    pub fn open(&mut self, index: usize, floating: Option<Floating>) -> WindowId {
        self.last_id += 1;
        let id = WindowId(self.last_id);
        let screen = self.workspaces[index].screen;
        let usable = self.screens.get(screen).map_or(self.dark, |s| s.usable);
        let area = usable.inset(self.margin);
        let floating = floating.map(|Floating { size, position }| {
            let free = area.size() - size;
            let corner = area.min() + vec2(free.x * position.x, free.y * position.y);
            Rect::from_min_size(corner, size)
                .round()
                .moved_inside(usable)
        });
        let place = (floating.is_none()).then(|| self.place_for_new(index, area));
        let workspace = &mut self.workspaces[index];
        if let Some(place) = place {
            workspace.tree.insert(id, &place);
        }
        workspace.fullscreen = None;
        workspace.promote(id);
        self.windows.insert(
            id,
            Window {
                workspace: index,
                floating,
                before: None,
                slot: floating.unwrap_or(usable),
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
        self.arrange();
        id
    }

    /// Takes a window off the workspace. It stays in the simulation until its
    /// closing animation is over, which [`Shell::tick`] reports.
    pub fn close(&mut self, id: WindowId) {
        if self.drag.as_ref().is_some_and(|drag| drag.id == id) {
            self.drag = None;
            self.world.remove(LANDING_SPOT);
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

    /// Removes a window from its workspace for good. If it is the focused tile, what
    /// takes its place gets the focus as in Hyprland, and not the last one that had it:
    /// that is where the cursor is.
    fn leave(&mut self, id: WindowId) {
        let Some(index) = self.windows.get(&id).map(|window| window.workspace) else {
            return;
        };
        let is_focused = self.workspaces[index].focus.last() == Some(&id);
        let tiles = self.tiles(index);
        let tile = tiles.iter().find(|(shown, _)| *shown == id);
        self.detach(id);
        let middle = tile.filter(|_| is_focused).map(|(_, slot)| slot.center());
        // Nobody sees what is behind a fullscreen window.
        let Some(middle) = middle.filter(|_| self.workspaces[index].fullscreen.is_none()) else {
            return;
        };
        let distance = |slot: Rect| slot.distance_sq(middle);
        let next = (self.tiles(index).into_iter())
            .min_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b)));
        if let Some((next, _)) = next {
            self.workspaces[index].promote(next);
        }
    }

    /// Removes a window from its workspace without forgetting about it.
    fn detach(&mut self, id: WindowId) {
        for workspace in &mut self.workspaces {
            workspace.tree.remove(id);
            workspace.focus.retain(|other| *other != id);
            workspace.fullscreen.take_if(|f| f.id == id);
        }
    }

    /// Makes a window part of a workspace where it can be seen. If it is a tile, it
    /// still needs a place in the tree.
    fn move_to_workspace(&mut self, id: WindowId, index: usize) {
        self.detach(id);
        self.workspaces[index].fullscreen = None;
        self.windows.get_mut(&id).expect("caller checked").workspace = index;
    }

    // --- focus -------------------------------------------------------------

    pub fn focused(&self) -> Option<WindowId> {
        self.workspaces[self.active_workspace()]
            .focus
            .last()
            .copied()
    }

    /// Focuses a window and brings it to the front.
    pub fn focus(&mut self, id: WindowId) {
        self.hover(id);
        self.raise(id);
    }

    fn raise(&mut self, id: WindowId) {
        if let Some(index) = self.stack.iter().position(|other| *other == id) {
            self.stack.remove(index);
            self.stack.push(id);
        }
    }

    /// Focuses a window but leaves it where it is in the stack. If it is a tab
    /// behind another one, it is shown now.
    pub fn hover(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id).filter(|w| w.closing.is_none()) else {
            return;
        };
        let workspace = &mut self.workspaces[window.workspace];
        workspace.promote(id);
        self.active_screen = workspace.screen;
        // One in the hand does not know that another tab is shown in its place.
        if window.covered || self.is_dragging(id) {
            self.arrange();
        }
    }

    /// Shows the next tab in the focused slot, or the previous one.
    pub fn focus_tab(&mut self, forward: bool) {
        let Some(id) = self.focused().filter(|id| !self.is_dragging(*id)) else {
            return;
        };
        let tabs = self.workspaces[self.windows[&id].workspace].tree.tabs(id);
        let Some(index) = tabs.iter().position(|other| *other == id) else {
            return;
        };
        let step = if forward { 1 } else { tabs.len() - 1 };
        self.focus(tabs[(index + step) % tabs.len()]);
    }

    /// Focuses the next window on the given side. Says whether there is one.
    pub fn focus_side(&mut self, side: Side) -> bool {
        let next = (self.focused()).and_then(|id| self.neighbor(id, side, |_| true));
        if let Some(id) = next {
            self.focus(id);
        }
        next.is_some()
    }

    /// The window next to `from`, on whatever screen that is, out of those that
    /// can be seen and that `counts` is true for.
    fn neighbor(
        &self,
        from: WindowId,
        side: Side,
        counts: impl Fn(WindowId) -> bool,
    ) -> Option<WindowId> {
        // Whatever a fullscreen window covers cannot be seen.
        let hidden = |window: &Window| self.workspaces[window.workspace].fullscreen.is_some();
        let windows: Vec<_> = (self.windows.iter())
            .filter(|(id, w)| {
                let seen = w.visible && w.closing.is_none() && !hidden(w);
                **id == from || (seen && counts(**id))
            })
            .map(|(id, window)| (*id, window.slot))
            .collect();
        layout::neighbor(&windows, from, side)
    }

    // --- rearranging -------------------------------------------------------

    /// Moves the focused window: a tab leaves its slot, and other tiles go past their
    /// neighbour or divide it, as [`Tree::shift`] says. At the edge of a screen they go
    /// on to the next one. Says whether there is a window to move.
    pub fn move_side(&mut self, side: Side) -> bool {
        // Nobody would see it behind a fullscreen window. Hyprland does not move one either.
        let is_free = |id: &WindowId| !self.is_dragging(*id) && !self.is_fullscreen(*id);
        let Some(id) = self.focused().filter(is_free) else {
            return false;
        };
        let index = self.windows[&id].workspace;
        if let Some(rect) = self.windows[&id].floating {
            let rect = rect.translated(side.direction() * KEY_STEP);
            if let Some(screen) = self.screen_at(rect.center()) {
                self.move_to_workspace(id, self.screens[screen].workspace);
            }
            self.float(id, rect);
        } else if self.workspaces[index].tree.tabs(id).len() > 1 {
            let tree = &mut self.workspaces[index].tree;
            if let Some(place) = tree.remove(id) {
                tree.insert(id, &place.outside(side));
            }
        } else {
            let tiles = self.tiles(index);
            let Some((_, tile)) = tiles.iter().find(|(other, _)| *other == id) else {
                return false;
            };
            let screen = self.workspaces[index].screen;
            let is_last = layout::neighbor(&tiles, id, side).is_none();
            match self.screen_beside(screen, side).filter(|_| is_last) {
                Some(next) => {
                    self.detach(id);
                    self.attach(id, self.screens[next].workspace, Some(tile.center()));
                }
                None => {
                    let area = self.tiling_area(screen);
                    self.workspaces[index].tree.shift(id, side, area, self.gap);
                }
            }
        }
        self.focus(id);
        self.arrange();
        true
    }

    /// Puts the focused tile and what it shares a split with above each other if they
    /// are side by side, and the other way round.
    pub fn toggle_split(&mut self) {
        // Nobody would see it behind a fullscreen window.
        let Some(id) = self.focused().filter(|id| !self.is_fullscreen(*id)) else {
            return;
        };
        self.workspaces[self.windows[&id].workspace].tree.turn(id);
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
        let index = self.windows[&other].workspace;
        let Some(place) = self.workspaces[index].tree.place_among(other) else {
            return false;
        };
        self.detach(id);
        self.workspaces[index].tree.insert(id, &place);
        self.windows.get_mut(&id).expect("focused").workspace = index;
        self.focus(id);
        self.arrange();
        true
    }

    fn screen_beside(&self, screen: usize, side: Side) -> Option<usize> {
        let areas: Vec<_> = self.screens.iter().map(|s| s.area).enumerate().collect();
        layout::neighbor(&areas, screen, side)
    }

    pub fn toggle_floating(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let index = window.workspace;
        let screen = self.workspaces[index].screen;
        if self.screens.get(screen).is_none() || self.is_dragging(id) {
            return;
        }
        self.workspaces[index].fullscreen = None;
        let area = self.tiling_area(screen);
        let tree = &mut self.workspaces[index].tree;
        let floating = match window.floating {
            Some(rect) => {
                let point = self.pointer.unwrap_or(rect.center());
                let place = tree.place_at(point, area, self.gap, None);
                tree.insert(id, &place);
                None
            }
            None => {
                tree.remove(id);
                let size = window.slot.size();
                let max = area.size() * 0.7;
                let size = vec2(size.x.min(max.x), size.y.min(max.y));
                Some(Rect::from_center_size(window.slot.center(), size).round())
            }
        };
        self.windows.get_mut(&id).expect("checked").floating = floating;
        self.focus(id);
        self.arrange();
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
        self.windows.get_mut(&id).expect("caller checked").floating = Some(rect);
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
        let workspace = &mut self.workspaces[window.workspace];
        workspace.fullscreen = next;
        if next.is_some() {
            if window.covered {
                workspace.promote(id);
            }
            // Floating windows go below it, until somebody wants to see them.
            self.raise(id);
        }
        self.arrange();
    }

    // --- workspaces --------------------------------------------------------

    pub fn workspace(&self, index: usize) -> Overview {
        let workspace = &self.workspaces[index];
        Overview {
            screen: workspace.screen,
            is_shown: self.screens.iter().any(|s| s.workspace == index),
            is_empty: workspace.focus.is_empty(),
        }
    }

    /// Shows a workspace. One that is already on another screen is focused
    /// there rather than pulled over. Says whether the user is on another screen now.
    pub fn switch_to(&mut self, index: usize) -> bool {
        if let Some(screen) = self.screens.iter().position(|s| s.workspace == index) {
            return std::mem::replace(&mut self.active_screen, screen) != screen;
        }
        let Some(screen) = self.screens.get_mut(self.active_screen) else {
            return false;
        };
        screen.workspace = index;
        let from = self.area_around(index);
        self.workspaces[index].screen = self.active_screen;
        self.take_over_floating(index, from);
        self.arrange();
        false
    }

    /// The same, but on the screen where the workspace is or was last.
    pub fn show_workspace(&mut self, index: usize) -> bool {
        let screen = self.workspaces[index].screen;
        let before = std::mem::replace(&mut self.active_screen, screen);
        self.switch_to(index);
        self.active_screen != before
    }

    /// Focuses a window wherever it is, switching workspaces if need be. Says whether the
    /// user is on another screen now.
    pub fn show(&mut self, id: WindowId) -> bool {
        let Some(window) = self.windows.get(&id) else {
            return false;
        };
        let is_elsewhere = self.show_workspace(window.workspace);
        self.focus(id);
        is_elsewhere
    }

    /// Sends the focused window to another workspace without following it.
    pub fn send_to(&mut self, index: usize) {
        let Some(id) = self.focused().filter(|id| !self.is_dragging(*id)) else {
            return;
        };
        // While every screen is off there is no place for it.
        if self.windows[&id].workspace == index || self.screens.is_empty() {
            return;
        }
        let floating = self.windows[&id].floating;
        self.leave(id);
        let to = self.workspace(index);
        if to.is_empty && !to.is_shown {
            // As in Hyprland, where it only comes into being now. So it is on this screen.
            self.workspaces[index].screen = self.active_screen;
        }
        self.attach(id, index, None);
        self.arrange();
        // The next one is what was behind it.
        if let Some(next) = floating.and_then(|rect| self.window_at(rect.center())) {
            self.hover(next);
        }
    }

    /// Puts a detached window onto another workspace. A tile that comes `from` the next
    /// screen divides what is closest to it there.
    fn attach(&mut self, id: WindowId, index: usize, from: Option<Vec2>) {
        let to = self.workspaces[index].screen;
        let Some(screen) = self.screens.get(to) else {
            return;
        };
        let area = self.tiling_area(to);
        let place = match from {
            Some(point) => (self.workspaces[index].tree).place_at(point, area, self.gap, None),
            None => self.place_for_new(index, area),
        };
        let old_area = self.area_around(self.windows[&id].workspace);
        let window = self.windows.get_mut(&id).expect("caller checked");
        window.workspace = index;
        let workspace = &mut self.workspaces[index];
        if window.is_floating() {
            window.take_over(screen, old_area);
        } else {
            workspace.tree.insert(id, &place);
        }
        let joined = workspace.tree.tabs(id);
        if (workspace.fullscreen).is_some_and(|fullscreen| joined.contains(&fullscreen.id)) {
            workspace.fullscreen = None;
        }
        workspace.promote(id);
    }

    // --- putting it all in place -------------------------------------------

    /// Works out the slot of every window and sends the bodies there.
    fn arrange(&mut self) {
        for index in 0..self.workspaces.len() {
            let workspace = &self.workspaces[index];
            let Some(screen) = self.screens.get(workspace.screen) else {
                continue;
            };
            let visible = screen.workspace == index;
            // Hidden workspaces wait next to the screen, in order.
            let beside = index.cmp(&screen.workspace) as i8;
            let shift = vec2(f64::from(beside) * (screen.area.w + WORKSPACE_GAP), 0.0);

            let mut tree = workspace.tree.clone();
            if let Some(target) = self.previewed()
                && target.workspace == index
            {
                tree.insert(LANDING_SPOT, &target.place);
            }
            let slots = tree.arrange(self.tiling_area(workspace.screen), self.gap);
            let floating: Vec<_> = (self.windows.iter())
                .filter(|(_, w)| w.workspace == index && w.closing.is_none())
                .filter_map(|(id, window)| Some((*id, window.floating?)))
                .collect();
            let shown: Vec<_> = (slots.iter())
                .map(|(ids, _)| workspace.shown(ids))
                .collect();
            let fullscreen = workspace.fullscreen;
            let (whole, area) = (screen.area, self.tiling_area(workspace.screen));
            let settle = |id: WindowId, slot: Rect| {
                let slot = match fullscreen.filter(|fullscreen| fullscreen.id == id) {
                    Some(fullscreen) => match fullscreen.kind {
                        FullscreenKind::Pseudo => area,
                        FullscreenKind::Real => whole,
                    },
                    None => slot,
                };
                slot.translated(shift)
            };
            for ((ids, slot), shown) in slots.into_iter().zip(shown) {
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
        if self.previewed().is_none() {
            self.world.remove(LANDING_SPOT);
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
            self.windows.get_mut(&shown).expect("in a tree").arriving = true;
        } else if self.world.body(last).is_some_and(|body| !body.is_held()) {
            // Only what is on it changes, the sheet stays the same.
            self.world.take_over(last, shown);
        }
    }

    fn place(&mut self, id: WindowId, slot: Rect, tabs: &[WindowId], covered: bool, visible: bool) {
        if let Some(window) = self.windows.get_mut(&id) {
            window.tabs = tabs.to_vec();
        }
        if self.is_dragging(id) {
            return;
        }
        let visible = visible && !covered;
        let mut leaves = false;
        if let Some(window) = self.windows.get_mut(&id) {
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
            if visible && old == slot && self.world.body(id).is_some_and(|b| b.is_gliding()) {
                return;
            }
        }
        let Some(body) = self.world.body_mut(id) else {
            let mut body = Body::new(slot, POP_SCALE);
            if !visible {
                body.tangible = false;
                body.teleport(slot);
                if let Some(window) = self.windows.get_mut(&id) {
                    window.opening = None;
                }
            }
            self.world.insert(id, body);
            return;
        };
        body.tangible = visible && id != LANDING_SPOT;
        if self.resize.is_some() && visible {
            body.follow(slot);
        } else if visible || leaves || id == LANDING_SPOT {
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
            let screen = self.area_around(window.workspace);
            // Its shadow is a little larger.
            let around = Rect::from_center_size(
                screen.center(),
                screen.size() + vec2(WORKSPACE_GAP, WORKSPACE_GAP),
            );
            let slot = window.slot;
            let Some(body) = self.world.body_mut(id) else {
                continue;
            };
            // It may have gone to where that was before its monitor was unplugged.
            if !body.upright_rect().overlaps(around) || !body.is_awake() {
                body.teleport(slot);
            }
            let is_out = !body.is_awake();
            self.windows.get_mut(&id).expect("just listed").leaving = !is_out;
        }
    }

    /// Where the contents of a window are at the moment, which is what its menus go by.
    pub fn contents_now(&self, id: WindowId) -> Option<Vec2> {
        let frame = self.contents(id)?.min() - self.windows.get(&id)?.slot.min();
        Some(self.world.body(id)?.upright_rect().min() + frame)
    }

    /// Advances everything by `dt` seconds.
    pub fn tick(&mut self, dt: f64, now: f64) -> Outcome {
        self.retarget(now);

        let in_the_air: Vec<_> = (self.windows.keys().copied())
            .filter(|id| self.is_airborne(*id))
            .collect();
        let mut impacts = Vec::new();
        for (id, event) in self.world.advance(dt) {
            let Some(window) = self.windows.get_mut(&id) else {
                continue;
            };
            match event {
                Event::Impact(impact) | Event::Bounce(impact) if window.visible => {
                    impacts.push(impact);
                }
                Event::Impact(_) | Event::Bounce(_) => {}
                Event::CameToRest(rect) => {
                    window.floating = Some(rect);
                    window.slot = rect;
                }
            }
        }
        let mut closed = Vec::new();
        for (id, window) in &mut self.windows {
            // A gliding window can be caught wherever it currently is.
            if let Some(body) = self.world.body(*id).filter(|b| b.is_gliding()) {
                window.slot = body.upright_rect();
                window.floating = Some(window.slot);
            }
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
