//! These pin down the physical properties the feel of the window manager rests
//! on, not the exact trajectories, so that the defaults can be tuned freely.

use super::*;
use crate::geom::vec2;

const SLOT: Rect = Rect::new(100.0, 80.0, 700.0, 420.0);
const FRAME: f64 = 1.0 / 60.0;

/// Windows as they are if the example in the configuration file is used.
fn soft() -> Params {
    crate::config::example("# [physics]").physics
}

fn world_with(slots: &[Rect]) -> World<u32> {
    world_of(Params::default(), slots)
}

fn world_of(params: Params, slots: &[Rect]) -> World<u32> {
    let mut world = World::new(params);
    for (id, slot) in slots.iter().enumerate() {
        world.insert(id as u32, Body::new(*slot, 1.0));
    }
    world.advance(FRAME);
    assert!(!world.is_awake(), "bodies created in place must be at rest");
    world
}

fn run(world: &mut World<u32>, seconds: f64) -> Vec<(u32, Event)> {
    (0..(seconds / FRAME) as u32)
        .flat_map(|_| world.advance(FRAME))
        .collect()
}

fn held_point(body: &Body, uv: Vec2) -> Vec2 {
    surface::eval(body.nodes(), uv)
}

fn tilt(body: &Body) -> f64 {
    let top = body.nodes()[3] - body.nodes()[0];
    top.y.atan2(top.x)
}

fn assert_flat_and_upright(body: &Body) {
    let nodes = body.nodes();
    let flat = surface::flat(Rect::from_min_size(nodes[0], nodes[15] - nodes[0]));
    for (node, flat) in nodes.iter().zip(&flat) {
        let error = (*node - *flat).length();
        assert!(error < 1e-6, "off by {error}px");
    }
}

/// Largest distance of any node from an undeformed window with the same centre.
fn deformation(body: &Body) -> f64 {
    let rect = Rect::from_center_size(body.center(), body.extent());
    let flat = surface::flat(rect);
    (body.nodes().iter().zip(&flat))
        .map(|(a, b)| (*a - *b).length())
        .fold(0.0, f64::max)
}

#[test]
fn a_window_settles_exactly_into_its_slot() {
    for params in [Params::default(), soft()] {
        let mut world = world_of(params, &[SLOT]);
        let target = Rect::new(900.0, 40.0, 300.0, 800.0);
        world.body_mut(0).unwrap().send_to(target);
        assert!(world.is_awake());
        run(&mut world, 3.0);
        assert!(!world.is_awake(), "it must not simulate forever");
        assert_eq!(*world.body(0).unwrap().nodes(), surface::flat(target));
        assert_eq!(world.body(0).unwrap().extent(), target.size());
    }
}

#[test]
fn a_hard_window_never_bends_or_turns() {
    let neighbour = Rect::new(810.0, 80.0, 500.0, 420.0);
    let mut world = world_with(&[SLOT, neighbour]);
    let run = |world: &mut World<u32>, frames: u32, cursor: &dyn Fn(f64) -> Vec2| {
        let mut impacts = 0;
        for frame in 0..frames {
            let body = world.body_mut(0).unwrap();
            body.drag_to(cursor(f64::from(frame) * FRAME));
            impacts += world.advance(FRAME).len();
            for id in [0, 1] {
                assert_flat_and_upright(world.body(id).unwrap());
            }
        }
        impacts
    };
    // Held by a corner, which is where it would swing the most.
    let uv = vec2(0.02, 0.05);
    let start = SLOT.at(uv);
    let shake = |t: f64| start + vec2((t * 9.0).sin() * 600.0, (t * 13.0).sin() * 300.0);
    world.grab(0, uv, start, Some(SLOT), 0.6);
    run(&mut world, 20, &|t| start + vec2(t * 100.0, t * 60.0));
    world.body_mut(0).unwrap().tear();
    run(&mut world, 100, &shake);

    // Diagonally into its slot, past a neighbour that feels it.
    world.body_mut(0).unwrap().send_to(SLOT);
    assert_eq!(run(&mut world, 120, &shake), 1);
    assert!(!world.is_awake());

    let body = world.body_mut(0).unwrap();
    body.set_velocity(vec2(4000.0, -2600.0));
    body.glide(Rect::new(0.0, 0.0, 1600.0, 900.0));
    assert!(run(&mut world, 200, &shake) >= 2, "it hits two edges");
    assert!(!world.is_awake());
}

#[test]
fn a_hard_window_can_swing_without_bending() {
    let mut params = Params::default();
    params.hold.rotate = true;
    let mut world = world_of(params, &[SLOT]);
    let uv = vec2(0.1, 0.05);
    let start = SLOT.at(uv);
    world.grab(0, uv, start, None, 1.0);
    let mut most = 0.0_f64;
    for frame in 1..=60 {
        let cursor = start + vec2(f64::from(frame) * 15.0, 0.0);
        world.body_mut(0).unwrap().drag_to(cursor);
        world.advance(FRAME);
        let body = world.body(0).unwrap();
        most = most.max(tilt(body).abs());
        let [a, b, c] = [0, 3, 12].map(|i| body.nodes()[i]);
        let error = ((b - a).length() - SLOT.w).abs() + ((c - a).length() - SLOT.h).abs();
        assert!(error < 1e-6, "bent by {error}px");
    }
    assert!(most > 0.02, "it only tilted by {most}");
    world.body_mut(0).unwrap().send_to(SLOT);
    run(&mut world, 3.0);
    assert!(!world.is_awake());
    assert_eq!(*world.body(0).unwrap().nodes(), surface::flat(SLOT));
}

