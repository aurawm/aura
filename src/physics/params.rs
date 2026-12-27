//! Tunables of the simulation. These are also the `[physics]` section of the
//! configuration file, so every field here is user facing.

use serde::Deserialize;

use crate::geom::limited;

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Params {
    pub jelly: Jelly,
    pub hold: Hold,
    pub swing: Swing,
    pub tile: Tile,
    pub impact: Impact,
    pub throw: Throw,
}

/// How a window resists being bent out of shape.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Jelly {
    /// How fast it springs back into a rectangle, in Hz. Higher is stiffer.
    pub frequency: f64,
    /// 0 wobbles forever, 1 does not wobble at all.
    pub damping: f64,
    /// Largest deformation, as a fraction of the window's shorter side. At 0 it is
    /// as hard as a pane of glass.
    pub max_stretch: f64,
}

impl Default for Jelly {
    fn default() -> Self {
        Self {
            frequency: 5.5,
            damping: 0.2,
            max_stretch: 0.0,
        }
    }
}

/// How a window hangs from the cursor while it is being carried.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Hold {
    /// Whether a window may turn, and so swing from the point it is held at. If
    /// not it stays upright, whatever happens to it.
    pub rotate: bool,
    /// 0 pinches the window at a single point, 1 glues it rigidly to the cursor.
    pub grip: f64,
    /// Downward pull in px/s². Makes a window sag from the corner you hold.
    pub gravity: f64,
    /// Air resistance in 1/s. Makes a window trail behind the cursor.
    pub air_drag: f64,
    /// How fast a tilted window swings back upright, in Hz.
    pub upright: f64,
    /// 0 swings forever, 1 returns upright without swinging.
    pub upright_damping: f64,
    /// How far you have to pull, in px, before a tiled window tears free.
    pub tear_distance: f64,
    /// Size of a carried tile relative to its normal size. Floating windows keep
    /// theirs.
    pub zoom: f64,
    /// A carried tile is shrunk until it covers at most this fraction of the
    /// screen in either direction, so that you can see where it will land.
    pub max_screen_fraction: f64,
}

impl Default for Hold {
    fn default() -> Self {
        Self {
            rotate: false,
            grip: 0.12,
            gravity: 2600.0,
            air_drag: 2.4,
            upright: 1.5,
            upright_damping: 0.3,
            tear_distance: 56.0,
            zoom: 0.94,
            max_screen_fraction: 0.62,
        }
    }
}

/// How a window swings in depth while it is being carried. It hangs from the hand,
/// so whatever the hand does tilts it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Swing {
    /// What pulls it level again, in px/s². The lighter, the more it tilts.
    pub weight: f64,
    /// How strongly the air holds it back, in 1/s. Keeps it tilted while it moves.
    pub air_drag: f64,
    /// How quickly it answers to the hand, in Hz.
    pub frequency: f64,
    /// 0 swings forever, 1 follows without swinging.
    pub damping: f64,
    /// It never tilts further than this, in degrees. 0 keeps it flat.
    pub max_angle: f64,
    /// How much longer it gets along the way it is pulled when it is tilted that
    /// far, as a fraction of its length.
    pub stretch: f64,
    /// How far its edges bend back at most, as a fraction of its length. The more
    /// it is tilted, the more it bends.
    pub bend: f64,
    /// How far away the eye is, in lengths of the window. Closer makes the near
    /// edge larger and the far one smaller.
    pub distance: f64,
    /// How much of all this the air does to a window that is on its way to another
    /// slot, compared to one in the hand. 0 keeps those flat.
    pub tiles: f64,
}

impl Default for Swing {
    fn default() -> Self {
        Self {
            weight: 75_000.0,
            air_drag: 18.0,
            frequency: 6.5,
            damping: 1.0,
            max_angle: 42.0,
            stretch: 0.5,
            bend: 0.15,
            distance: 1.2,
            tiles: 0.3,
        }
    }
}

/// The springs that pull a window into its slot.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Tile {
    /// How firmly its slot holds a window that was dropped or shaken, in Hz.
    pub frequency: f64,
    /// How fast a window goes to its slot by itself, in Hz. Higher snaps faster.
    pub travel: f64,
    /// Below 1 the window overshoots its slot, at 1 it does not.
    pub damping: f64,
}

impl Default for Tile {
    fn default() -> Self {
        Self {
            frequency: 3.4,
            travel: 6.0,
            damping: 1.0,
        }
    }
}

