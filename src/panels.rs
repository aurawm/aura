//! Bars, launchers, notifications and menus: which of them there are, and how they come
//! and go.
//!
//! Other programs decide where they belong and when they are there. What aura adds is that
//! they do not jump into view. Each has a body like a window, which is drawn into place
//! from the edge of the screen it belongs to, or grows if it belongs to none. Once it is
//! taken away its last picture goes the same way back. Clicks go by the place where it
//! belongs all the time.

use smithay::desktop::utils::bbox_from_surface_tree;
use smithay::desktop::{LayerMap, LayerSurface, PopupKind, PopupManager, layer_map_for_output};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle};
use smithay::wayland::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::geom::{Rect, Vec2, vec2};
use crate::handlers::is_mapped;
use crate::physics::surface::Nodes;
use crate::physics::{Body, Params, World};
use crate::render::PanelPicture;
use crate::rules::Rule;
use crate::shell::{WindowId, grow_older, presence};
use crate::state::Aura;

/// Size something grows from that belongs to no edge, relative to the one it gets.
const POP_SCALE: f64 = 0.92;
/// How far panels come from the edge of the screen at most, in px, and menus from above.
const SLIDE: f64 = 36.0;
const MENU_SLIDE: f64 = 8.0;

/// What a panel or menu is in front of.
#[derive(Debug, Clone, PartialEq)]
pub enum Host {
    /// A layer of the output with this name.
    Layer(String, Layer),
    Window(WindowId),
}

/// How something comes and goes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Entrance {
    /// It is just there.
    None,
    /// It grows and shrinks.
    Pop,
    /// It comes from there, relative to where it belongs.
    From(Vec2),
}

/// What a program shows at the moment.
#[derive(Debug)]
struct Guest {
    surface: WlSurface,
    host: Host,
    /// The corner of what it belongs to, which may be on the move.
    origin: Vec2,
    /// The surface with everything on it, relative to itself.
    bounds: Rectangle<i32, Logical>,
    /// Where that is, relative to the origin.
    place: Rect,
    entrance: Entrance,
    /// Whether it is to be left alone: neither moved nor made of glass.
    is_plain: bool,
    wishes: Wishes,
}

/// What the configuration says about a panel and its menus.
#[derive(Debug, Clone, Copy, Default)]
struct Wishes {
    is_private: bool,
    is_frosted: Option<bool>,
}

#[derive(Debug)]
pub struct Panel {
    id: u32,
    guest: Guest,
    opening: Option<f64>,
    closing: Option<f64>,
    pub picture: PanelPicture,
}

impl Panel {
    /// The surface, unless there is only a picture of it left.
    pub fn surface(&self) -> Option<&WlSurface> {
        self.closing.is_none().then_some(&self.guest.surface)
    }

    pub fn bounds(&self) -> Rectangle<i32, Logical> {
        self.guest.bounds
    }

    pub fn is_plain(&self) -> bool {
        self.guest.is_plain
    }

    /// Whether programs that take pictures of the screen should not see it.
    pub fn is_private(&self) -> bool {
        self.guest.wishes.is_private
    }

    /// `usually` is what counts for all the others.
    pub fn is_frosted(&self, usually: bool) -> bool {
        self.guest.wishes.is_frosted.unwrap_or(usually)
    }

    pub fn opacity(&self) -> f64 {
        presence(self.opening, self.closing)
    }
}

#[derive(Debug)]
pub struct Panels {
    /// The bodies are relative to what the panels belong to.
    world: World<u32>,
    /// Front to back among those with the same host.
    panels: Vec<Panel>,
    last_id: u32,
}

impl Panels {
    pub fn new(params: Params) -> Self {
        Self {
            world: World::new(level(params)),
            panels: Vec::new(),
            last_id: 0,
        }
    }

    pub fn reconfigure(&mut self, params: Params) {
        self.world.set_params(level(params));
    }

    /// Has to be called when a program draws on one of its surfaces.
    pub fn invalidate(&mut self, surface: &WlSurface) {
        // The last picture of one that was here before may still be fading.
        let is_it = |panel: &&mut Panel| panel.surface() == Some(surface);
        if let Some(panel) = self.panels.iter_mut().find(is_it) {
            panel.picture.invalidate();
        }
    }