/// Somebody may change the configuration with a window in the hand.
#[test]
fn a_window_that_hangs_askew_straightens_up_once_it_must_not_turn() {
    let mut world = world_of(soft(), &[SLOT]);
    let uv = vec2(0.1, 0.05);
    world.grab(0, uv, SLOT.at(uv), None, 0.8);
    run(&mut world, 5.0);
    assert!(tilt(world.body(0).unwrap()) > 0.005);
    world.set_params(Params::default());
    run(&mut world, 0.1);
    assert_flat_and_upright(world.body(0).unwrap());
}

#[test]
fn a_window_from_a_larger_place_shrinks_in_the_hand() {
    let mut world = world_with(&[Rect::new(0.0, 0.0, 1600.0, 900.0)]);
    let cursor = vec2(400.0, 100.0);
    world.body_mut(0).unwrap().send_to(SLOT);
    world.grab(0, vec2(0.25, 0.1), cursor, Some(SLOT), 0.7);
    world.advance(FRAME);
    world.body_mut(0).unwrap().tear();
    run(&mut world, 1.0);
    let size = world.body(0).unwrap().extent();
    assert!((size - SLOT.size()).length() < 1.0, "it is {size:?}");
}

#[test]
fn resizing_a_slot_does_not_put_the_window_under_tension() {
    let mut world = world_of(soft(), &[SLOT]);
    let target = Rect::new(SLOT.x, SLOT.y, SLOT.w * 0.5, SLOT.h);
    world.body_mut(0).unwrap().send_to(target);
    for _ in 0..60 {
        world.advance(FRAME);
        let bent = deformation(world.body(0).unwrap());
        assert!(bent < 0.5, "contents would be squeezed by {bent}px");
    }
}

#[test]
fn the_held_point_never_leaves_the_cursor() {
    let points = [vec2(0.0, 0.0), vec2(0.5, 0.05), vec2(0.8, 0.6)];
    let hard_and_soft = |uv| [(uv, Params::default()), (uv, soft())];
    for (uv, params) in points.into_iter().flat_map(hard_and_soft) {
        let mut world = world_of(params, &[SLOT]);
        let start = SLOT.at(uv);
        world.grab(0, uv, start, None, 0.7);
        for frame in 0..240 {
            let t = f64::from(frame) * FRAME;
            // Fast enough to run into the stretch limit.
            let cursor = start + vec2((t * 9.0).sin() * 600.0, (t * 13.0).cos() * 300.0 - 300.0);
            world.body_mut(0).unwrap().drag_to(cursor);
            world.advance(FRAME);
            let error = (held_point(world.body(0).unwrap(), uv) - cursor).length();
            assert!(error < 1e-6, "off by {error}px holding {uv:?}");
        }
    }
}

#[test]
fn a_soft_window_held_by_its_top_trails_behind_the_cursor() {
    let mut world = world_of(soft(), &[SLOT]);
    let uv = vec2(0.5, 0.0);
    let start = SLOT.at(uv);
    world.grab(0, uv, start, None, 1.0);
    for frame in 1..=12 {
        let cursor = start + vec2(f64::from(frame) * 25.0, 0.0);
        world.body_mut(0).unwrap().drag_to(cursor);
        world.advance(FRAME);
    }
    let body = world.body(0).unwrap();
    let hang = body.center() - held_point(body, uv);
    assert!(hang.x < -10.0, "the window should lag, hangs at {hang:?}");
    assert!(tilt(body) > 0.02, "and tilt, but is at {}", tilt(body));
}

#[test]
fn a_soft_window_held_still_swings_and_then_hangs_quietly() {
    let mut world = world_of(soft(), &[SLOT]);
    let uv = vec2(0.1, 0.05);
    let start = SLOT.at(uv);
    world.grab(0, uv, start, None, 0.8);
    world.body_mut(0).unwrap().drag_to(start + vec2(400.0, 0.0));
    world.advance(FRAME);
    run(&mut world, 5.0);
    let body = world.body(0).unwrap();
    assert!(body.velocity().length() < 1.0);
    let sag = tilt(body);
    assert!(
        (0.005..0.25).contains(&sag),
        "held by its left side it should sag slightly to the right, but is at {sag}"
    );
}

#[test]
fn a_soft_tile_clings_to_its_slot_until_it_is_torn_out() {
    let mut world = world_of(soft(), &[SLOT]);
    let uv = vec2(0.5, 0.05);
    let start = SLOT.at(uv);
    let cursor = start + vec2(0.0, -50.0);
    world.grab(0, uv, start, Some(SLOT), 0.6);
    world.body_mut(0).unwrap().drag_to(cursor);
    run(&mut world, 1.5);
    let clinging = (world.body(0).unwrap().center() - SLOT.center()).length();
    assert!(clinging < 30.0, "moved {clinging}px without being torn out");
    let far_edge = held_point(world.body(0).unwrap(), vec2(0.5, 1.0));
    assert!((far_edge - SLOT.at(vec2(0.5, 1.0))).length() < 20.0);

    world.body_mut(0).unwrap().tear();
    run(&mut world, 1.5);
    let free = (world.body(0).unwrap().center() - SLOT.center()).length();
    assert!(
        free > clinging + 20.0,
        "still clinging, moved only {free}px"
    );
}