/// What happens when a carried window slams into its slot.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Impact {
    /// How hard its slot pulls a window in once you let go, in px/s².
    pub pull: f64,
    /// Fraction of the landing speed the window loses to its surroundings.
    pub transfer: f64,
    /// How hard the shock wave hits other windows. 0 disables it.
    pub strength: f64,
    /// How far the shock wave travels, in px.
    pub reach: f64,
    /// How fast the shock wave travels, in px/s.
    pub speed: f64,
}

impl Default for Impact {
    fn default() -> Self {
        Self {
            pull: 14_000.0,
            transfer: 1.0,
            strength: 1.0,
            reach: 1100.0,
            speed: 3200.0,
        }
    }
}

/// Letting go of a window while the cursor is still moving.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Throw {
    /// Cursor speed in px/s above which letting go is a throw.
    pub min_speed: f64,
    /// A thrown tile lands where the cursor would be this many seconds later.
    pub lead: f64,
    /// How fast a thrown floating window slows down, in 1/s.
    pub friction: f64,
    /// Speed a floating window keeps when it bounces off a screen edge.
    pub bounce: f64,
}

impl Default for Throw {
    fn default() -> Self {
        Self {
            min_speed: 900.0,
            lead: 0.2,
            friction: 2.2,
            bounce: 0.0,
        }
    }
}

impl Params {
    /// Every number by its name in the configuration, and the least and the most it can
    /// be for the integrator to be stable. That is far more than what looks sensible.
    pub fn limits(&mut self) -> [(&'static str, &mut f64, f64, f64); 32] {
        [
            ("jelly.frequency", &mut self.jelly.frequency, 0.5, 30.0),
            ("jelly.damping", &mut self.jelly.damping, 0.0, 2.0),
            ("jelly.max-stretch", &mut self.jelly.max_stretch, 0.0, 0.6),
            ("hold.grip", &mut self.hold.grip, 0.0, 1.0),
            ("hold.gravity", &mut self.hold.gravity, -20_000.0, 20_000.0),
            ("hold.air-drag", &mut self.hold.air_drag, 0.0, 30.0),
            ("hold.upright", &mut self.hold.upright, 0.1, 15.0),
            (
                "hold.upright-damping",
                &mut self.hold.upright_damping,
                0.0,
                2.0,
            ),
            (
                "hold.tear-distance",
                &mut self.hold.tear_distance,
                0.0,
                2_000.0,
            ),
            ("hold.zoom", &mut self.hold.zoom, 0.2, 1.5),
            (
                "hold.max-screen-fraction",
                &mut self.hold.max_screen_fraction,
                0.1,
                2.0,
            ),
            ("swing.weight", &mut self.swing.weight, 1_000.0, 1e9),
            ("swing.air-drag", &mut self.swing.air_drag, 0.0, 1_000.0),
            ("swing.frequency", &mut self.swing.frequency, 0.1, 15.0),
            ("swing.damping", &mut self.swing.damping, 0.0, 2.0),
            ("swing.max-angle", &mut self.swing.max_angle, 0.0, 60.0),
            ("swing.stretch", &mut self.swing.stretch, 0.0, 1.0),
            ("swing.bend", &mut self.swing.bend, 0.0, 0.5),
            ("swing.distance", &mut self.swing.distance, 1.0, 1_000.0),
            ("swing.tiles", &mut self.swing.tiles, 0.0, 1.0),
            ("tile.frequency", &mut self.tile.frequency, 0.5, 20.0),
            ("tile.travel", &mut self.tile.travel, 0.5, 20.0),
            ("tile.damping", &mut self.tile.damping, 0.05, 2.0),
            ("impact.pull", &mut self.impact.pull, 100.0, 1_000_000.0),
            ("impact.transfer", &mut self.impact.transfer, 0.0, 1.0),
            ("impact.strength", &mut self.impact.strength, 0.0, 3.0),
            ("impact.reach", &mut self.impact.reach, 1.0, 20_000.0),
            ("impact.speed", &mut self.impact.speed, 100.0, 100_000.0),
            ("throw.min-speed", &mut self.throw.min_speed, 0.0, 100_000.0),
            ("throw.lead", &mut self.throw.lead, 0.0, 2.0),
            ("throw.friction", &mut self.throw.friction, 0.1, 30.0),
            ("throw.bounce", &mut self.throw.bounce, 0.0, 1.0),
        ]
    }

    /// Forces every number into its limits, so that nothing can make the simulation blow
    /// up, wherever it comes from.
    pub fn sanitized(mut self) -> Self {
        for (_, value, min, max) in self.limits() {
            *value = limited(*value, min, max);
        }
        self
    }
}