    fn get(&self, id: u32) -> Option<&Panel> {
        self.panels.iter().find(|panel| panel.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Panel> {
        self.panels.iter_mut().find(|panel| panel.id == id)
    }

    /// Everything in front of a host, front to back.
    pub fn on(&self, host: &Host) -> Vec<u32> {
        let panels = self.panels.iter().filter(|panel| panel.guest.host == *host);
        panels.map(|panel| panel.id).collect()
    }

    /// Where a panel can be seen, and whether it lies still there.
    pub fn seen(&self, id: u32) -> Option<(Nodes, bool)> {
        let origin = self.get(id)?.guest.origin;
        let nodes = self.world.seen(id)?.map(|node| node + origin);
        Some((nodes, !self.world.body(id)?.is_awake()))
    }

    /// Takes note of what programs show now, front to back, and moves everything on by `dt`
    /// seconds. Returns whether anything still moves.
    fn update(&mut self, guests: Vec<Guest>, dt: f64) -> bool {
        let mut known = std::mem::take(&mut self.panels);
        for guest in guests {
            let same =
                |panel: &Panel| panel.closing.is_none() && panel.guest.surface == guest.surface;
            match known.iter().position(same) {
                Some(index) => {
                    let mut panel = known.remove(index);
                    self.fit(&mut panel, &guest);
                    panel.guest = guest;
                    self.panels.push(panel);
                }
                None => {
                    self.last_id += 1;
                    self.world
                        .insert(self.last_id, arriving(guest.place, guest.entrance));
                    self.panels.push(Panel {
                        id: self.last_id,
                        opening: (guest.entrance != Entrance::None).then_some(0.0),
                        closing: None,
                        guest,
                        picture: PanelPicture::default(),
                    });
                }
            }
        }
        // What nobody has mentioned is gone. It fades in front of the others.
        let mut fading = Vec::new();
        for mut panel in known {
            if panel.closing.is_none() {
                panel.closing = Some(0.0);
                self.send_away(&panel);
            }
            // There is no picture of what was left alone.
            let is_visible = panel.guest.entrance != Entrance::None && !panel.guest.is_plain;
            if is_visible {
                fading.push(panel);
            } else {
                self.world.remove(panel.id);
            }
        }
        self.panels.splice(0..0, fading);

        self.world.advance(dt);
        let world = &mut self.world;
        self.panels.retain_mut(|panel| {
            let is_gone = grow_older(&mut panel.opening, &mut panel.closing, dt);
            if is_gone {
                world.remove(panel.id);
            }
            !is_gone
        });
        let is_fading = |panel: &Panel| panel.opening.is_some() || panel.closing.is_some();
        self.world.is_awake() || self.panels.iter().any(is_fading)
    }

    /// Programs change the size of their panels at once, and draw them like that as well.
    fn fit(&mut self, panel: &mut Panel, guest: &Guest) {
        if panel.guest.bounds != guest.bounds {
            panel.picture.invalidate();
        }
        if let Some(body) = self.world.body_mut(panel.id) {
            body.refit(guest.place);
        }
    }

    fn send_away(&mut self, panel: &Panel) {
        if let Some(body) = self.world.body_mut(panel.id) {
            let place = body.upright_rect();
            match panel.guest.entrance {
                Entrance::None => {}
                Entrance::Pop => body.recede(POP_SCALE),
                Entrance::From(way) => body.send_to(place.translated(way)),
            }
        }
    }
}

/// Unlike windows, panels do not lean on their way: they come to be read. They have no far
/// way to go either, so they take their time.
fn level(mut params: Params) -> Params {
    params.swing.tiles = 0.0;
    params.tile.travel = params.tile.frequency;
    params
}

fn arriving(place: Rect, entrance: Entrance) -> Body {
    let mut body = match entrance {
        Entrance::Pop => Body::new(place, POP_SCALE),
        Entrance::From(way) => Body::new(place.translated(way), 1.0),
        Entrance::None => Body::new(place, 1.0),
    };
    match entrance {
        Entrance::None => body.teleport(place),
        Entrance::Pop | Entrance::From(_) => body.send_to(place),
    }
    // Nothing that happens to the windows shakes it.
    body.tangible = false;
    body
}

/// Where a panel comes from that is attached to these edges of the screen.
fn entrance(anchor: Anchor, size: Vec2) -> Entrance {
    let pull = |to: Anchor, from: Anchor| match (anchor.contains(to), anchor.contains(from)) {
        (true, false) => -1.0,
        (false, true) => 1.0,
        // Attached to both or to neither, it belongs to none of them.
        _ => 0.0,
    };
    let side = vec2(
        pull(Anchor::LEFT, Anchor::RIGHT),
        pull(Anchor::TOP, Anchor::BOTTOM),
    );
    match side {
        Vec2::ZERO => Entrance::Pop,
        // From a corner it comes sideways, like a note that is slipped in.
        side if side.x != 0.0 => Entrance::From(vec2(side.x * size.x.min(SLIDE), 0.0)),
        side => Entrance::From(vec2(0.0, side.y * size.y.min(SLIDE))),
    }
}

/// Whether a panel wants every key while it is there, such as a launcher.
pub fn is_demanding(panel: &LayerSurface) -> bool {
    panel.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive
        && is_mapped(panel.wl_surface())
}

/// The panels in a layer, front to back. On a screen that is `covered` by a window one
/// cannot see the top layer. A panel there that gets every key counts as an overlay then,
/// or nobody would know where the keys go.
pub fn shown_in(
    panels: &LayerMap,
    layer: Layer,
    covered: bool,
) -> impl Iterator<Item = &LayerSurface> {
    let is_raised =
        move |panel: &&LayerSurface| covered && panel.layer() == Layer::Top && is_demanding(panel);
    let own = panels.layers_on(layer).rev();
    let top = panels.layers_on(Layer::Top).rev();
    own.filter(move |panel| !is_raised(panel))
        .chain(top.filter(move |panel| layer == Layer::Overlay && is_raised(panel)))
}

impl Aura {
    /// Lets panels and menus come and go. Returns whether any of them is still moving.
    pub fn animate_panels(&mut self, dt: f64) -> bool {
        let guests = self.guests();
        self.panels.update(guests, dt)
    }

    fn guests(&self) -> Vec<Guest> {
        let mut guests = Vec::new();
        for output in &self.outputs {
            for layer in [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background] {
                self.guests_on(output, layer, &mut guests);
            }
        }
        for (id, app) in &self.apps {
            // In the overview they would be far too large.
            let is_shown = self.is_in_sight(*id) && self.shell.camera_of(*id).is_life_size();
            if let Some(root) = app.surface().filter(|_| is_shown)
                && let Some(origin) = self.shell.contents_now(*id)
            {
                let host = Host::Window(*id);
                menus(&root, &host, origin, Wishes::default(), &mut guests);
            }
        }
        guests
    }

    fn guests_on(&self, output: &Output, layer: Layer, guests: &mut Vec<Guest>) {
        let Some(screen) = self.screen_on(output) else {
            return;
        };
        let area = self.shell.screens()[screen].area;
        let covered = self.shell.covering(screen).is_some();
        let host = Host::Layer(output.name(), layer);
        let panels = layer_map_for_output(output);
        for panel in shown_in(&panels, layer, covered) {
            let surface = panel.wl_surface();
            let Some(geometry) = panels.layer_geometry(panel).filter(|_| is_mapped(surface)) else {
                continue;
            };
            let place = Rect::from(geometry);
            let rule = Rule::for_panel(&self.config.rule, panel.namespace());
            let wishes = Wishes {
                is_private: rule.private == Some(true),
                is_frosted: rule.frosted,
            };
            menus(surface, &host, area.min() + place.min(), wishes, guests);
            // Whoever covers the whole screen has plans of their own for it, such as
            // selecting a part of it for a picture.
            let covers = place.w >= area.w && place.h >= area.h;
            let is_plain = covers || matches!(layer, Layer::Bottom | Layer::Background);
            guests.push(Guest {
                surface: surface.clone(),
                host: host.clone(),
                origin: area.min(),
                bounds: panel.bbox(),
                place,
                entrance: match is_plain {
                    true => Entrance::None,
                    false => entrance(panel.cached_state().anchor, place.size()),
                },
                is_plain,
                wishes,
            });
        }
    }
}

/// Everything that hangs from a surface whose geometry starts at `origin`.
fn menus(root: &WlSurface, host: &Host, origin: Vec2, wishes: Wishes, guests: &mut Vec<Guest>) {
    for (popup, offset) in PopupManager::popups_for_surface(root) {
        let surface = popup.wl_surface();
        if !is_mapped(surface) {
            continue;
        }
        let bounds = bbox_from_surface_tree(surface, (0, 0));
        let at = Vec2::from(offset - popup.geometry().loc);
        guests.push(Guest {
            surface: surface.clone(),
            host: host.clone(),
            origin,
            bounds,
            place: Rect::from(bounds).translated(at),
            entrance: match popup {
                PopupKind::Xdg(_) => Entrance::From(vec2(0.0, -MENU_SLIDE)),
                // It comes with every other word, and somebody is waiting to read it.
                PopupKind::InputMethod(_) => Entrance::None,
            },
            is_plain: false,
            wishes,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: Rect = Rect::new(100.0, 50.0, 400.0, 300.0);
    const FRAME: f64 = 1.0 / 60.0;

    #[test]
    fn panels_come_from_the_edge_they_belong_to() {
        let from = |anchor| entrance(anchor, vec2(300.0, 30.0));
        let (top, bottom, left, right) = (Anchor::TOP, Anchor::BOTTOM, Anchor::LEFT, Anchor::RIGHT);
        let bar = Entrance::From(vec2(0.0, -30.0));
        assert_eq!(from(top | left | right), bar);
        assert_eq!(from(top), bar);
        assert_eq!(from(bottom), Entrance::From(vec2(0.0, 30.0)));
        assert_eq!(from(left | top | bottom), Entrance::From(vec2(-SLIDE, 0.0)));
        assert_eq!(from(top | right), Entrance::From(vec2(SLIDE, 0.0)));
        assert_eq!(from(Anchor::empty()), Entrance::Pop);
        assert_eq!(from(Anchor::all()), Entrance::Pop);
    }

    #[test]
    fn however_it_arrives_a_panel_ends_up_exactly_in_its_place() {
        for entrance in [
            Entrance::None,
            Entrance::Pop,
            Entrance::From(vec2(0.0, -30.0)),
        ] {
            let mut world = World::new(level(Params::default()));
            world.insert(1, arriving(PLACE, entrance));
            assert_eq!(world.is_awake(), entrance != Entrance::None);
            for _ in 0..60 {
                world.advance(FRAME);
            }
            assert!(!world.is_awake());
            assert_eq!(world.body(1).unwrap().upright_rect(), PLACE);
        }
    }

    #[test]
    fn a_panel_that_changes_its_size_on_the_way_is_never_squeezed() {
        let size = |world: &World<u32>| {
            let nodes = world.seen(1).unwrap();
            nodes[nodes.len() - 1] - nodes[0]
        };
        for entrance in [Entrance::Pop, Entrance::From(vec2(0.0, -30.0))] {
            let mut world = World::new(level(Params::default()));
            let small = Rect::new(280.0, 190.0, 40.0, 20.0);
            world.insert(1, arriving(small, entrance));
            for _ in 0..3 {
                world.advance(FRAME);
            }
            let zoom = size(&world).x / small.w;
            world.body_mut(1).unwrap().refit(PLACE);
            let seen = size(&world);
            assert!((seen - PLACE.size() * zoom).length() < 1e-6, "{seen:?}");
            for _ in 0..60 {
                world.advance(FRAME);
                let seen = size(&world);
                assert!((seen.x / seen.y - PLACE.w / PLACE.h).abs() < 1e-3);
            }
            assert!(!world.is_awake());
            // One that lies still goes on to do so.
            world.body_mut(1).unwrap().refit(small);
            assert!(!world.is_awake());
            assert_eq!(world.body(1).unwrap().upright_rect(), small);
        }
    }
}