/// Lengths of the edges of a window as it is seen: left, right, top, bottom.
fn edges(world: &World<u32>) -> [f64; 4] {
    let nodes = world.seen(0).unwrap();
    [(0, 12), (3, 15), (0, 3), (12, 15)].map(|(a, b)| (nodes[b] - nodes[a]).length())
}

/// Carries a window that is held by its title to the right at `speed` px/s for a
/// while, stops, and reports each frame with the time and where the cursor is.
fn carry(params: Params, speed: f64, hz: f64, mut each: impl FnMut(f64, Vec2, &World<u32>)) {
    let mut world = world_of(params, &[SLOT]);
    let uv = vec2(0.3, 0.03);
    let start = SLOT.at(uv);
    world.grab(0, uv, start, None, 1.0);
    for frame in 1..=(hz * 1.5) as u32 {
        let t = f64::from(frame) / hz;
        let cursor = start + vec2(t.min(0.5) * speed, 0.0);
        world.body_mut(0).unwrap().drag_to(cursor);
        world.advance(1.0 / hz);
        each(t, cursor, &world);
    }
}

#[test]
fn a_carried_window_tilts_in_depth_as_the_hand_speeds_up_and_brakes() {
    let mut lean = Vec::new();
    carry(Params::default(), 1500.0, 60.0, |t, cursor, world| {
        let [left, right, top, bottom] = edges(world);
        lean.push((t, left / right - 1.0));
        assert!((top - bottom).abs() < 1e-6, "it moves neither up nor down");
        assert_flat_and_upright(world.body(0).unwrap());
        let held = surface::eval(&world.seen(0).unwrap(), vec2(0.3, 0.03));
        assert!((held - cursor).length() < 1e-6, "it slips to {held:?}");
    });
    let between = |from: f64, to: f64| {
        let part = lean.iter().filter(|(t, _)| (from..to).contains(t));
        part.fold((f64::MAX, f64::MIN), |(min, max), (_, lean)| {
            (min.min(*lean), max.max(*lean))
        })
    };
    let (start, steady, brake) = (between(0.0, 0.3), between(0.45, 0.5), between(0.5, 0.8));
    assert!(start.0 >= 0.0 && start.1 > 0.3, "the right edge goes away");
    assert!(
        steady.0 > 0.3 && steady.1 < start.1,
        "the air holds it back"
    );
    assert!(brake.0 < -0.02, "it swings the other way");
    let rest = between(1.4, 1.6);
    assert!(rest.0.abs().max(rest.1.abs()) < 1e-3, "it hangs flat again");
}

/// How far a window is tilted to the right, in degrees.
fn tilt_in_depth(world: &World<u32>) -> f64 {
    world.body(0).unwrap().swung().x.to_degrees()
}

/// Carries a window to the right along `path`, which says where the cursor is after
/// some seconds, and returns the time and its tilt in degrees after each frame.
fn tilts(path: impl Fn(f64) -> f64, seconds: f64) -> Vec<(f64, f64)> {
    let mut world = world_with(&[SLOT]);
    let uv = vec2(0.3, 0.03);
    let start = SLOT.at(uv);
    world.grab(0, uv, start, None, 1.0);
    let frames = 1..=(seconds / FRAME) as u32;
    frames
        .map(|frame| {
            let t = f64::from(frame) * FRAME;
            let cursor = start + vec2(path(t), 0.0);
            world.body_mut(0).unwrap().drag_to(cursor);
            world.advance(FRAME);
            (t, tilt_in_depth(&world))
        })
        .collect()
}

#[test]
fn the_tilt_keeps_up_with_a_quick_hand() {
    // The way a hand moves something: 500 px in 0.3 s, gently at both ends.
    let duration = 0.3;
    let hand = |t: f64| {
        let s = (t / duration).min(1.0);
        500.0 * s.powi(3) * (10.0 - 15.0 * s + 6.0 * s * s)
    };
    let tilts = tilts(hand, 0.8);
    let most = tilts.iter().map(|(_, tilt)| *tilt).fold(0.0, f64::max);
    let begin = tilts.iter().find(|(_, tilt)| *tilt > 5.0).unwrap().0;
    let peak = tilts.iter().find(|(_, tilt)| *tilt == most).unwrap().0;
    let end = tilts.iter().rfind(|(_, tilt)| tilt.abs() > 1.0).unwrap().0;
    let limit = Params::default().swing.max_angle;
    assert!(begin < 0.08, "it only starts to tilt after {begin} s");
    assert!(most > 25.0 && most < limit, "it tilts by {most} degrees");
    assert!(
        peak < 0.21,
        "it tilts most after {peak} s, when the hand is done"
    );
    assert!(end < duration + 0.15, "it is still tilted after {end} s");
}

#[test]
fn an_uneven_mouse_does_not_shake_a_window() {
    // 125 reports a second do not fit into 60 frames, so some frames get more.
    for speed in [800.0, 2000.0] {
        let mouse = |t: f64| ((t * 125.0 + 0.37).floor() / 125.0 * speed).round();
        let steady = tilts(mouse, 2.0).split_off(60);
        let min = steady
            .iter()
            .map(|(_, tilt)| *tilt)
            .fold(f64::MAX, f64::min);
        let max = steady
            .iter()
            .map(|(_, tilt)| *tilt)
            .fold(f64::MIN, f64::max);
        assert!(min > 0.0 && max - min < 0.3 * max, "from {min} to {max}");
    }
}

#[test]
fn a_window_stretches_along_the_way_it_is_pulled() {
    let widest = |stretch: f64| {
        let mut params = Params::default();
        params.swing.stretch = stretch;
        let mut most = [0.0_f64; 2];
        carry(params, 2500.0, 60.0, |_, _, world| {
            let nodes = world.seen(0).unwrap();
            most[0] = most[0].max((nodes[3] - nodes[0]).length() / SLOT.w);
            most[1] = most[1].max((nodes[12] - nodes[0]).length() / SLOT.h);
        });
        most
    };
    let (rigid, elastic) = (widest(0.0), widest(Params::default().swing.stretch));
    assert!(elastic[0] > rigid[0] + 0.1, "{rigid:?} {elastic:?}");
    assert!(elastic[0] > 1.1, "it is wider than at rest: {elastic:?}");
    assert!(
        elastic[1] > 1.2,
        "its near edge is much longer: {elastic:?}"
    );
}

/// How far the middle of an edge is from the straight line between its corners.
/// Positive is outwards.
fn bows(world: &World<u32>) -> [f64; 4] {
    let nodes = world.seen(0).unwrap();
    let middle = surface::eval(&nodes, vec2(0.5, 0.5));
    let edges = [
        (0, 12, vec2(0.0, 0.5)),
        (3, 15, vec2(1.0, 0.5)),
        (0, 3, vec2(0.5, 0.0)),
        (12, 15, vec2(0.5, 1.0)),
    ];
    edges.map(|(a, b, uv)| {
        let across = (nodes[b] - nodes[a]).normalized().perp();
        let out = |point: Vec2| (point - nodes[a]).dot(across);
        out(surface::eval(&nodes, uv)) * -out(middle).signum()
    })
}

#[test]
fn a_window_bends_a_little_while_it_is_tilted() {
    for bend in [Params::default().swing.bend, 0.0] {
        let mut params = Params::default();
        params.swing.bend = bend;
        let mut most = [0.0_f64; 4];
        carry(params, 1500.0, 60.0, |t, _, world| {
            for (most, bow) in most.iter_mut().zip(bows(world)) {
                assert!(bow > -1e-6, "it curves inwards at {t}: {bow}");
                *most = most.max(bow);
            }
            if t > 1.4 {
                assert!(bows(world).iter().all(|bow| *bow < 0.1), "it is flat again");
            }
        });
        let expected = if bend > 0.0 { 3.0..30.0 } else { -1e-6..1e-6 };
        assert!(most.iter().all(|bow| expected.contains(bow)), "{most:?}");
    }
}

/// Sends a window to another slot, and returns how far it leans on the way, in degrees.
fn lean(params: Params, to: Rect) -> f64 {
    let mut world = world_of(params, &[SLOT]);
    world.body_mut(0).unwrap().send_to(to);
    let mut most: f64 = 0.0;
    for _ in 0..120 {
        world.advance(FRAME);
        most = most.max(world.body(0).unwrap().swung().length().to_degrees());
    }
    assert!(!world.is_awake());
    assert_eq!(world.seen(0).unwrap(), surface::flat(to), "it lies flat");
    most
}

#[test]
fn a_tile_leans_a_little_on_its_way_to_another_slot() {
    let away = SLOT.translated(vec2(800.0, 0.0));
    let most = lean(Params::default(), away);
    let in_the_hand = Params::default().swing.max_angle;
    assert!((1.0..in_the_hand * 0.5).contains(&most), "{most}");

    let mut params = Params::default();
    params.swing.tiles = 0.0;
    assert_eq!(lean(params, away), 0.0);
}

/// How much of its way a tile covers in each frame when it goes to another slot.
fn strides(send: fn(&mut Body, Rect)) -> Vec<f64> {
    let to = SLOT.translated(vec2(400.0, 0.0));
    let mut world = world_with(&[SLOT]);
    send(world.body_mut(0).unwrap(), to);
    let mut before = 0.0;
    let stride = |_| {
        world.advance(FRAME);
        let way = (world.body(0).unwrap().center().x - SLOT.center().x) / 400.0;
        way - std::mem::replace(&mut before, way)
    };
    (0..60).map(stride).collect()
}

#[test]
fn a_tile_sets_off_gently_and_never_jumps() {
    let strides = strides(Body::send_to);
    assert!(strides[0] < 0.03, "it starts with a jerk: {strides:?}");
    let most = strides.iter().copied().fold(0.0, f64::max);
    assert!(most < 0.15, "it goes too far in one frame: {strides:?}");
    let mut changes = strides.windows(2).map(|two| (two[1] - two[0]).abs());
    assert!(changes.all(|change| change < 0.07), "{strides:?}");
    assert!(strides.iter().all(|stride| *stride > -1e-9), "{strides:?}");
}

#[test]
fn a_tile_that_changes_its_mind_on_the_way_does_not_jerk() {
    let mut world = world_with(&[SLOT]);
    let mut speeds = vec![0.0];
    for frame in 0..60 {
        let to = match frame {
            0 => SLOT.translated(vec2(400.0, 0.0)),
            6 => SLOT.translated(vec2(400.0, 300.0)),
            _ => SLOT,
        };
        if [0, 6, 12].contains(&frame) {
            world.body_mut(0).unwrap().send_to(to);
        }
        world.advance(FRAME);
        speeds.push(world.body(0).unwrap().velocity().y);
    }
    let first = speeds[7] - speeds[6];
    let most = speeds.windows(2).map(|two| (two[1] - two[0]).abs());
    assert!(first < most.fold(0.0, f64::max) * 0.7, "{speeds:?}");
}

#[test]
fn a_window_keeps_up_with_a_slot_that_a_hand_moves() {
    let covered = |strides: Vec<f64>| strides[..4].iter().sum::<f64>();
    let (by_hand, alone) = (
        covered(strides(Body::follow)),
        covered(strides(Body::send_to)),
    );
    assert!(by_hand > 0.6 && by_hand > alone * 1.5, "{by_hand} {alone}");
}

#[test]
fn a_tile_goes_to_another_slot_soon_and_is_level_when_it_is_there() {
    let to = SLOT.translated(vec2(400.0, 0.0));
    for travel in [3.4, Params::default().tile.travel, 12.0] {
        let mut params = Params::default();
        params.tile.travel = travel;
        let mut world = world_of(params, &[SLOT]);
        world.body_mut(0).unwrap().send_to(to);
        let left = |world: &World<u32>| (world.body(0).unwrap().center() - to.center()).length();
        let mut time = 0.0;
        while left(&world) > 4.0 {
            world.advance(FRAME);
            time += FRAME;
            assert!(time < 0.4, "still {}px away at {travel} Hz", left(&world));
        }
        let leans = world.body(0).unwrap().swung().length().to_degrees();
        assert!(leans < 2.0, "{leans} degrees at {travel} Hz");
        if travel == Params::default().tile.travel {
            assert!((0.2..0.33).contains(&time), "it took {time} s");
        }
    }
}

#[test]
fn a_tile_that_only_gets_another_size_does_not_lean() {
    let (at, size) = (SLOT.min(), SLOT.size());
    let wider = Rect::from_min_size(at, size + vec2(600.0, 0.0));
    let middle = Rect::from_center_size(SLOT.center(), size * 0.5);
    for to in [wider, middle] {
        let most = lean(Params::default(), to);
        assert!(most < 1e-6, "{most}");
    }
}

#[test]
fn a_window_that_must_not_tilt_stays_flat() {
    let mut params = Params::default();
    params.swing.max_angle = 0.0;
    carry(params, 4000.0, 60.0, |_, _, world| {
        assert_eq!(world.seen(0).unwrap(), *world.body(0).unwrap().nodes());
    });
}

#[test]
fn the_swing_does_not_depend_on_the_refresh_rate() {
    let swing = |hz: f64| {
        let mut samples = Vec::new();
        carry(Params::default(), 1500.0, hz, |t, _, world| {
            if (t * 10.0).fract() < 1e-6 || (t * 10.0).fract() > 1.0 - 1e-6 {
                samples.push(world.seen(0).unwrap());
            }
        });
        samples
    };
    let reference = swing(60.0);
    assert_eq!(reference.len(), 15);
    for hz in [120.0, 240.0] {
        for (a, b) in reference.iter().zip(swing(hz)) {
            for (a, b) in a.iter().zip(&b) {
                let error = (*a - *b).length();
                assert!(error < 3.0, "{error}px apart at {hz} Hz");
            }
        }
    }
}

#[test]
fn however_it_is_let_go_a_window_lands_flat() {
    let mut world = world_with(&[SLOT]);
    let uv = vec2(0.9, 0.05);
    let start = SLOT.at(uv);
    world.grab(0, uv, start, None, 0.7);
    for frame in 1..=20 {
        let cursor = start + vec2(f64::from(frame) * 40.0, f64::from(frame) * 15.0);
        world.body_mut(0).unwrap().drag_to(cursor);
        world.advance(FRAME);
    }
    let [left, right, ..] = edges(&world);
    assert!(left / right > 1.05, "it is still tilted in the hand");
    world.body_mut(0).unwrap().send_to(SLOT);
    let mut landed = false;
    for _ in 0..120 {
        landed |= !world.advance(FRAME).is_empty();
        if landed {
            let [left, right, ..] = edges(&world);
            assert!((left / right - 1.0).abs() < 0.01, "{left} {right}");
        }
    }
    assert!(landed && !world.is_awake());
    assert_eq!(world.seen(0).unwrap(), surface::flat(SLOT));
}

const NEIGHBOUR: Rect = Rect::new(810.0, 80.0, 500.0, 420.0);

/// Lets a window that hangs still 200px off its slot fall into it, next to a
/// neighbour, and reports each frame.
fn drop_into_slot(params: Params, mut each: impl FnMut(&World<u32>, &[(u32, Event)])) {
    let mut world = world_of(params, &[SLOT, NEIGHBOUR]);
    let uv = vec2(0.5, 0.1);
    let start = SLOT.at(uv);
    world.grab(0, uv, start, None, 0.7);
    world.body_mut(0).unwrap().drag_to(start - vec2(200.0, 0.0));
    run(&mut world, 4.0);
    world.body_mut(0).unwrap().send_to(SLOT);
    for _ in 0..180 {
        let events = world.advance(FRAME);
        each(&world, &events);
    }
    assert!(!world.is_awake());
    assert_eq!(*world.body(0).unwrap().nodes(), surface::flat(SLOT));
}

#[test]
fn a_dropped_window_slams_into_its_slot_instead_of_braking() {
    for params in [Params::default(), soft()] {
        let mut before = 0.0;
        let mut hit = None;
        drop_into_slot(params, |world, events| {
            let body = world.body(0).unwrap();
            let speed = body.velocity().length();
            if let Some((_, Event::Impact(impact))) = events.first() {
                let error = (body.center() - SLOT.center()).length();
                assert!(error < 40.0, "it hit {error}px beside its slot");
                assert!(impact.direction.x > 0.9);
                hit = Some(before);
            } else if hit.is_none() {
                assert!(speed > before, "braked from {before} to {speed}px/s");
            }
            before = speed;
        });
        let speed = hit.expect("it must hit");
        assert!(speed > 1500.0, "only {speed}px/s fast");
    }
}

#[test]
fn a_hard_window_stops_dead_where_it_lands_and_nothing_swings_back() {
    let mut landed = false;
    let mut furthest = [f64::MIN; 2];
    let mut jolt = 0.0_f64;
    drop_into_slot(Params::default(), |world, events| {
        landed |= !events.is_empty();
        let moved = |id, slot: Rect| world.body(id).unwrap().center().x - slot.center().x;
        furthest[0] = furthest[0].max(moved(0, SLOT));
        furthest[1] = furthest[1].max(-moved(1, NEIGHBOUR));
        jolt = jolt.max(moved(1, NEIGHBOUR));
    });
    assert!(landed);
    assert!(furthest[0] < 1.0, "went {}px too far", furthest[0]);
    assert!(furthest[1] < 0.1, "swung back by {}px", furthest[1]);
    assert!((5.0..40.0).contains(&jolt), "neighbour moved by {jolt}px");
}

#[test]
fn an_impact_squashes_a_soft_window_and_jolts_its_neighbour() {
    let mut shape = Vec2::ZERO;
    let mut wobbles = 0;
    let mut was_wide = false;
    let mut jolt = 0.0_f64;
    let mut glow = [0.0_f64; 2];
    let mut hit = false;
    drop_into_slot(soft(), |world, events| {
        hit |= !events.is_empty();
        if !hit {
            assert_eq!(world.body(0).unwrap().glow(), 0.0);
            return;
        }
        for (id, glow) in (0..).zip(&mut glow) {
            *glow = glow.max(world.body(id).unwrap().glow());
        }
        let nodes = world.body(0).unwrap().nodes();
        let width = nodes[3].x - nodes[0].x - SLOT.w;
        let height = nodes[12].y - nodes[0].y - SLOT.h;
        shape = vec2(shape.x.min(width), shape.y.max(height));
        if (width > 0.0) != was_wide {
            was_wide = !was_wide;
            wobbles += 1;
        }
        let neighbour = world.body(1).unwrap();
        let moved = neighbour.center() - NEIGHBOUR.center();
        jolt = jolt.max(moved.x);
    });
    assert!(shape.x < -15.0, "squashed by {}px only", shape.x);
    assert!(shape.y > 3.0, "it should bulge, but by {}px", shape.y);
    assert!(wobbles >= 4, "wobbled {wobbles} times");
    assert!((5.0..60.0).contains(&jolt), "neighbour moved by {jolt}px");
    assert!(glow[0] > glow[1] && glow[1] > 0.2, "glowed {glow:?}");
}

#[test]
fn a_faster_throw_arrives_sooner_and_hits_harder() {
    let throw = |speed: f64| {
        let mut world = world_with(&[Rect::new(0.0, 0.0, 400.0, 400.0)]);
        world.grab(0, vec2(0.5, 0.5), vec2(200.0, 200.0), None, 1.0);
        world.advance(FRAME);
        let body = world.body_mut(0).unwrap();
        body.set_velocity(vec2(speed, 0.0));
        body.send_to(Rect::new(700.0, 0.0, 400.0, 400.0));
        for frame in 0..60 {
            if let Some((_, Event::Impact(impact))) = world.advance(FRAME).first() {
                return (frame, impact.speed);
            }
        }
        panic!("never arrived");
    };
    let (slow, fast) = (throw(1000.0), throw(6000.0));
    assert!(fast.0 < slow.0 && fast.1 > slow.1, "{slow:?} {fast:?}");
}

#[test]
fn a_thrown_window_hits_its_slot_and_shakes_the_others_from_near_to_far() {
    let near = Rect::new(820.0, 0.0, 380.0, 400.0);
    let far = Rect::new(1210.0, 0.0, 380.0, 400.0);
    let slot = Rect::new(400.0, 0.0, 400.0, 400.0);
    let mut world = world_with(&[Rect::new(0.0, 0.0, 400.0, 400.0), near, far]);

    world.grab(0, vec2(0.5, 0.5), vec2(200.0, 200.0), None, 1.0);
    world.advance(FRAME);
    let body = world.body_mut(0).unwrap();
    body.set_velocity(vec2(2500.0, 0.0));
    body.send_to(slot);

    let mut first_moved = [None::<u32>; 3];
    let mut impacts = 0;
    for frame in 0..180 {
        let events = world.advance(FRAME);
        impacts += events
            .iter()
            .filter(|(id, e)| *id == 0 && matches!(e, Event::Impact(_)))
            .count();
        for id in [1, 2] {
            let body = world.body(id).unwrap();
            if first_moved[id as usize].is_none() && body.velocity().length() > 1.0 {
                assert!(body.velocity().x > 0.0, "pushed away from the impact");
                first_moved[id as usize] = Some(frame);
            }
        }
    }
    assert_eq!(impacts, 1);
    let (near_at, far_at) = (first_moved[1].unwrap(), first_moved[2].unwrap());
    assert!(near_at < far_at, "near {near_at}, far {far_at}");
    assert!(!world.is_awake(), "everything returns to rest");
    assert_eq!(*world.body(2).unwrap().nodes(), surface::flat(far));
}

#[test]
fn putting_a_window_down_gently_shakes_nothing() {
    let other = Rect::new(820.0, 80.0, 300.0, 420.0);
    let mut world = world_with(&[SLOT, other]);
    world.grab(0, vec2(0.5, 0.1), SLOT.at(vec2(0.5, 0.1)), None, 1.0);
    run(&mut world, 1.0);
    world.body_mut(0).unwrap().send_to(SLOT);
    for _ in 0..180 {
        let events = world.advance(FRAME);
        assert!(events.is_empty(), "{events:?}");
        assert_eq!(*world.body(1).unwrap().nodes(), surface::flat(other));
    }
}

#[test]
fn hidden_windows_ignore_shocks() {
    let mut world = world_with(&[SLOT, Rect::new(820.0, 80.0, 300.0, 420.0)]);
    world.body_mut(1).unwrap().tangible = false;
    world.shock(
        0,
        Impact {
            slot: SLOT,
            direction: vec2(1.0, 0.0),
            speed: 5000.0,
        },
    );
    run(&mut world, 0.2);
    assert!(!world.body(1).unwrap().is_awake());
}

#[test]
fn a_thrown_hard_window_stops_at_the_edge_unless_it_may_bounce() {
    let bounds = Rect::new(0.0, 0.0, 1600.0, 900.0);
    for bounce in [0.0, 0.6] {
        let mut params = Params::default();
        params.throw.bounce = bounce;
        let mut world = world_of(params, &[Rect::new(1000.0, 300.0, 400.0, 300.0)]);
        let body = world.body_mut(0).unwrap();
        body.set_velocity(vec2(4000.0, 0.0));
        body.glide(bounds);
        let mut hits = 0;
        let mut back = 0.0_f64;
        for _ in 0..300 {
            for (_, event) in world.advance(FRAME) {
                hits += i32::from(matches!(event, Event::Bounce(_)));
            }
            let body = world.body(0).unwrap();
            assert_flat_and_upright(body);
            assert!(body.nodes()[15].x < 1600.001, "it is over the edge");
            back = back.min(body.velocity().x);
        }
        assert!(!world.is_awake());
        let right = world.body(0).unwrap().nodes()[15].x;
        if bounce == 0.0 {
            assert_eq!((hits, back, right), (1, 0.0, 1600.0));
        } else {
            assert!(back < -1500.0 && right < 1400.0, "{back}px/s, {right}px");
        }
    }
}

#[test]
fn a_hard_window_thrown_from_beyond_the_edge_comes_back_without_a_jump() {
    let mut world = world_with(&[Rect::new(1400.0, 300.0, 400.0, 300.0)]);
    let body = world.body_mut(0).unwrap();
    body.set_velocity(vec2(3000.0, 1500.0));
    body.glide(Rect::new(0.0, 0.0, 1600.0, 900.0));
    let mut before = world.body(0).unwrap().center();
    for _ in 0..180 {
        world.advance(FRAME);
        let center = world.body(0).unwrap().center();
        let step = (center.x - before.x).abs();
        assert!(step < 80.0, "jumped by {step}px");
        before = center;
    }
    assert!(!world.is_awake());
    assert_eq!(world.body(0).unwrap().nodes()[15].x, 1600.0);
}

#[test]
fn a_thrown_soft_window_bounces_and_stays_on_screen() {
    let bounds = Rect::new(0.0, 0.0, 1600.0, 900.0);
    let mut world = world_of(soft(), &[Rect::new(1000.0, 300.0, 400.0, 300.0)]);
    let body = world.body_mut(0).unwrap();
    body.set_velocity(vec2(4000.0, -2600.0));
    body.glide(bounds);

    let mut turned_back = false;
    let mut squashed = 0.0_f64;
    let mut rest = None;
    let mut bounces = Vec::new();
    for frame in 0..600 {
        for (_, event) in world.advance(FRAME) {
            match event {
                Event::CameToRest(slot) => rest = Some(slot),
                Event::Bounce(impact) => bounces.push((frame, impact)),
                Event::Impact(_) => panic!("it is nowhere near a slot"),
            }
        }
        let body = world.body(0).unwrap();
        turned_back |= body.velocity().x < -50.0;
        squashed = squashed.max(deformation(body));
        for node in body.nodes() {
            assert!(node.x > -1.0 && node.x < 1601.0 && node.y > -1.0 && node.y < 901.0);
        }
    }
    assert!(turned_back, "it should bounce off the right edge");
    assert!(squashed > 10.0, "and flatten against it, but {squashed}px");
    assert!((2..8).contains(&bounces.len()), "{bounces:?}");
    let again = |pair: &[(i32, Impact)]| pair[0].1.direction == pair[1].1.direction;
    assert!(!bounces.windows(2).any(again), "one hit is one bounce");
    let (first, last) = (bounces[0].1, bounces[bounces.len() - 1].1);
    assert!(first.speed > last.speed, "it gets slower");
    let rest = rest.expect("it should come to rest");
    assert!(!world.is_awake());
    assert_eq!(*world.body(0).unwrap().nodes(), surface::flat(rest));
    assert_eq!(rest, rest.moved_inside(bounds));
}

#[test]
fn motion_does_not_depend_on_the_refresh_rate() {
    let trajectory = |hz: f64| {
        let mut world = world_of(soft(), &[SLOT]);
        let uv = vec2(0.2, 0.1);
        let start = SLOT.at(uv);
        world.grab(0, uv, start, None, 0.7);
        let mut samples = Vec::new();
        for frame in 1..=(hz as u32) {
            let t = f64::from(frame) / hz;
            let cursor = start + vec2((t * 6.0).sin() * 350.0, 0.0);
            world.body_mut(0).unwrap().drag_to(cursor);
            world.advance(1.0 / hz);
            if frame % (hz as u32 / 12) == 0 {
                samples.push(world.body(0).unwrap().center());
            }
        }
        samples
    };
    let reference = trajectory(60.0);
    for hz in [120.0, 144.0, 240.0] {
        for (a, b) in reference.iter().zip(trajectory(hz)) {
            let error = (*a - b).length();
            assert!(error < 8.0, "{error}px apart at {hz} Hz");
        }
    }
}

/// No input and no configuration may produce a runaway or a tangled mesh.
#[test]
fn abuse_does_not_break_the_simulation() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1_u64 << 53) as f64
    };
    let extreme = |s: &str| toml::from_str::<Params>(s).unwrap();
    let configs = [
        Params::default(),
        soft(),
        extreme("[hold]\nrotate = true\n[throw]\nbounce = 1"),
        extreme(
            "[swing]\nweight = 0\nair-drag = 1e9\nstretch = 1e9\nfrequency = 1e9\ndamping = 0\nmax-angle = 1e9\ndistance = 0",
        ),
        extreme(
            "[jelly]\nfrequency = 1e9\ndamping = 0\nmax-stretch = 9\n[tile]\nfrequency = 1e9\ntravel = 1e9",
        ),
        extreme(
            "[jelly]\nfrequency = -4\ndamping = 1e9\nmax-stretch = 0.3\n[hold]\nrotate = true\ngravity = 1e12\ngrip = 0\nupright = 1e9",
        ),
        extreme(
            "[impact]\nstrength = 1e9\ntransfer = 50\n[throw]\nbounce = 90\nfriction = 0\n[hold]\nzoom = 0",
        ),
    ];
    for params in configs {
        let mut world = World::new(params);
        for id in 0..4 {
            world.insert(id, Body::new(SLOT, 0.8));
        }
        for frame in 0..4000 {
            let id = (random() * 4.0) as u32;
            let point = vec2(random() * 3200.0 - 800.0, random() * 1800.0 - 400.0);
            let size = vec2(1.0 + random() * 1600.0, 1.0 + random() * 900.0);
            let body = world.body_mut(id).unwrap();
            match (random() * 9.0) as u32 {
                0 => body.send_to(Rect::from_min_size(point, size)),
                1 => body.glide(Rect::new(0.0, 0.0, 1600.0, 900.0)),
                2 => body.set_velocity(point * 100.0),
                3 => body.tear(),
                4 => {
                    let slot = (random() < 0.5).then_some(SLOT);
                    world.grab(id, vec2(random(), random()), point, slot, 0.5);
                }
                _ => body.drag_to(point),
            }
            world.advance(random() * 0.08);
            for id in 0..4 {
                let body = world.body(id).unwrap();
                for node in body.nodes().iter().chain(&world.seen(id).unwrap()) {
                    assert!(node.is_finite(), "frame {frame}: {node:?}");
                    assert!(node.length() < 1e5, "frame {frame}: {node:?}");
                }
            }
        }
    }
}

#[test]
fn a_body_that_is_shifted_goes_on_with_what_it_was_doing() {
    let slot = Rect::new(100.0, 100.0, 400.0, 300.0);
    let way = vec2(1680.0, -980.0);
    let params = Params::default();
    for doing in ["travel", "hold", "cling", "fall", "glide"] {
        let mut bodies = [Body::new(slot, 1.0), Body::new(slot, 1.0)];
        for body in &mut bodies {
            body.teleport(slot);
            match doing {
                "travel" => body.send_to(slot.translated(vec2(300.0, 0.0))),
                "hold" | "fall" => body.grab(vec2(0.2, 0.3), slot.center(), None, 0.9, &params),
                "cling" => body.grab(vec2(0.2, 0.3), slot.center(), Some(slot), 0.9, &params),
                _ => {
                    body.set_velocity(vec2(2000.0, 300.0));
                    body.glide(Rect::new(0.0, 0.0, 1600.0, 900.0));
                }
            }
        }
        let mut worlds = bodies.map(|body| {
            let mut world = World::new(params.clone());
            world.insert(1, body);
            for _ in 0..4 {
                world.advance(FRAME);
            }
            world
        });
        if doing == "fall" {
            for world in &mut worlds {
                world.body_mut(1).unwrap().send_to(slot);
                world.advance(FRAME);
            }
        }
        worlds[1].body_mut(1).unwrap().shift(way);
        for frame in 0..90 {
            let [there, shifted] = [0, 1].map(|i| worlds[i].seen(1).unwrap());
            for (a, b) in there.iter().zip(&shifted) {
                let off = (*a + way - *b).length();
                assert!(off < 1e-6, "{doing}: off by {off} in frame {frame}");
            }
            for world in &mut worlds {
                world.advance(FRAME);
            }
        }
    }
}
