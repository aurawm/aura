use super::slide::RISE;
use super::view::{GRID, SWIPE};
use super::*;
use crate::config::FullscreenKind::{Pseudo, Real};
use crate::physics::surface;

const SCREEN: Rect = Rect::new(0.0, 0.0, 1600.0, 900.0);
const FRAME: f64 = 1.0 / 60.0;
/// Whatever corner is closest.
const CORNER: Edges = [None, None];

/// A shell with a hand to move the mouse and a clock.
struct Desk {
    shell: Shell,
    cursor: Vec2,
    now: f64,
}

impl Desk {
    fn new(windows: usize) -> Self {
        Self::configured(&Config::default(), windows)
    }

    /// Whether the others show where a carried tile would land is up to the user.
    fn with_preview(preview: bool, windows: usize) -> Self {
        let mut config = Config::default();
        config.layout.drop_preview = preview;
        Self::configured(&config, windows)
    }

    fn configured(config: &Config, windows: usize) -> Self {
        let mut shell = Shell::new(config);
        shell.add_screen("A".into(), SCREEN);
        for _ in 0..windows {
            shell.open(shell.active_cell(), None);
        }
        let mut desk = Self {
            shell,
            cursor: Vec2::ZERO,
            now: 100.0,
        };
        desk.wait(2.0);
        desk
    }

    /// The same in the last cell on that side, from which there is no going on.
    fn at_the_end(side: Side, windows: usize) -> Self {
        let mut desk = Self::new(0);
        while desk.shell.look_side(side) {}
        for _ in 0..windows {
            desk.open(None);
        }
        desk.wait(2.0);
        desk
    }

    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds / FRAME).ceil() as u32 {
            self.now += FRAME;
            self.shell.tick(FRAME, self.now);
        }
    }

    /// Opens a window in front of the user, floating if it comes with a size.
    fn open(&mut self, size: Option<Vec2>) -> WindowId {
        let position = vec2(0.5, 0.5);
        let floating = size.map(|size| Floating {
            size,
            spot: Spot::Share(position),
        });
        self.shell.open(self.shell.active_cell(), floating)
    }

    fn grab(&mut self, id: u32, uv: Vec2) {
        self.cursor = self.slot(id).at(uv);
        self.shell.begin_drag(WindowId(id), self.cursor, self.now);
    }

    fn move_to(&mut self, point: Vec2, seconds: f64) {
        let start = self.cursor;
        let frames = (seconds / FRAME).ceil();
        for frame in 1..=frames as u32 {
            self.cursor = start.lerp(point, f64::from(frame) / frames);
            self.shell.pointer_moved(self.cursor);
            self.shell.drag_to(self.cursor, self.now);
            self.wait(FRAME);
        }
    }

    fn slot(&self, id: u32) -> Rect {
        self.shell.window(WindowId(id)).unwrap().slot()
    }

    fn slots(&self) -> Vec<Rect> {
        self.shell.windows.values().map(|w| w.slot).collect()
    }

    fn tabs(&self, id: u32) -> Vec<u32> {
        let window = self.shell.window(WindowId(id)).unwrap();
        window.tabs().iter().map(|id| id.0).collect()
    }

    /// The windows on screen, tabs behind others left out.
    fn shown(&self) -> Vec<u32> {
        let windows = self.shell.windows.iter();
        let shown = windows.filter(|(_, w)| w.is_visible() && w.closing.is_none());
        shown.map(|(id, _)| id.0).collect()
    }

    /// Where a window can actually be seen.
    fn seen(&self, id: u32) -> Rect {
        self.shell.body(WindowId(id)).unwrap().upright_rect()
    }

    fn assert_at_rest(&self) {
        assert!(!self.shell.is_animating());
        for (id, window) in &self.shell.windows {
            let nodes = self.shell.body(*id).unwrap().nodes();
            assert_eq!(*nodes, surface::flat(window.slot), "{id:?}");
            assert_eq!(self.shell.seen(*id).unwrap(), *nodes, "{id:?}");
            assert_eq!(window.opacity(), 1.0, "{id:?}");
        }
    }
}

const LEFT: Rect = Rect::new(10.0, 10.0, 785.0, 880.0);
const RIGHT: Rect = Rect::new(805.0, 10.0, 785.0, 880.0);

#[test]
fn windows_tile_and_come_to_rest() {
    let desk = Desk::new(2);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
    desk.assert_at_rest();
}

#[test]
fn a_client_is_told_the_size_it_will_actually_get() {
    for among_tabs in [false, true] {
        for floating in [None, Some(vec2(300.0, 200.0))] {
            for fullscreen in [None, Some(Pseudo), Some(Real)] {
                let mut desk = Desk::new(4);
                if among_tabs {
                    desk.shell.join_side(Side::Left);
                }
                let floats = floating.is_some();
                let promised =
                    desk.shell
                        .contents_for_new(desk.shell.active_cell(), None, floats, fullscreen);
                let id = desk.open(floating);
                desk.shell.set_fullscreen(id, fullscreen);
                let tabs = if among_tabs && !floats { 3 } else { 0 };
                assert_eq!(desk.tabs(id.0).len(), tabs);
                match (floats, fullscreen) {
                    (true, None) => assert_eq!(promised, None, "it can choose"),
                    _ => assert_eq!(promised, desk.shell.contents(id), "{fullscreen:?}"),
                }
            }
        }
    }
}

#[test]
fn contents_are_inside_the_border_and_below_the_tabs() {
    let mut desk = Desk::new(2);
    let contents = |desk: &Desk| desk.shell.contents(WindowId(2)).unwrap();
    assert_eq!(desk.slot(2), RIGHT);
    assert_eq!(contents(&desk), Rect::new(807.0, 12.0, 781.0, 876.0));

    desk.shell.join_side(Side::Left);
    let all = desk.shell.tiling_area(0);
    assert_eq!(desk.slot(2), all);
    assert_eq!(contents(&desk), Rect::new(12.0, 38.0, 1576.0, 850.0));

    desk.shell.set_fullscreen(WindowId(2), Some(Pseudo));
    assert_eq!(contents(&desk), Rect::new(12.0, 38.0, 1576.0, 850.0));
    desk.shell.set_fullscreen(WindowId(2), Some(Real));
    assert_eq!(contents(&desk), SCREEN);

    let size = desk.shell.with_border(vec2(300.0, 200.0));
    let id = desk.open(Some(size));
    assert_eq!(desk.shell.contents(id).unwrap().size(), vec2(300.0, 200.0));
    let room = desk.shell.room_on(0).unwrap();
    assert_eq!(room, Rect::new(2.0, 2.0, 1596.0, 896.0));
}

#[test]
fn a_small_tug_stretches_a_tile_but_moves_nothing() {
    let mut desk = Desk::new(2);
    desk.grab(1, vec2(0.5, 0.1));
    desk.move_to(desk.cursor + vec2(40.0, 0.0), 0.3);
    assert!(desk.shell.body(WindowId(1)).unwrap().is_held());
    assert!(desk.shell.body(LANDING_SPOT).is_none());
    desk.shell.end_drag(desk.now);
    desk.wait(2.0);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
    desk.assert_at_rest();
}

#[test]
fn others_make_room_where_a_carried_tile_would_land() {
    let mut desk = Desk::with_preview(true, 2);
    desk.grab(1, vec2(0.5, 0.1));
    desk.move_to(desk.cursor + vec2(100.0, 50.0), 0.3);
    desk.wait(0.5);
    assert_eq!(desk.slot(2), RIGHT, "the spot it came from stays reserved");

    desk.move_to(vec2(1450.0, 450.0), 0.4);
    desk.wait(1.0);
    assert_eq!(desk.slot(2), LEFT, "window 2 moved over");
    let outline = desk.shell.body(LANDING_SPOT).unwrap().upright_rect();
    assert!((outline.center() - RIGHT.center()).length() < 1.0);

    desk.shell.end_drag(desk.now);
    assert_eq!(desk.slots(), [RIGHT, LEFT]);
    assert!(desk.shell.body(LANDING_SPOT).is_none());
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn changing_your_mind_restores_the_layout() {
    for preview in [false, true] {
        let mut desk = Desk::with_preview(preview, 4);
        desk.shell.focus(WindowId(1));
        desk.shell.resize_side(Side::Left, KEY_STEP);
        let before = desk.slots();
        for id in 1..=4 {
            desk.grab(id, vec2(0.4, 0.4));
            let home = desk.cursor;
            desk.move_to(vec2(1500.0, 100.0), 0.3);
            desk.move_to(vec2(100.0, 800.0), 0.3);
            desk.wait(0.2);
            desk.move_to(home + vec2(30.0, -40.0), 0.3);
            desk.wait(0.2);
            desk.shell.end_drag(desk.now);
            assert_eq!(desk.slots(), before, "window {id}, preview {preview}");
        }
    }
}

#[test]
fn a_dropped_tile_divides_the_one_under_the_cursor() {
    // 1 on the left; 2 above 3 on the right. Without 1 these two are as wide as the
    // screen, so it lands beside one of them, also where it has been before.
    let (upper, lower) = (10.0, 455.0);
    for preview in [false, true] {
        for (point, corner) in [
            (vec2(30.0, 100.0), vec2(LEFT.x, upper)),
            (vec2(790.0, 400.0), vec2(LEFT.x, upper)),
            (vec2(810.0, 30.0), vec2(RIGHT.x, upper)),
            (vec2(1590.0, 440.0), vec2(RIGHT.x, upper)),
            (vec2(400.0, 890.0), vec2(LEFT.x, lower)),
            (SCREEN.center() + vec2(1.0, 10.0), vec2(RIGHT.x, lower)),
        ] {
            let mut desk = Desk::with_preview(preview, 3);
            desk.grab(1, vec2(0.5, 0.5));
            desk.move_to(point, 0.4);
            desk.wait(0.3);
            desk.shell.end_drag(desk.now);
            let expected = Rect::from_min_size(corner, vec2(785.0, 435.0));
            assert_eq!(desk.slot(1), expected, "at {point:?}, preview {preview}");
            assert!(desk.tabs(1).is_empty());
            desk.wait(2.0);
            desk.assert_at_rest();
        }
    }
}

#[test]
fn a_new_window_opens_on_the_side_of_the_cursor() {
    for (pointer, first) in [(vec2(100.0, 800.0), true), (vec2(1500.0, 20.0), false)] {
        let mut desk = Desk::new(1);
        desk.shell.pointer_moved(pointer);
        desk.open(None);
        let expected = if first { [RIGHT, LEFT] } else { [LEFT, RIGHT] };
        assert_eq!(desk.slots(), expected);

        // It divides the focused one, even if the cursor is over the other one.
        desk.shell
            .pointer_moved(vec2(expected[0].center().x, pointer.y));
        desk.open(None);
        assert_eq!(desk.slot(1), expected[0]);
        assert_eq!(desk.slot(3).x, expected[1].x);
        assert_eq!(desk.slot(3).y < desk.slot(2).y, pointer.y < 450.0);
    }

    // Where there is no focused tile it is the one under the cursor that counts.
    let mut desk = Desk::new(2);
    let floating = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.pointer_moved(LEFT.at(vec2(0.5, 0.2)));
    assert_eq!(desk.shell.focused(), Some(floating));
    desk.open(None);
    assert_eq!(desk.slot(2), RIGHT);
    assert_eq!(desk.slot(4), Rect::new(10.0, 10.0, 785.0, 435.0));

    // That goes for windows that are sent somewhere else, and for floating ones that
    // become tiles.
    desk.shell.focus(WindowId(4));
    desk.shell.send_to(3);
    desk.shell.focus(WindowId(2));
    desk.shell.send_to(3);
    desk.shell.switch_to(3);
    assert_eq!([desk.slot(2), desk.slot(4)], [LEFT, RIGHT]);
    desk.shell.switch_to(0);
    desk.shell.pointer_moved(SCREEN.at(vec2(0.9, 0.5)));
    desk.shell.toggle_floating(floating);
    assert_eq!([desk.slot(1), desk.slot(3)], [LEFT, RIGHT]);
}

#[test]
fn without_a_preview_the_others_close_the_gap_and_wait() {
    let mut desk = Desk::new(3);
    let before = desk.slots();
    desk.grab(1, vec2(0.5, 0.1));
    desk.move_to(desk.cursor + vec2(100.0, 50.0), 0.3);
    desk.wait(0.5);
    let closed = desk.slots();
    assert_ne!(closed[1..], before[1..], "they take the space");
    // Across all of them, with stops at an edge and in the middle of a tile.
    for (x, y) in [
        (1500.0, 450.0),
        (1200.0, 850.0),
        (800.0, 225.0),
        (30.0, 450.0),
    ] {
        desk.move_to(vec2(x, y), 0.4);
        desk.wait(0.5);
        assert_eq!(desk.slots()[1..], closed[1..], "at {x}, {y}");
        assert!(desk.shell.body(LANDING_SPOT).is_none(), "at {x}, {y}");
        assert!(!desk.shell.is_landing_among_tabs(), "at {x}, {y}");
        assert!([2, 3].iter().all(|id| desk.tabs(*id).is_empty()));
    }
    desk.move_to(vec2(1580.0, 225.0), 0.4);
    desk.wait(0.5);
    desk.shell.end_drag(desk.now);
    assert_ne!(desk.slots()[1..], closed[1..], "now they make room");
    assert!(desk.slot(1).x > 700.0, "it is on the right");
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn a_tile_lands_in_the_same_place_with_and_without_a_preview() {
    let mut different = Vec::new();
    for y in 0..12 {
        for x in 0..20 {
            let point = vec2(15.0, 15.0) + vec2(f64::from(x) * 82.0, f64::from(y) * 78.0);
            let drop = |preview: bool| {
                let mut desk = Desk::with_preview(preview, 4);
                desk.grab(2, vec2(0.5, 0.2));
                desk.move_to(point, 0.4);
                desk.wait(0.3);
                desk.shell.end_drag(desk.now);
                (
                    desk.slots(),
                    (1..=4).map(|id| desk.tabs(id)).collect::<Vec<_>>(),
                )
            };
            if drop(false) != drop(true) {
                different.push(point);
            }
        }
    }
    assert!(different.is_empty(), "{different:?}");
}

#[test]
fn a_preview_holds_still_as_long_as_the_cursor_does() {
    for windows in [4, 8] {
        let mut restless = Vec::new();
        let mut desk = Desk::with_preview(true, windows);
        desk.shell.join_side(Side::Left);
        desk.wait(1.0);
        desk.grab(1, vec2(0.5, 0.2));
        // Down through all tiles, close enough to hit any narrow band.
        for x in [90.0, 400.0, 800.0, 1000.0, 1250.0, 1500.0] {
            for y in (12..888).step_by(6) {
                let point = vec2(x, f64::from(y));
                desk.move_to(point, 0.05);
                desk.wait(0.15);
                let shown = desk.shell.previewed().cloned();
                for _ in 0..15 {
                    desk.wait(FRAME);
                    if desk.shell.previewed() != shown.as_ref() {
                        restless.push(point);
                        break;
                    }
                }
            }
        }
        assert!(restless.is_empty(), "{windows} windows: {restless:?}");
    }
}

#[test]
fn passing_quickly_over_tiles_does_not_stir_them_up() {
    let mut desk = Desk::with_preview(true, 4);
    desk.grab(1, vec2(0.9, 0.5));
    desk.move_to(desk.cursor + vec2(-80.0, 0.0), 0.2);
    let before = desk.slots();
    let crossing = desk.cursor + vec2(850.0, 0.0);
    let start = desk.cursor;
    for frame in 1..=10 {
        desk.move_to(start.lerp(crossing, f64::from(frame) / 10.0), FRAME);
        assert_eq!(desk.slots(), before, "frame {frame}");
    }
}

#[test]
fn a_thrown_tile_lands_where_it_was_headed() {
    let mut desk = Desk::new(3);
    // 1 on the left; 2 above 3 on the right. Flick 1 to the right, letting go
    // long before the cursor gets there.
    desk.grab(1, vec2(0.5, 0.2));
    desk.move_to(vec2(720.0, 300.0), 0.12);
    assert!(desk.cursor.x < LEFT.max().x);
    desk.shell.end_drag(desk.now);
    let headed = vec2(1250.0, 490.0);
    assert!(
        desk.slot(1).contains(headed),
        "landed at {:?}",
        desk.slot(1)
    );
    let body = desk.shell.body(WindowId(1)).unwrap();
    assert!(
        body.velocity().x > 900.0,
        "and flies there under its own momentum"
    );
    desk.wait(2.5);
    desk.assert_at_rest();
}

#[test]
fn a_hard_throw_ends_at_the_edge_of_the_screen() {
    for (to, x) in [(vec2(780.0, 300.0), RIGHT.x), (vec2(20.0, 300.0), LEFT.x)] {
        let mut desk = Desk::new(3);
        desk.grab(1, vec2(0.5, 0.33));
        desk.move_to(to, 0.05);
        desk.shell.end_drag(desk.now);
        assert_eq!(desk.slot(1), Rect::new(x, 10.0, 785.0, 435.0));
        desk.wait(2.5);
        desk.assert_at_rest();
    }
}

#[test]
fn a_floating_window_glides_when_thrown_and_can_be_caught() {
    let mut desk = Desk::new(1);
    let id = desk.open(Some(vec2(400.0, 300.0)));
    desk.wait(2.0);
    desk.grab(id.0, vec2(0.5, 0.1));
    let start = desk.slot(id.0);
    desk.move_to(desk.cursor + vec2(-300.0, 0.0), 0.15);
    desk.shell.end_drag(desk.now);
    desk.wait(0.1);
    let flying = desk.slot(id.0);
    assert!(flying.x < start.x - 320.0, "keeps going after release");
    assert_eq!(desk.shell.window_at(flying.center()), Some(id));

    desk.grab(id.0, vec2(0.5, 0.5));
    assert!(desk.shell.is_dragging(id));
    desk.wait(0.2);
    desk.shell.end_drag(desk.now);
    desk.wait(3.0);
    desk.assert_at_rest();
    assert_eq!(desk.slot(1), SCREEN.inset(10.0), "the tile never noticed");
}

#[test]
fn a_floating_window_keeps_its_size_in_the_hand() {
    let mut desk = Desk::new(1);
    let id = desk.open(Some(vec2(400.0, 300.0)));
    desk.wait(2.0);
    let start = desk.slot(id.0);
    let way = vec2(-200.0, 100.0);
    let assert_seen_at = |desk: &Desk, rect: Rect| {
        let seen = desk.shell.seen(id).unwrap();
        for (node, home) in seen.iter().zip(&surface::flat(rect)) {
            assert!(
                (*node - *home).length() < 0.5,
                "{node:?} is not at {home:?}"
            );
        }
    };

    desk.grab(id.0, vec2(0.2, 0.1));
    desk.wait(1.0);
    assert_seen_at(&desk, start);

    desk.move_to(desk.cursor + way, 0.2);
    let tilt = desk.shell.body(id).unwrap().swung();
    assert!(tilt.length() > 0.1, "it still tilts on the way: {tilt:?}");

    desk.wait(1.0);
    assert_seen_at(&desk, start.translated(way));
    desk.shell.end_drag(desk.now);
    desk.wait(1.0);
    assert_eq!(desk.slot(id.0), start.translated(way));
    desk.assert_at_rest();
}

#[test]
fn a_thrown_window_goes_where_it_is_told_to_in_mid_flight() {
    let thrown = || {
        let mut desk = Desk::new(1);
        desk.open(Some(vec2(300.0, 200.0)));
        desk.wait(2.0);
        desk.grab(2, vec2(0.5, 0.5));
        desk.move_to(desk.cursor + vec2(-250.0, 0.0), 0.1);
        desk.shell.end_drag(desk.now);
        desk.wait(0.1);
        assert!(desk.shell.body(WindowId(2)).unwrap().is_gliding());
        desk
    };
    let id = WindowId(2);

    let mut desk = thrown();
    desk.shell.toggle_floating(id);
    desk.wait(3.0);
    assert!(!desk.shell.window(id).unwrap().is_floating());
    assert_eq!(desk.slots().iter().filter(|slot| **slot == LEFT).count(), 1);
    desk.assert_at_rest();

    let mut desk = thrown();
    desk.shell.set_fullscreen(id, Some(Real));
    desk.wait(3.0);
    assert_eq!(desk.slot(2), SCREEN);
    desk.assert_at_rest();

    let mut desk = thrown();
    let caught = desk.slot(2);
    desk.shell.begin_resize(id, caught.max(), CORNER);
    desk.shell.resize_to(caught.max() + vec2(50.0, 30.0));
    desk.shell.end_resize();
    desk.wait(3.0);
    assert!((desk.slot(2).min() - caught.min()).length() < 2.0);
    assert_eq!(desk.slot(2).size(), vec2(350.0, 230.0));
    desk.assert_at_rest();
}

#[test]
fn hidden_workspaces_never_fly_across_the_screen() {
    let mut desk = Desk::new(1);
    for workspace in [2, 4] {
        desk.shell.switch_to(workspace);
        desk.open(None);
        desk.wait(1.5);
    }
    // From 4 back to 0: workspace 2 changes sides without being shown.
    desk.shell.switch_to(0);
    for _ in 0..90 {
        desk.wait(FRAME);
        let hidden = desk.seen(2);
        let on_screen = hidden.x < SCREEN.w && hidden.max().x > 0.0;
        assert!(!on_screen, "{hidden:?}");
    }
    assert!(desk.shell.window(WindowId(1)).unwrap().is_visible());
    assert!(!desk.shell.window(WindowId(3)).unwrap().is_visible());
    assert_eq!(desk.seen(1), SCREEN.inset(10.0));
}

#[test]
fn a_window_that_leaves_goes_all_the_way_even_if_the_next_switch_comes_early() {
    let mut desk = Desk::new(1);
    for workspace in [2, 4] {
        desk.shell.switch_to(workspace);
        desk.open(None);
        desk.wait(1.5);
    }
    desk.shell.switch_to(2);
    desk.wait(1.5);
    // Workspace 2 leaves to the left, and belongs on the right before it is gone.
    desk.shell.switch_to(4);
    desk.wait(0.05);
    let mut last = desk.seen(2);
    assert!(last.x < 0.0 && last.max().x > 0.0, "{last:?}");
    desk.shell.switch_to(0);
    let in_sight = |rect: Rect| rect.x < SCREEN.w && rect.max().x > 0.0;
    for _ in 0..90 {
        desk.wait(FRAME);
        let now = desk.seen(2);
        if in_sight(last) {
            assert!(now.x <= last.x, "it turned around: {last:?} {now:?}");
        } else {
            assert!(!in_sight(now), "it came back: {now:?}");
        }
        last = now;
    }
    assert_eq!(last, desk.slot(2));
    assert!(last.x > SCREEN.w, "it waits on its side: {last:?}");
    desk.assert_at_rest();
}

#[test]
fn a_window_that_is_called_back_on_its_way_out_turns_around() {
    let mut desk = Desk::new(1);
    desk.shell.switch_to(2);
    desk.wait(0.05);
    let left = desk.seen(1);
    assert!(left.x < 0.0 && left.max().x > 0.0, "{left:?}");
    desk.shell.switch_to(0);
    desk.wait(FRAME);
    let step = (desk.seen(1).x - left.x).abs();
    assert!(step < SCREEN.w * 0.2, "it jumped by {step} px");
    desk.wait(1.5);
    assert_eq!(desk.seen(1), SCREEN.inset(10.0));
    desk.assert_at_rest();
}

#[test]
fn workspaces_tell_whether_they_are_shown_and_used() {
    let mut desk = Desk::new(1);
    desk.shell
        .add_screen("B".into(), Rect::new(1600.0, 0.0, 1280.0, 1024.0));
    let overview = |desk: &Desk, index| {
        let workspace = desk.shell.workspace(index);
        (workspace.screen, workspace.is_shown, workspace.is_empty)
    };
    assert_eq!(overview(&desk, 0), (0, true, false));
    assert_eq!(overview(&desk, 1), (1, true, true));
    assert_eq!(overview(&desk, 2), (0, false, true));

    // Pulled over to the second screen, it belongs there from then on.
    desk.shell.pointer_moved(vec2(2000.0, 500.0));
    desk.shell.switch_to(2);
    desk.open(None);
    desk.shell.switch_to(1);
    assert_eq!(overview(&desk, 2), (1, false, false));
    desk.shell.pointer_moved(SCREEN.center());
    desk.shell.show_workspace(2);
    assert_eq!(overview(&desk, 2), (1, true, false));
    assert_eq!(overview(&desk, 0), (0, true, false));
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));

    // Nobody can see a window that is closing on a hidden workspace.
    desk.shell.show_workspace(1);
    desk.shell.close(WindowId(2));
    assert_eq!(overview(&desk, 2), (1, false, true));
}

#[test]
fn there_is_a_next_workspace_among_those_that_are_used() {
    let mut desk = Desk::new(0);
    assert_eq!(desk.shell.workspace_beside(false), None);
    for index in [1, 4, 8] {
        desk.shell.switch_to(index);
        desk.open(None);
    }
    let mut go = |back| {
        let next = desk.shell.workspace_beside(back).unwrap();
        desk.shell.switch_to(next);
        next
    };
    assert_eq!([go(false), go(false), go(false)], [1, 4, 8]);
    assert_eq!([go(true), go(true), go(true)], [4, 1, 8]);
    // From an empty one it goes to its neighbours.
    desk.shell.switch_to(5);
    assert_eq!(desk.shell.workspace_beside(false), Some(8));
    assert_eq!(desk.shell.workspace_beside(true), Some(4));

    // Each screen has its own.
    desk.shell
        .add_screen("B".into(), Rect::new(1600.0, 0.0, 1280.0, 1024.0));
    desk.shell.pointer_moved(vec2(2000.0, 500.0));
    assert_eq!(desk.shell.workspace_beside(false), None);
}

#[test]
fn the_last_workspace_and_this_one_take_turns() {
    let mut desk = Desk::new(1);
    assert_eq!(desk.shell.last_workspace(), None);
    desk.shell.switch_to(0);
    assert_eq!(
        desk.shell.last_workspace(),
        None,
        "it has not gone anywhere"
    );
    desk.shell.switch_to(3);
    desk.shell.switch_to(6);
    for expected in [3, 6, 3] {
        assert_eq!(desk.shell.last_workspace(), Some(expected));
        desk.shell.switch_to(expected);
    }
    // A window may take somebody along as well.
    desk.shell.show(WindowId(1));
    assert_eq!(desk.shell.last_workspace(), Some(3));
}

#[test]
fn a_window_can_be_carried_to_another_workspace() {
    let mut desk = Desk::new(2);
    desk.grab(1, vec2(0.5, 0.5));
    desk.move_to(desk.cursor + vec2(200.0, 0.0), 0.2);
    desk.shell.switch_to(3);
    desk.wait(0.3);
    desk.shell.end_drag(desk.now);
    assert_eq!(desk.slot(1), SCREEN.inset(10.0));
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    desk.shell.switch_to(0);
    assert_eq!(desk.slot(2), SCREEN.inset(10.0));
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
}

#[test]
fn a_window_that_closes_shrinks_around_its_middle() {
    let mut desk = Desk::new(1);
    let before = desk.seen(1);
    desk.shell.close(WindowId(1));
    let mut last = before;
    while let Some(nodes) = desk.shell.seen(WindowId(1)) {
        let now = Rect::from_min_size(nodes[0], nodes[surface::NODES - 1] - nodes[0]);
        assert!(now.w <= last.w && now.h <= last.h, "{last:?} {now:?}");
        assert!((now.center() - before.center()).length() < 1e-6);
        assert!((now.w / now.h - before.w / before.h).abs() < 1e-6);
        // The size of its contents is not what changes.
        assert_eq!(desk.seen(1).size(), before.size());
        last = now;
        desk.wait(FRAME);
    }
    assert!(last.w < before.w * 0.95, "{last:?}");
}

#[test]
fn closing_a_window_hands_on_focus_and_space() {
    let mut desk = Desk::new(3);
    desk.shell.focus(WindowId(2));
    desk.shell.close(WindowId(2));
    assert_eq!(desk.shell.focused(), Some(WindowId(3)));
    assert_eq!(desk.slot(3), RIGHT);
    assert_eq!(desk.shell.window_at(RIGHT.center()), Some(WindowId(3)));
    desk.wait(2.0);
    assert!(desk.shell.window(WindowId(2)).is_none());
    desk.assert_at_rest();
}

#[test]
fn a_carried_window_may_close_and_a_screen_may_go_away() {
    let mut desk = Desk::new(3);
    desk.grab(2, vec2(0.5, 0.5));
    desk.move_to(vec2(200.0, 300.0), 0.2);
    desk.wait(0.2);
    desk.shell.close(WindowId(2));
    desk.shell.end_drag(desk.now);
    desk.wait(2.0);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);

    desk.grab(3, vec2(0.5, 0.5));
    desk.move_to(vec2(200.0, 300.0), 0.2);
    desk.shell.remove_screen("A");
    desk.shell.end_drag(desk.now);
    desk.wait(0.5);
    desk.shell.add_screen("B".into(), SCREEN);
    desk.wait(2.0);
    assert_eq!(desk.slots(), [LEFT, RIGHT], "nothing got lost");
    desk.assert_at_rest();
}

#[test]
fn fullscreen_covers_the_screen_and_gives_the_tile_back() {
    let mut desk = Desk::new(2);
    desk.shell.set_fullscreen(WindowId(1), Some(Real));
    assert_eq!(desk.slots(), [SCREEN, RIGHT]);
    assert_eq!(desk.shell.window_at(RIGHT.center()), Some(WindowId(1)));
    desk.shell.focus(WindowId(1));
    desk.shell.focus_side(Side::Right);
    assert_eq!(desk.shell.focused(), Some(WindowId(1)), "2 is covered");
    desk.shell.set_fullscreen(WindowId(1), None);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
}

#[test]
fn pseudo_fullscreen_leaves_room_for_bars_and_the_margin() {
    let mut desk = Desk::new(2);
    let usable = Rect::new(0.0, 30.0, 1600.0, 870.0);
    desk.shell.update_screen("A", SCREEN, usable);
    let tiles = desk.slots();
    let floating = desk.open(Some(vec2(400.0, 300.0)));
    desk.wait(2.0);

    desk.shell.hover(WindowId(1));
    desk.shell.set_fullscreen(WindowId(1), Some(Pseudo));
    assert_eq!(desk.slot(1), usable.inset(10.0));
    assert_eq!(desk.shell.covering(0), None, "bars are not covered");
    assert!(!desk.shell.covers_screen(WindowId(1)), "it has a border");
    let center = desk.slot(floating.0).center();
    assert_eq!(desk.shell.window_at(center), Some(WindowId(1)));
    desk.wait(2.0);
    desk.assert_at_rest();

    desk.shell.set_fullscreen(WindowId(1), Some(Real));
    assert_eq!(desk.slot(1), SCREEN);
    assert_eq!(desk.shell.covering(0), Some(WindowId(1)));
    desk.shell.set_fullscreen(WindowId(1), Some(Pseudo));
    assert_eq!(desk.slot(1), usable.inset(10.0));
    desk.shell.set_fullscreen(WindowId(1), None);
    assert_eq!(desk.slots()[..2], tiles);
    assert_eq!(desk.shell.window_at(center), Some(floating));
}

#[test]
fn a_program_knows_about_fullscreen_if_it_asked_or_has_the_whole_screen() {
    let id = WindowId(1);
    let mut desk = Desk::new(2);
    let knows = |desk: &Desk| desk.shell.is_fullscreen_to_program(id);
    let area = SCREEN.inset(10.0);

    desk.shell.set_fullscreen(id, Some(Pseudo));
    assert_eq!((desk.slot(1), knows(&desk)), (area, false));
    // A video in a window that the user has made larger already.
    desk.shell.request_fullscreen(id, Some(Pseudo));
    assert_eq!((desk.slot(1), knows(&desk)), (area, true));
    desk.shell.request_fullscreen(id, None);
    assert_eq!((desk.slot(1), knows(&desk)), (area, false));
    desk.shell.request_fullscreen(id, None);
    assert_eq!(desk.slot(1), area, "it was the user who wanted that");
    desk.shell.set_fullscreen(id, None);
    assert_eq!(desk.slot(1), LEFT);

    // A video in an ordinary window.
    desk.shell.request_fullscreen(id, Some(Pseudo));
    assert_eq!((desk.slot(1), knows(&desk)), (area, true));
    desk.shell.set_fullscreen(id, Some(Real));
    assert_eq!((desk.slot(1), knows(&desk)), (SCREEN, true));
    desk.shell.request_fullscreen(id, Some(Pseudo));
    assert_eq!(desk.slot(1), SCREEN, "asking again takes nothing away");
    desk.shell.request_fullscreen(id, None);
    assert_eq!((desk.slot(1), knows(&desk)), (LEFT, false));

    desk.shell.set_fullscreen(id, Some(Real));
    assert!(knows(&desk));
    desk.shell.request_fullscreen(id, None);
    assert_eq!(desk.slot(1), LEFT, "a program can always leave the screen");
}

#[test]
fn a_window_pulled_out_of_fullscreen_is_not_in_the_way() {
    for kind in [Pseudo, Real] {
        let mut desk = Desk::new(2);
        desk.shell.set_fullscreen(WindowId(1), Some(kind));
        desk.wait(2.0);
        desk.grab(1, vec2(0.5, 0.05));
        desk.move_to(desk.cursor + vec2(300.0, 200.0), 1.0);
        assert!(!desk.shell.is_fullscreen(WindowId(1)));
        let size = desk.shell.body(WindowId(1)).unwrap().extent();
        assert!((size - LEFT.size()).length() < 5.0, "it is {size:?}");
    }
}

#[test]
fn keyboard_moves_go_past_the_neighbour_or_divide_it() {
    let (upper, lower) = (
        Rect::new(805.0, 10.0, 785.0, 435.0),
        Rect::new(805.0, 455.0, 785.0, 435.0),
    );
    // 1 on the left; 2 above 3 on the right.
    let mut desk = Desk::new(3);
    assert_eq!(desk.slots(), [LEFT, upper, lower]);
    desk.shell.move_side(Side::Top, KEY_STEP);
    assert_eq!(desk.slots(), [LEFT, lower, upper]);
    desk.shell.move_side(Side::Left, KEY_STEP);
    assert_eq!(desk.slot(2), RIGHT);
    assert_eq!(desk.slot(3), Rect::new(10.0, 10.0, 785.0, 435.0));
    assert_eq!(desk.slot(1), Rect::new(10.0, 455.0, 785.0, 435.0));
    desk.shell.move_side(Side::Right, KEY_STEP);
    assert_eq!(desk.slots(), [LEFT, lower, upper]);
    assert_eq!(desk.shell.focused(), Some(WindowId(3)));
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn keyboard_moves_put_windows_above_each_other() {
    let upper = Rect::new(10.0, 10.0, 1580.0, 435.0);
    let lower = Rect::new(10.0, 455.0, 1580.0, 435.0);
    let mut desk = Desk::new(2);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
    desk.shell.move_side(Side::Bottom, KEY_STEP);
    assert_eq!(desk.slots(), [upper, lower]);
    desk.shell.move_side(Side::Top, KEY_STEP);
    assert_eq!(desk.slots(), [lower, upper]);
    desk.shell.move_side(Side::Right, KEY_STEP);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn keyboard_moves_at_the_edge_go_past_what_is_beside_a_window() {
    use Side::{Bottom, Left, Right, Top};
    let upper = Rect::new(10.0, 10.0, 1580.0, 435.0);
    let lower = Rect::new(10.0, 455.0, 1580.0, 435.0);
    let last = Rect::new(1203.0, 10.0, 387.0, 880.0);
    // 1 on the left; 2 above 3 on the right.
    for (id, sides, expected) in [
        (2, vec![Top], upper),
        (3, vec![Bottom], lower),
        // Beside the one it was above or below.
        (2, vec![Right], last),
        (3, vec![Right], last),
    ] {
        let mut desk = Desk::at_the_end(sides[0], 3);
        desk.shell.focus(WindowId(id));
        for side in &sides {
            desk.shell.move_side(*side, KEY_STEP);
        }
        assert_eq!(desk.slot(id), expected, "{id} to {sides:?}");
        // There is nothing left to go past.
        let before = desk.slots();
        desk.shell.move_side(sides[sides.len() - 1], KEY_STEP);
        assert_eq!(desk.slots(), before, "{id} to {sides:?}");
        assert_eq!(desk.shell.focused(), Some(WindowId(id)));
        desk.wait(2.0);
        desk.assert_at_rest();
    }

    // Out of a row that has another one below it, which makes room as well.
    let mut desk = Desk::new(3);
    desk.shell.move_side(Bottom, KEY_STEP);
    assert_eq!(desk.slot(3), lower);
    desk.shell.focus(WindowId(1));
    desk.shell.move_side(Left, KEY_STEP);
    assert_eq!(desk.slot(1), LEFT);
    assert_eq!(desk.slot(3), Rect::new(805.0, 455.0, 785.0, 435.0));
}

#[test]
fn a_split_can_be_turned() {
    let mut desk = Desk::new(2);
    desk.shell.toggle_split();
    let stacked = [
        Rect::new(10.0, 10.0, 1580.0, 435.0),
        Rect::new(10.0, 455.0, 1580.0, 435.0),
    ];
    assert_eq!(desk.slots(), stacked);
    desk.shell.move_side(Side::Top, KEY_STEP);
    assert_eq!(
        desk.slots(),
        [stacked[1], stacked[0]],
        "and stays like that"
    );

    desk.shell.set_fullscreen(WindowId(2), Some(Pseudo));
    desk.shell.toggle_split();
    desk.shell.set_fullscreen(WindowId(2), None);
    assert_eq!(
        desk.slots(),
        [stacked[1], stacked[0]],
        "nobody could see it"
    );
    let floating = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.toggle_split();
    assert_eq!(desk.slots()[..2], [stacked[1], stacked[0]]);
    desk.shell.close(floating);
    desk.shell.toggle_split();
    assert_eq!(desk.slots()[..2], [RIGHT, LEFT]);
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn a_keyboard_move_to_the_next_screen_arrives_at_the_same_height() {
    for (height, y) in [(Side::Top, 10.0), (Side::Bottom, 455.0)] {
        // 1 on the left; 2 above 3 on the right. The next screen has 4 above 5.
        let mut desk = Desk::new(3);
        let next = SCREEN.translated(vec2(1600.0, 0.0));
        desk.shell.add_screen("B".into(), next);
        desk.shell.pointer_moved(next.center());
        desk.open(None);
        desk.open(None);
        desk.shell.toggle_split();
        desk.shell.pointer_moved(vec2(50.0, 50.0));
        desk.shell.focus(WindowId(2));
        desk.shell.focus_side(height);
        let id = desk.shell.focused().unwrap();
        desk.shell.move_side(Side::Right, KEY_STEP);
        assert_eq!(desk.shell.screen_of(id), Some(1));
        assert_eq!(desk.slot(id.0), Rect::new(1610.0, y, 785.0, 435.0));
        desk.shell.move_side(Side::Left, KEY_STEP);
        assert_eq!(desk.shell.screen_of(id), Some(0));
        assert_eq!(desk.slot(id.0), Rect::new(805.0, y, 785.0, 435.0));
    }
}

#[test]
fn windows_stay_on_their_screen_when_it_moves() {
    let mut desk = Desk::new(2);
    desk.shell.toggle_floating(WindowId(2));
    desk.wait(2.0);
    let (tile, floating) = (desk.slot(1), desk.slot(2));

    let by = vec2(1920.0, 100.0);
    let area = SCREEN.translated(by);
    desk.shell.update_screen("A", area, area);
    desk.wait(2.0);
    assert_eq!(desk.slot(1), tile.translated(by));
    assert_eq!(desk.slot(2), floating.translated(by));
}

#[test]
fn floating_windows_stay_in_view_when_their_screen_shrinks() {
    let mut desk = Desk::new(1);
    let id = desk.open(Some(vec2(600.0, 400.0)));
    let corner = Rect::new(1000.0, 500.0, 600.0, 400.0);
    desk.shell.windows.get_mut(&id).unwrap().floating = Some(corner);

    // A bar takes some room but the screen is still the same.
    let below_bar = Rect::new(0.0, 40.0, 1600.0, 860.0);
    desk.shell.update_screen("A", SCREEN, below_bar);
    assert_eq!(desk.slot(2), corner);

    let small = Rect::new(0.0, 0.0, 1280.0, 720.0);
    desk.shell.update_screen("A", small, small);
    assert_eq!(desk.slot(2), Rect::new(680.0, 320.0, 600.0, 400.0));
}

#[test]
fn a_screen_that_comes_back_gets_its_workspaces_back() {
    let mut desk = Desk::new(1);
    let second = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), second);
    desk.shell.pointer_moved(second.center());
    desk.shell.switch_to(4);
    desk.open(None);
    desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.switch_to(6);
    desk.open(None);
    desk.wait(2.0);
    let slots = desk.slots();

    // One screen after the other blinks, and then both of them do.
    for order in [&["B"][..], &["A"], &["A", "B"], &["B", "A"]] {
        for name in order {
            desk.shell.remove_screen(name);
            desk.wait(0.5);
        }
        for name in order {
            let area = if *name == "A" { SCREEN } else { second };
            desk.shell.add_screen((*name).into(), area);
            desk.wait(0.5);
        }
        desk.wait(2.0);
        let mut shown: Vec<_> = (desk.shell.screens().iter())
            .map(|s| (s.name.as_str(), s.workspace))
            .collect();
        shown.sort_unstable();
        assert_eq!(shown, [("A", 0), ("B", 6)], "after {order:?}");
        // The hidden workspace waits beside its own screen again.
        let visible = |id: u32| desk.shell.window(WindowId(id)).unwrap().is_visible();
        assert_eq!([1, 2, 3, 4].map(visible), [true, false, false, true]);
        assert_eq!(desk.slots(), slots, "after {order:?}");
        desk.assert_at_rest();
    }
}

/// The hardware backend adds every screen at the origin and moves it afterwards.
#[test]
fn floating_windows_are_where_they_were_when_a_screen_comes_back() {
    let small = Rect::new(0.0, 900.0, 1280.0, 720.0);
    let areas = [
        SCREEN.translated(vec2(1600.0, 0.0)),
        SCREEN.translated(vec2(0.0, 900.0)),
        small,
    ];
    for area in areas {
        // The workspace on the screen is the first, the middle and the last of three.
        for shown in 2..5 {
            let mut desk = Desk::new(0);
            desk.shell.update_screen("A", area, area);
            desk.shell.add_screen("B".into(), SCREEN);
            desk.shell.pointer_moved(SCREEN.center());
            for index in 2..5 {
                desk.shell.switch_to(index);
                desk.open(Some(vec2(300.0, 200.0)));
            }
            desk.shell.switch_to(shown);
            desk.wait(1.0);
            let slots = desk.slots();

            desk.shell.remove_screen("B");
            desk.wait(1.0);
            desk.shell.add_screen("B".into(), SCREEN);
            desk.shell.update_screen("B", SCREEN, SCREEN);
            desk.wait(1.0);
            assert_eq!(desk.shell.screens()[1].workspace, shown);
            assert_eq!(desk.slots(), slots, "beside {area:?}, showing {shown}");
        }
    }
}

/// Two screens, the second one smaller and with a bar, and a floating window on the
/// first at `place`.
fn desk_with_a_small_screen(place: Rect) -> Desk {
    let mut desk = Desk::new(0);
    let small = Rect::new(1600.0, 0.0, 800.0, 600.0);
    desk.shell.add_screen("B".into(), small);
    (desk.shell).update_screen("B", small, Rect::new(1600.0, 30.0, 800.0, 570.0));
    desk.shell.pointer_moved(SCREEN.center());
    let id = desk.open(Some(place.size()));
    desk.wait(1.0);
    desk.cursor = desk.slot(id.0).center();
    desk.shell.begin_drag(id, desk.cursor, desk.now);
    desk.move_to(place.center(), 0.5);
    desk.wait(0.5);
    desk.shell.end_drag(desk.now);
    desk.wait(1.0);
    assert_eq!(desk.slot(id.0), place);
    desk
}

#[test]
fn a_floating_window_gets_its_place_back_after_a_smaller_screen() {
    for place in [
        Rect::new(200.0, 100.0, 300.0, 200.0),
        Rect::new(1250.0, 650.0, 300.0, 200.0),
        // Partly out of sight.
        Rect::new(1450.0, 800.0, 300.0, 200.0),
        Rect::new(-120.0, 400.0, 300.0, 200.0),
        // Too large for the other screen.
        Rect::new(100.0, 50.0, 1400.0, 800.0),
    ] {
        let mut desk = desk_with_a_small_screen(place);
        for is_looked_at in [false, true] {
            desk.shell.remove_screen("A");
            if is_looked_at {
                desk.shell.switch_to(0);
                desk.wait(1.0);
                let there = desk.slot(1);
                let Screen { area, usable, .. } = desk.shell.screens()[0].clone();
                assert_eq!(there, there.moved_inside(usable));
                // Bars come and go, which is no reason to move it.
                desk.shell.update_screen("B", area, area);
                assert_eq!(desk.slot(1), there);
                desk.shell.update_screen("B", area, usable);
                assert_eq!(desk.slot(1), there);
                desk.shell.switch_to(1);
            }
            desk.shell.add_screen("A".into(), SCREEN);
            desk.wait(1.0);
            assert_eq!(desk.slot(1), place);
            desk.assert_at_rest();
        }

        // It stays where somebody looks at it, until that screen shows it again.
        desk.shell.remove_screen("A");
        desk.shell.switch_to(0);
        desk.shell.add_screen("A".into(), SCREEN);
        assert!(desk.slot(1).x >= 1600.0);
        desk.shell.pointer_moved(vec2(2000.0, 300.0));
        desk.shell.switch_to(5);
        desk.shell.pointer_moved(SCREEN.center());
        desk.shell.switch_to(0);
        assert_eq!(desk.slot(1), place);

        // The same if the screen itself is smaller for a while, step by step.
        for (w, h) in [(1280.0, 720.0), (800.0, 600.0), (1024.0, 768.0)] {
            let area = Rect::new(0.0, 0.0, w, h);
            desk.shell.update_screen("A", area, area);
            assert_eq!(desk.slot(1), desk.slot(1).moved_inside(area));
        }
        desk.shell.update_screen("A", SCREEN, SCREEN);
        assert_eq!(desk.slot(1), place);
    }
}

#[test]
fn a_floating_window_that_was_moved_meanwhile_stays_there() {
    let place = Rect::new(1250.0, 650.0, 300.0, 200.0);
    let mut desk = desk_with_a_small_screen(place);
    let away = |desk: &mut Desk| {
        desk.shell.remove_screen("A");
        desk.shell.switch_to(0);
        desk.wait(1.0);
    };
    let back = |desk: &mut Desk| {
        desk.shell.switch_to(1);
        desk.shell.add_screen("A".into(), SCREEN);
        desk.wait(1.0);
    };
    // Another size is no other place, whoever has chosen it.
    for size in [vec2(310.0, 190.0), vec2(340.0, 240.0)] {
        away(&mut desk);
        desk.shell.resize_floating(WindowId(1), size);
        back(&mut desk);
        assert_eq!(desk.slot(1), Rect::from_min_size(place.min(), size));
    }

    away(&mut desk);
    let there = desk.slot(1);
    desk.shell.focus(WindowId(1));
    desk.shell.move_side(Side::Left, KEY_STEP);
    let moved = desk.slot(1);
    assert!(moved.x < there.x);
    back(&mut desk);
    assert_eq!(desk.slot(1), moved.translated(vec2(-1600.0, 0.0)));
}

#[test]
fn a_second_screen_is_reached_by_dragging_and_by_keyboard() {
    let mut desk = Desk::new(2);
    let second = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), second);
    desk.grab(2, vec2(0.5, 0.5));
    desk.move_to(second.center(), 0.5);
    desk.wait(0.2);
    desk.shell.end_drag(desk.now);
    assert_eq!(desk.slots(), [SCREEN.inset(10.0), second.inset(10.0)]);
    assert_eq!(desk.shell.screen_of(WindowId(2)), Some(1));

    desk.shell.focus_side(Side::Left);
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    desk.shell.move_side(Side::Right, KEY_STEP);
    assert_eq!(desk.shell.screen_of(WindowId(1)), Some(1));

    desk.shell.remove_screen("B");
    assert_eq!(desk.shell.screens().len(), 1);
    desk.shell.switch_to(1);
    desk.wait(2.0);
    for slot in desk.slots() {
        assert_eq!(slot, slot.moved_inside(SCREEN));
    }
    desk.assert_at_rest();
}

#[test]
fn both_ways_of_resizing_move_the_same_boundary() {
    let mut desk = Desk::new(2);
    desk.shell
        .begin_resize(WindowId(1), vec2(700.0, 400.0), CORNER);
    desk.shell.resize_to(vec2(800.0, 500.0));
    desk.shell.end_resize();
    assert_eq!((desk.slot(1).w, desk.slot(2).w), (885.0, 685.0));

    desk.shell.focus(WindowId(2));
    desk.shell.resize_side(Side::Left, KEY_STEP);
    assert_eq!((desk.slot(1).w, desk.slot(2).w), (837.0, 733.0));

    let id = desk.open(Some(vec2(400.0, 300.0)));
    let before = desk.slot(id.0);
    desk.shell
        .begin_resize(id, before.at(vec2(0.1, 0.9)), CORNER);
    desk.shell
        .resize_to(before.at(vec2(0.1, 0.9)) + vec2(-50.0, 20.0));
    let expected = Rect::new(before.x - 50.0, before.y, 450.0, 320.0);
    assert_eq!(desk.slot(id.0), expected);
}

#[test]
fn a_resize_moves_only_the_edge_in_the_hand() {
    // 1 and 2 share the left side, next to each other, and 3 has the right one.
    let mut desk = Desk::new(2);
    desk.shell.pointer_moved(LEFT.at(vec2(0.5, 0.9)));
    desk.shell.focus(WindowId(1));
    let id = desk.open(None).0;
    desk.shell.toggle_split();
    desk.wait(2.0);
    let before = desk.slots();
    assert_eq!(before[0], Rect::new(10.0, 10.0, 388.0, 880.0));

    let corner = before[id as usize - 1].at(vec2(0.9, 0.9));
    desk.shell.begin_resize(WindowId(id), corner, CORNER);
    for by in [vec2(150.0, 0.0), vec2(-80.0, 20.0)] {
        desk.shell.resize_to(corner + by);
        assert_eq!(desk.slot(1), before[0]);
        assert_eq!(desk.slot(id).x, before[2].x);
        assert_eq!(desk.slot(id).w, before[2].w + by.x);
        assert_eq!(desk.slot(2).max(), before[1].max());
    }
    desk.shell.end_resize();
    desk.wait(2.0);
    desk.assert_at_rest();
}

/// Programs open and close windows, and keys move them, while one is held at a corner.
#[test]
fn a_resize_goes_on_from_where_the_windows_are_by_then() {
    let changes: [fn(&mut Shell); 9] = [
        |shell| _ = shell.open(shell.active_cell(), None),
        |shell| shell.close(WindowId(1)),
        |shell| shell.close(WindowId(3)),
        |shell| _ = shell.move_side(Side::Left, KEY_STEP),
        |shell| _ = shell.move_side(Side::Top, KEY_STEP),
        |shell| _ = shell.join_side(Side::Left),
        |shell| shell.toggle_split(),
        |shell| shell.toggle_floating(WindowId(2)),
        |shell| shell.resize_side(Side::Left, KEY_STEP),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        for (corner, floats) in [(0.1, false), (0.9, false), (0.1, true), (0.9, true)] {
            let mut desk = Desk::new(4);
            if floats {
                desk.shell.toggle_floating(WindowId(2));
            }
            let start = desk.slot(2).at(vec2(corner, corner));
            let cursor = start + vec2(120.0, 90.0);
            desk.shell.begin_resize(WindowId(2), start, CORNER);
            desk.shell.resize_to(cursor);
            change(&mut desk.shell);
            let before = desk.slots();
            desk.shell.resize_to(cursor);
            assert_eq!(desk.slots(), before, "{index}: the cursor has not moved");

            desk.shell.resize_to(cursor + vec2(5.0, 5.0));
            let window = desk.shell.window(WindowId(2)).unwrap();
            let tree = &desk.shell.cells[desk.shell.view(0)].tree;
            assert_eq!(tree.contains(WindowId(2)), !window.is_floating());
            for (before, after) in before.iter().zip(desk.slots()) {
                let by = (after.min() - before.min()).length();
                let by = by.max((after.max() - before.max()).length());
                assert!(by < 10.0, "{index}: {before:?} became {after:?}");
            }
        }
    }
}

#[test]
fn a_window_that_nobody_sees_slips_out_of_the_hand() {
    let changes: [fn(&mut Shell); 3] = [
        |shell| shell.send_to(3),
        |shell| _ = shell.switch_to(3),
        |shell| shell.set_fullscreen(WindowId(2), Some(Pseudo)),
    ];
    for change in changes {
        let mut desk = Desk::new(3);
        let start = desk.slot(2).at(vec2(0.1, 0.9));
        desk.shell.begin_resize(WindowId(2), start, CORNER);
        change(&mut desk.shell);
        let before = desk.slots();
        desk.shell.resize_to(start + vec2(200.0, -200.0));
        assert_eq!(desk.slots(), before);
        assert!(!desk.shell.is_resizing(WindowId(2)));
    }
}

#[test]
fn nobody_takes_hold_of_a_window_that_has_left_the_screen() {
    // A program may ask for it, and be late.
    for floating in [None, Some(vec2(300.0, 200.0))] {
        for by_edge in [false, true] {
            let mut desk = Desk::new(2);
            let id = desk.open(floating);
            desk.wait(1.0);
            let point = desk.slot(id.0).at(vec2(0.4, 0.4));
            desk.shell.switch_to(1);
            desk.wait(FRAME);
            match by_edge {
                false => desk.shell.begin_drag(id, point, desk.now),
                true => desk.shell.begin_resize(id, point, CORNER),
            }
            assert!(!desk.shell.is_dragging(id) && !desk.shell.is_resizing(id));
            desk.shell.end_drag(desk.now);
            desk.shell.end_resize();
            desk.wait(2.0);
            desk.assert_at_rest();
        }
    }
}

#[test]
fn a_window_that_leaves_goes_to_its_place_even_if_its_monitor_is_unplugged() {
    let mut desk = Desk::new(1);
    let other = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), other);
    desk.shell.pointer_moved(other.center());
    desk.open(None);
    desk.shell.switch_to(4);
    desk.wait(1.0);
    desk.shell.switch_to(3);
    desk.wait(1.0);
    desk.open(None);
    desk.wait(1.0);
    desk.shell.switch_to(4);
    desk.wait(FRAME * 3.0);
    desk.shell.remove_screen("B");
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn a_floating_window_stays_within_reach() {
    let changes: [fn(&mut Desk, WindowId); 3] = [
        |desk, _| {
            for _ in 0..20 {
                desk.shell.resize_side(Side::Left, KEY_STEP);
                desk.shell.resize_side(Side::Top, KEY_STEP);
            }
        },
        |desk, id| {
            // All that one can see of it is pushed back to the edge of the screen.
            let slot = desk.slot(id.0);
            desk.shell
                .begin_resize(id, slot.nearest(SCREEN.center()), CORNER);
            desk.shell.resize_to(SCREEN.nearest(slot.center()));
            desk.shell.end_resize();
        },
        |desk, id| desk.shell.resize_floating(id, vec2(90.0, 90.0)),
    ];
    for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
        for change in changes {
            let mut desk = Desk::new(1);
            let id = desk.open(Some(vec2(400.0, 300.0)));
            for _ in 0..60 {
                desk.shell.move_side(side, KEY_STEP);
            }
            assert!(!SCREEN.contains(desk.slot(id.0).center()), "{side:?}");
            for _ in 0..2 {
                let slot = desk.slot(id.0);
                let (min, max) = (slot.min(), slot.max());
                let w = max.x.min(SCREEN.max().x) - min.x.max(SCREEN.x);
                let h = max.y.min(SCREEN.max().y) - min.y.max(SCREEN.y);
                assert!(w.min(h) >= REACHABLE, "{side:?}: {slot:?}");
                change(&mut desk, id);
            }
        }
    }
}

#[test]
fn keys_change_nothing_behind_a_fullscreen_window() {
    for kind in [Pseudo, Real] {
        for floats in [false, true] {
            let mut desk = Desk::new(3);
            if floats {
                desk.shell.toggle_floating(WindowId(1));
            }
            desk.shell.focus(WindowId(1));
            let before = desk.slots();
            desk.shell.set_fullscreen(WindowId(1), Some(kind));
            desk.shell.resize_side(Side::Right, KEY_STEP);
            desk.shell.toggle_split();
            assert!(
                !desk.shell.move_side(Side::Right, KEY_STEP),
                "there is nowhere to go"
            );
            assert!(desk.shell.is_fullscreen(WindowId(1)));
            desk.shell.set_fullscreen(WindowId(1), None);
            assert_eq!(desk.slots(), before);
        }
    }
}

/// aura draws only as long as something is going on, and nothing happens without that.
#[test]
fn a_window_closed_out_of_sight_does_not_stay_forever() {
    let mut desk = Desk::new(2);
    let hidden = desk.shell.open(desk.shell.view(4), None);
    desk.shell.close(hidden);
    while desk.shell.is_animating() {
        desk.wait(FRAME);
    }
    assert!(desk.shell.window(hidden).is_none());
}

/// Two windows in one slot that fills the screen. The second one is shown.
fn desk_with_tabs() -> Desk {
    let mut desk = Desk::with_preview(true, 2);
    desk.shell.join_side(Side::Left);
    desk.wait(2.0);
    assert_eq!(desk.tabs(1), [1, 2]);
    assert_eq!(desk.shown(), [2]);
    desk
}

const WHOLE: Rect = Rect::new(10.0, 10.0, 1580.0, 880.0);
/// From one cell to the next.
const PITCH: f64 = 1624.0;
/// How far fingers scroll for a px on the screen.
const PULL: f64 = SWIPE / PITCH;

#[test]
fn a_tile_dropped_on_the_middle_of_tabs_becomes_one_of_them() {
    let mut desk = desk_with_tabs();
    // 3 is on the right of the other two.
    desk.open(None);
    desk.shell.move_side(Side::Right, KEY_STEP);
    desk.wait(2.0);
    desk.grab(3, vec2(0.5, 0.1));
    desk.move_to(vec2(1400.0, 700.0), 0.3);
    desk.move_to(SCREEN.center(), 0.3);
    desk.wait(0.3);
    assert!(desk.shell.is_landing_among_tabs());
    assert_eq!(
        desk.tabs(2),
        [1, 2, LANDING_SPOT.0],
        "seen before it happens"
    );
    assert_eq!(desk.slot(2), WHOLE, "nobody has to make room");

    desk.shell.end_drag(desk.now);
    assert_eq!(desk.tabs(2), [1, 2, 3]);
    assert_eq!(desk.shown(), [3]);
    // One can see the last tab through it, until there is nothing left of that.
    let mut left = 1.0;
    let mut steps = 0;
    while desk.shell.tab_behind(WindowId(3)) == Some(WindowId(2)) {
        let now = desk.shell.opacity_behind(WindowId(3));
        assert!(now <= left && left - now < 0.3, "from {left} to {now}");
        assert!(desk.shell.is_airborne(WindowId(3)), "it has landed");
        left = now;
        steps += 1;
        desk.wait(1.0 / 60.0);
    }
    assert!(steps > 5 && left < 0.05, "{left} left after {steps} steps");
    desk.wait(2.0);
    assert_eq!(desk.slots(), [WHOLE; 3]);
    desk.assert_at_rest();
}

#[test]
fn only_a_tile_that_stayed_for_a_moment_becomes_a_tab() {
    let desk = |preview: bool| {
        let mut desk = Desk::with_preview(preview, 2);
        desk.shell.join_side(Side::Left);
        desk.open(None);
        desk.shell.move_side(Side::Right, KEY_STEP);
        desk.wait(2.0);
        assert_eq!((desk.tabs(1), desk.slot(3)), (vec![1, 2], RIGHT));
        desk
    };
    for preview in [false, true] {
        // Dropped as soon as it got there.
        let mut hasty = desk(preview);
        hasty.grab(3, vec2(0.5, 0.1));
        hasty.move_to(vec2(1400.0, 700.0), 0.3);
        hasty.wait(0.2);
        hasty.cursor = SCREEN.center();
        hasty.shell.drag_to(hasty.cursor, hasty.now);
        hasty.shell.end_drag(hasty.now + 0.06);
        assert_eq!(hasty.tabs(1), [1, 2]);

        // Thrown so that it lands in the middle.
        let mut thrown = desk(preview);
        thrown.grab(3, vec2(0.5, 0.5));
        thrown.move_to(vec2(1300.0, 450.0), 0.2);
        thrown.move_to(vec2(1120.0, 450.0), 0.1);
        thrown.shell.end_drag(thrown.now);
        assert_eq!(thrown.tabs(1), [1, 2]);
        assert_ne!(thrown.slot(1), thrown.slot(3));

        let mut patient = desk(preview);
        patient.grab(3, vec2(0.5, 0.5));
        patient.move_to(SCREEN.center(), 0.3);
        patient.wait(0.2);
        patient.shell.end_drag(patient.now);
        assert_eq!(patient.tabs(1), [1, 2, 3]);
    }
}

/// How long the cursor has to rest over a tile until that takes in another one.
const LONG_ENOUGH: f64 = 0.7;

/// Two tiles, and the second one is carried to `point`, which is over the first.
fn desk_with_one_over_another(preview: bool, point: Vec2) -> Desk {
    let mut desk = Desk::with_preview(preview, 2);
    desk.grab(2, vec2(0.5, 0.1));
    desk.move_to(vec2(1400.0, 700.0), 0.2);
    desk.move_to(point, 0.3);
    desk
}

#[test]
fn a_tile_that_rests_on_the_middle_of_another_one_becomes_a_tab() {
    for preview in [false, true] {
        let mut desk = desk_with_one_over_another(preview, SCREEN.center());
        desk.wait(0.3);
        assert_eq!(desk.shell.inviting(), None, "it is only passing by");
        desk.wait(LONG_ENOUGH);
        assert_eq!(desk.shell.inviting(), Some(WindowId(1)));
        assert_eq!(desk.shell.is_landing_among_tabs(), preview);

        // It does not take a steady hand from then on.
        desk.move_to(SCREEN.at(vec2(0.6, 0.6)), 0.3);
        desk.wait(0.2);
        assert_eq!(desk.shell.inviting(), Some(WindowId(1)));
        desk.shell.end_drag(desk.now);
        assert_eq!(desk.shell.inviting(), None);
        assert_eq!(desk.tabs(1), [1, 2]);
        assert_eq!(desk.shown(), [2]);
        desk.wait(2.0);
        assert_eq!(desk.slots(), [WHOLE; 2]);
        desk.assert_at_rest();
    }
}

#[test]
fn a_tile_that_does_not_rest_divides_the_other_one() {
    let dropped = |desk: &mut Desk| {
        assert_eq!(desk.shell.inviting(), None);
        desk.shell.end_drag(desk.now);
        assert!(desk.tabs(1).is_empty());
        assert_ne!(desk.slot(1), desk.slot(2));
    };
    for preview in [false, true] {
        // Dropped too early.
        let mut desk = desk_with_one_over_another(preview, SCREEN.center());
        desk.wait(0.2);
        dropped(&mut desk);

        // On the move all the time, but never out of the middle.
        let mut desk = desk_with_one_over_another(preview, SCREEN.center());
        for i in 0..6 {
            let x = [0.4, 0.6][i % 2];
            desk.move_to(SCREEN.at(vec2(x, 0.5)), 0.3);
        }
        dropped(&mut desk);

        // Close to an edge.
        let mut desk = desk_with_one_over_another(preview, SCREEN.at(vec2(0.2, 0.5)));
        desk.wait(2.0);
        dropped(&mut desk);

        // The offer ends where the middle does.
        let mut desk = desk_with_one_over_another(preview, SCREEN.center());
        desk.wait(LONG_ENOUGH);
        assert!(desk.shell.inviting().is_some());
        desk.move_to(SCREEN.at(vec2(0.85, 0.5)), 0.3);
        desk.wait(0.2);
        dropped(&mut desk);
    }

    // What floats has no tabs.
    let mut desk = Desk::new(1);
    let id = desk.open(Some(vec2(300.0, 200.0)));
    desk.wait(1.0);
    desk.grab(id.0, vec2(0.5, 0.5));
    desk.move_to(SCREEN.at(vec2(0.55, 0.5)), 0.2);
    desk.wait(2.0);
    assert_eq!(desk.shell.inviting(), None);
    desk.shell.end_drag(desk.now);
    assert!(desk.shell.window(id).unwrap().is_floating());
}

#[test]
fn tabs_say_that_they_would_take_in_what_is_over_them() {
    let mut desk = Desk::new(2);
    desk.shell.join_side(Side::Left);
    desk.open(None);
    desk.shell.move_side(Side::Right, KEY_STEP);
    desk.wait(2.0);
    desk.grab(3, vec2(0.5, 0.5));
    desk.move_to(SCREEN.center(), 0.3);
    // They have tabs already, so nobody has to wait.
    desk.wait(0.2);
    assert_eq!(desk.shell.inviting(), Some(WindowId(2)));
    desk.move_to(SCREEN.at(vec2(0.1, 0.5)), 0.3);
    desk.wait(0.2);
    assert_eq!(desk.shell.inviting(), None);
}

#[test]
fn another_tab_is_there_at_once_and_moves_like_the_last_one() {
    let mut desk = desk_with_tabs();
    desk.shell.focus_tab(true);
    assert_eq!(desk.shown(), [1]);
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    desk.assert_at_rest();

    // While the slot is being resized.
    desk.open(None);
    desk.shell.move_side(Side::Right, KEY_STEP);
    desk.shell.focus_side(Side::Left);
    desk.wait(0.05);
    let before = *desk.shell.body(WindowId(1)).unwrap().nodes();
    desk.shell.focus_tab(false);
    assert_eq!(desk.shown(), [2, 3]);
    assert_eq!(*desk.shell.body(WindowId(2)).unwrap().nodes(), before);
    assert_eq!(desk.shell.tab_behind(WindowId(2)), None);
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn a_tab_is_pulled_out_and_put_back() {
    let mut desk = desk_with_tabs();
    let tab = |index: f64| WHOLE.min() + vec2(WHOLE.w * (index + 0.5) / 2.0, 14.0);
    assert_eq!(desk.shell.tab_at(tab(0.0)), Some(WindowId(1)));
    assert_eq!(desk.shell.tab_at(tab(1.0)), Some(WindowId(2)));
    assert_eq!(desk.shell.tab_at(SCREEN.center()), None);

    // A click shows it, and that is all.
    desk.cursor = tab(0.0);
    desk.shell.begin_drag(WindowId(1), desk.cursor, desk.now);
    assert_eq!(desk.shown(), [1]);
    assert_eq!(desk.shell.tab_behind(WindowId(1)), Some(WindowId(2)));
    desk.shell.end_drag(desk.now);
    assert_eq!(desk.tabs(1), [1, 2]);

    // To the other end.
    desk.shell.begin_drag(WindowId(1), desk.cursor, desk.now);
    desk.move_to(tab(1.0), 0.3);
    desk.wait(0.2);
    assert_eq!(desk.tabs(2), [2, LANDING_SPOT.0]);
    assert!(desk.tabs(1).is_empty(), "it is out");
    desk.shell.end_drag(desk.now);
    assert_eq!(desk.tabs(1), [2, 1]);

    // Out and back into the middle, where it keeps its place.
    desk.wait(1.0);
    desk.cursor = tab(0.0);
    desk.shell.begin_drag(WindowId(2), desk.cursor, desk.now);
    desk.move_to(vec2(1500.0, 450.0), 0.4);
    desk.wait(0.2);
    assert!(desk.tabs(1).is_empty());
    assert_eq!(desk.slot(1), LEFT);
    desk.move_to(SCREEN.center(), 0.4);
    desk.wait(0.2);
    assert_eq!(desk.tabs(1), [LANDING_SPOT.0, 1]);

    // And right beside the slot it comes from.
    desk.move_to(vec2(1500.0, 450.0), 0.4);
    desk.wait(0.2);
    desk.shell.end_drag(desk.now);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
    assert_eq!(desk.shown(), [1, 2]);
    desk.wait(2.0);
    desk.assert_at_rest();
}

/// It was reserved for whoever changes their mind right away.
#[test]
fn tabs_next_door_do_not_reach_into_a_reserved_spot() {
    let mut desk = Desk::with_preview(true, 3);
    desk.shell.join_side(Side::Top);
    desk.wait(1.0);
    assert_eq!(desk.tabs(2), [2, 3]);
    let before = desk.slots();
    // Held at its upper edge, as high up as the tabs of the others are.
    desk.cursor = LEFT.min() + vec2(200.0, 10.0);
    desk.shell.begin_drag(WindowId(1), desk.cursor, desk.now);
    desk.move_to(desk.cursor + vec2(150.0, 0.0), 0.3);
    desk.move_to(desk.cursor - vec2(110.0, 0.0), 0.3);
    desk.wait(0.3);
    assert!(desk.shell.drag.as_ref().is_some_and(Drag::is_out));
    assert_eq!(desk.tabs(3), [2, 3]);
    assert_eq!(desk.slots(), before);
    desk.shell.end_drag(desk.now);
    assert_eq!(desk.slots(), before);
}

#[test]
fn a_slot_shows_the_tab_used_last_when_one_goes_away() {
    let mut desk = desk_with_tabs();
    desk.open(None);
    assert_eq!(desk.tabs(1), [1, 2, 3]);
    desk.shell.focus_tab(true);
    assert_eq!(desk.shown(), [1]);
    desk.shell.close(WindowId(1));
    assert_eq!(desk.shown(), [3]);
    assert_eq!(desk.shell.focused(), Some(WindowId(3)));

    // Out of the slot, and into it again.
    desk.shell.move_side(Side::Top, KEY_STEP);
    assert_eq!(desk.shown(), [2, 3]);
    assert!(desk.slot(3).y < desk.slot(2).y);
    desk.shell.toggle_floating(WindowId(3));
    desk.shell.join_side(Side::Bottom);
    assert!(desk.tabs(2).is_empty(), "only tiles have tabs");
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn fullscreen_goes_from_tab_to_tab() {
    let mut desk = desk_with_tabs();
    desk.shell.set_fullscreen(WindowId(2), Some(Real));
    desk.shell.focus_tab(true);
    assert!(desk.shell.is_fullscreen(WindowId(1)));
    assert_eq!(desk.slot(1), SCREEN);
    assert_eq!(desk.shown(), [1]);
    assert_eq!(desk.shell.tab_at(vec2(800.0, 12.0)), None, "no tabs there");

    // With a border there is room for tabs, too.
    desk.shell.set_fullscreen(WindowId(1), Some(Pseudo));
    assert_eq!(desk.slot(1), SCREEN.inset(10.0));
    assert!(desk.shell.tab_at(vec2(800.0, 22.0)).is_some());
    desk.shell.request_fullscreen(WindowId(1), Some(Pseudo));
    desk.shell.focus_tab(true);
    assert_eq!((desk.slot(2), desk.shown()), (SCREEN.inset(10.0), vec![2]));
    assert!(!desk.shell.is_fullscreen_to_program(WindowId(2)));
    desk.shell.focus_tab(true);

    // A client may ask for it while nobody sees it.
    desk.shell.set_fullscreen(WindowId(1), None);
    desk.shell.set_fullscreen(WindowId(2), Some(Real));
    assert_eq!(desk.shown(), [2]);

    // A window that is sent here is seen.
    desk.shell.switch_to(1);
    let sent = desk.open(None);
    desk.shell.send_to(0);
    desk.shell.switch_to(0);
    assert_eq!(desk.shown(), [sent.0]);
    assert_eq!(desk.shell.covering(0), None);
}

#[test]
fn a_window_that_the_user_has_made_fullscreen_is_not_so_by_itself() {
    let id = WindowId(1);
    for kind in [Pseudo, Real] {
        let mut desk = Desk::new(2);
        assert!(!desk.shell.is_fullscreen_by_itself(id));
        desk.shell.request_fullscreen(id, Some(kind));
        assert!(desk.shell.is_fullscreen_by_itself(id));
        // Whoever presses the key wants it as well, whatever the program asked for before
        // or asks for then.
        desk.shell.set_fullscreen(id, Some(Real));
        assert!(!desk.shell.is_fullscreen_by_itself(id));
        desk.shell.set_fullscreen(id, None);
        desk.shell.set_fullscreen(id, Some(Real));
        assert!(!desk.shell.is_fullscreen_by_itself(id));
        desk.shell.request_fullscreen(id, Some(kind));
        assert!(!desk.shell.is_fullscreen_by_itself(id));
    }
}

#[test]
fn the_room_that_a_program_has_taken_among_tabs_goes_with_it() {
    let goes: [fn(&mut Shell); 4] = [
        |shell| shell.close(WindowId(2)),
        |shell| shell.stow(WindowId(2)),
        |shell| shell.send_to(4),
        |shell| {
            shell.focus_tab(true);
            shell.focus_tab(true);
            shell.close(WindowId(2));
        },
    ];
    for (way, goes) in goes.into_iter().enumerate() {
        for by_user in [false, true] {
            let mut desk = Desk::new(3);
            desk.shell.focus(WindowId(2));
            desk.shell.join_side(Side::Left);
            desk.wait(1.0);
            assert_eq!((desk.tabs(2), desk.shown()), (vec![1, 2], vec![2, 3]));
            let before = desk.slot(1);
            assert_ne!(before, WHOLE);
            if by_user {
                desk.shell.set_fullscreen(WindowId(2), Some(Pseudo));
            }
            desk.shell.request_fullscreen(WindowId(2), Some(Pseudo));
            assert_eq!(desk.slot(2), WHOLE);
            goes(&mut desk.shell);
            desk.wait(1.0);
            // What the user has made large is the slot, whatever is in it.
            let expected = if by_user { WHOLE } else { before };
            assert_eq!(desk.slot(1), expected, "{way}, by the user: {by_user}");
            assert_eq!(desk.shell.is_fullscreen(WindowId(1)), by_user);
            assert_eq!(desk.shell.focused(), Some(WindowId(1)));
        }
    }
}

/// It is only stuck to its slot at first, and still one of the tabs there.
#[test]
fn a_tab_in_the_hand_can_be_shown_again_after_another_one_was() {
    let mut desk = desk_with_tabs();
    desk.shell.focus(WindowId(2));
    desk.grab(2, vec2(0.5, 0.5));
    desk.shell.set_fullscreen(WindowId(1), Some(Pseudo));
    assert!(!desk.shell.window(WindowId(1)).unwrap().is_covered());
    desk.shell.hover(WindowId(2));
    assert!(desk.shell.window(WindowId(1)).unwrap().is_covered());
}

#[test]
fn a_window_dropped_on_another_screen_leaves_no_fullscreen_behind() {
    let mut desk = Desk::new(1);
    let right = SCREEN.translated(vec2(1600.0, 0.0));
    desk.shell.add_screen("B".into(), right);
    let id = desk.open(Some(vec2(400.0, 300.0)));
    desk.grab(id.0, vec2(0.5, 0.5));
    desk.shell.request_fullscreen(id, Some(Real));
    desk.move_to(right.center(), 0.3);
    desk.shell.end_drag(desk.now);
    assert_eq!(desk.shell.screen_of(id), Some(1));
    assert_eq!([0, 1].map(|screen| desk.shell.covering(screen)), [None; 2]);
}

/// Whatever happens in whatever order, no window may get lost or overlap.
/// Cells in which nobody can see what has the focus, because another window is fullscreen
/// and in front of it once both have landed.
fn blind_cells(shell: &Shell) -> Vec<CellId> {
    let place = |id| shell.stack.iter().position(|other| *other == id);
    let is_blind = |index: &CellId| {
        let cell = &shell.cells[*index];
        let (Some(large), Some(focused)) = (cell.fullscreen, cell.focus.last().copied()) else {
            return false;
        };
        let floats = shell.windows[&focused].is_floating();
        large.id != focused && !(floats && place(focused) > place(large.id))
    };
    CellId::all().filter(is_blind).collect()
}

#[test]
fn random_use_keeps_the_shell_consistent() {
    use_at_random(false);
}

#[test]
fn random_use_with_a_preview_keeps_the_shell_consistent() {
    use_at_random(true);
}

fn use_at_random(preview: bool) {
    // What goes wrong takes several things in a row that few of them do.
    let most_tabs = (1..=5).map(|seed| use_with(seed, preview)).max();
    assert!(most_tabs > Some(2), "tabs were hardly tried");
}

/// Does all kinds of things. Returns how many tabs there were in a slot at most.
fn use_with(mut seed: u64, preview: bool) -> usize {
    let mut random = move |max: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as usize % max
    };
    let sides = [Side::Left, Side::Right, Side::Top, Side::Bottom];
    let mut desk = Desk::with_preview(preview, 3);
    let mut most_tabs = 0;
    for step in 0..6000 {
        let ids: Vec<_> = desk
            .shell
            .windows
            .iter()
            .filter(|(_, w)| w.closing.is_none())
            .map(|(id, _)| *id)
            .collect();
        let any = ids.get(random(ids.len().max(1))).copied();
        let point = vec2(random(3000) as f64 - 200.0, random(1100) as f64 - 100.0);
        match (random(44), any) {
            (0 | 1, _) if ids.len() < 9 => {
                let size = vec2(300.0, 200.0 + random(400) as f64);
                let position = vec2(random(2) as f64, random(2) as f64);
                let floating = (random(3) == 0).then_some(Floating {
                    size,
                    spot: Spot::Share(position),
                });
                let cell = match random(3) {
                    0 => desk.shell.active_cell(),
                    1 => desk.shell.view(random(4)),
                    _ => CellId::of(random(4)).nth(random(CELLS)).unwrap(),
                };
                desk.shell.open(cell, floating);
            }
            (2, Some(id)) if ids.len() > 4 => desk.shell.close(id),
            (3, Some(id)) => desk.shell.toggle_floating(id),
            (4, Some(id)) => {
                let kind = [None, Some(Pseudo), Some(Real)][random(3)];
                match random(2) {
                    0 => desk.shell.set_fullscreen(id, kind),
                    _ => desk.shell.request_fullscreen(id, kind),
                }
            }
            (5, _) if random(3) == 0 => {
                desk.shell.show_workspace(random(4));
            }
            (5, _) if random(4) == 0 => {
                let back = random(2) == 0;
                let to = match random(2) {
                    0 => desk.shell.workspace_beside(back),
                    _ => desk.shell.last_workspace(),
                };
                if let Some(index) = to {
                    desk.shell.switch_to(index);
                }
            }
            (5, _) => {
                desk.shell.switch_to(random(4));
            }
            (6, Some(id)) if random(2) == 0 => {
                desk.shell.move_to_screen(id, random(3));
            }
            (6, _) => desk.shell.send_to(random(4)),
            (7, _) => {
                desk.shell.move_side(sides[random(4)], KEY_STEP);
            }
            (8, _) => {
                desk.shell.focus_side(sides[random(4)]);
            }
            (9, _) => desk.shell.resize_side(sides[random(4)], KEY_STEP),
            (10 | 11, Some(id)) => {
                desk.shell.end_resize();
                desk.shell
                    .begin_drag(id, desk.slot(id.0).center(), desk.now);
            }
            (12 | 13, _) => desk.move_to(point, 0.05 * random(8) as f64),
            (14, _) => desk.shell.end_drag(desk.now),
            // Much can happen until it is let go.
            (15, Some(id)) => {
                let across = [None, Some(Side::Left), Some(Side::Right)][random(3)];
                let down = [None, Some(Side::Top), Some(Side::Bottom)][random(3)];
                desk.shell.begin_resize(id, point, [across, down]);
            }
            (22 | 23, _) => desk
                .shell
                .resize_to(point + vec2(random(300) as f64 - 150.0, 40.0)),
            (24, _) => desk.shell.end_resize(),
            (16, _) if desk.shell.screens.len() == 1 => {
                let area = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
                desk.shell.add_screen("B".into(), area);
            }
            (17, _) if random(3) == 0 => desk.shell.remove_screen("B"),
            (18, _) => desk.shell.focus_tab(random(2) == 0),
            // Tabs take several of these in a row.
            (19 | 38..=40, _) => {
                desk.shell.join_side(sides[random(4)]);
            }
            (20, Some(id)) if random(2) == 0 => desk.shell.hover(id),
            (20, Some(id)) => {
                desk.shell.show(id);
            }
            (21, _) => desk.shell.toggle_split(),
            (25, _) => {
                desk.shell.look_side(sides[random(4)]);
            }
            (26, _) if random(3) == 0 => desk.shell.toggle_overview(),
            (26, _) => desk.shell.point_out(point),
            (27, _) => {
                let by = vec2(random(900) as f64 - 450.0, random(500) as f64 - 250.0);
                desk.shell.scroll(by * PULL, desk.now);
            }
            (28, _) => desk.shell.end_scroll(desk.now),
            (29, _) => desk.shell.toggle_scratchpad(),
            (30, Some(id)) => desk.shell.stow(id),
            (31, Some(id)) => desk.shell.toggle_own(id),
            (32 | 33, _) => {
                desk.shell.slide(random(700) as f64 - 350.0, desk.now);
            }
            (34, _) => {
                desk.shell.end_slide(desk.now);
            }
            (35, _) => desk.shell.rise(random(500) as f64 - 250.0, desk.now),
            (36, _) => desk.shell.end_rise(desk.now),
            (37, _) if ids.len() < 9 => {
                let (cell, size) = (desk.shell.active_cell(), vec2(500.0, 300.0));
                let (floats, held_at) = (random(4) == 0, vec2(40.0, 20.0));
                desk.cursor = point;
                (desk.shell).open_in_hand(cell, size, floats, held_at, point, desk.now);
                desk.shell.set_kin(ids);
            }
            (41, Some(id)) => desk.shell.toggle_sticky(id),
            (42, _) if random(3) == 0 => {
                desk.shell.move_workspace(sides[random(4)]);
            }
            (43, _) if random(4) == 0 => {
                let some = [random(WORKSPACES), random(WORKSPACES)];
                let screen = ["A", "B"][random(2)];
                let mut config = claiming(&[(screen, &some[..random(3)])]);
                config.layout.drop_preview = preview;
                desk.shell.reconfigure(&config);
            }
            _ => desk.wait(0.05),
        }

        let shell = &desk.shell;
        for (id, window) in &shell.windows {
            let trees = CellId::all().filter(|cell| shell.cells[*cell].tree.contains(*id));
            let trees = trees.count();
            let carried = shell
                .drag
                .as_ref()
                .is_some_and(|drag| drag.id == *id && drag.is_out());
            let expected = window.floating.is_none() && window.closing.is_none() && !carried;
            assert_eq!(trees, usize::from(expected), "step {step}: {id:?}");
            assert!(shell.body(*id).is_some(), "step {step}: {id:?}");
            if window.sticky && window.closing.is_none() && !carried {
                assert!(window.is_floating(), "step {step}: {id:?}");
                let screen = shell
                    .screens
                    .get(shell.workspaces[window.cell.workspace].screen);
                let is_there = screen.is_none_or(|s| shell.view(s.workspace) == window.cell);
                let is_free = shell.is_fullscreen(*id) || shell.is_dragging(*id);
                assert!(is_there || is_free, "step {step}: {id:?} was left behind");
            }
            let focusable = CellId::all()
                .filter(|cell| shell.cells[*cell].focus.contains(id))
                .count();
            assert_eq!(
                focusable,
                usize::from(window.closing.is_none()),
                "step {step}"
            );
        }
        for (i, screen) in shell.screens.iter().enumerate() {
            assert_eq!(shell.workspaces[screen.workspace].screen, i, "step {step}");
        }
        assert_eq!(
            blind_cells(shell),
            [],
            "step {step}: the focus cannot be seen"
        );
        let active = &shell.screens[shell.active_screen];
        let middle = shell.middle().expect("there is a screen");
        assert!(active.area.contains(middle), "step {step}: {middle:?}");
        for index in CellId::all() {
            let (cell, workspace) = (&shell.cells[index], &shell.workspaces[index.workspace]);
            let on_screen = workspace.screen < shell.screens.len()
                && shell.screens[workspace.screen].workspace == index.workspace
                && (shell.is_overview || workspace.view == index);
            for (ids, _) in cell.tree.arrange(SCREEN, 0.0) {
                let shown = cell.shown(ids);
                most_tabs = most_tabs.max(ids.len());
                for id in ids.iter().filter(|id| !shell.is_dragging(**id)) {
                    let window = &shell.windows[id];
                    assert_eq!(window.covered, *id != shown, "step {step}: {id:?}");
                    let expected = on_screen && *id == shown;
                    assert_eq!(window.visible, expected, "step {step}: {id:?}");
                    let mut tabs = window.tabs.clone();
                    tabs.retain(|id| *id != LANDING_SPOT);
                    let offered = window.tabs.len() > tabs.len();
                    let expected = if ids.len() > 1 || offered { ids } else { &[] };
                    assert_eq!(tabs, expected, "step {step}: {id:?}");
                }
            }
            if let Some(Fullscreen { id, .. }) = cell.fullscreen {
                let covered = shell.windows[&id].covered;
                assert!(!covered, "step {step}: {id:?} is fullscreen");
            }
        }
        for index in 0..WORKSPACES {
            let used = (shell.windows.values())
                .any(|window| window.cell.workspace == index && window.closing.is_none());
            assert_eq!(shell.workspace(index).is_empty, !used, "step {step}");
        }
    }
    desk.shell.end_drag(desk.now);
    desk.shell.end_resize();
    desk.shell.end_scroll(desk.now);
    desk.shell.end_slide(desk.now);
    desk.shell.end_rise(desk.now);
    if desk.shell.is_overview() {
        desk.shell.toggle_overview();
    }
    desk.wait(8.0);
    desk.assert_at_rest();
    for workspace in 0..WORKSPACES {
        assert!(desk.shell.camera(workspace).is_plain());
    }
    for (id, window) in &desk.shell.windows {
        let area = desk.shell.area_around(window.cell.workspace);
        let is_there = window.slot.overlaps(area);
        assert!(is_there || !window.visible, "{id:?} is not on its screen");
        // One that floats may stick out, but not from a cell further away.
        let is_tile = window.floating.is_none();
        assert!(
            !is_there || window.visible || window.covered || !is_tile,
            "{id:?}"
        );
    }
    most_tabs
}

#[test]
fn a_window_can_open_out_of_sight() {
    let mut desk = Desk::new(2);
    let before = desk.slots();
    let there = desk.shell.open(desk.shell.view(3), None);
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
    assert_eq!(desk.shell.active_workspace(), 0);
    assert_eq!(desk.slots()[..2], before);
    assert!(!desk.shell.window(there).unwrap().is_visible());
    assert!(
        !desk.shell.is_animating(),
        "nobody sees it, so nothing moves"
    );
    assert!(!desk.shell.workspace(3).is_empty);

    let position = vec2(1.0, 0.0);
    let size = vec2(400.0, 300.0);
    let floating = desk.shell.open(
        desk.shell.view(3),
        Some(Floating {
            size,
            spot: Spot::Share(position),
        }),
    );
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
    desk.shell.switch_to(3);
    assert_eq!(desk.shell.focused(), Some(floating));
    desk.wait(2.0);
    assert_eq!(desk.seen(3).round(), SCREEN.inset(10.0));
    let corner = Rect::new(1600.0 - 10.0 - 400.0, 10.0, 400.0, 300.0);
    assert_eq!(desk.slot(4), corner);
    assert_eq!(desk.seen(4).round(), corner);
}

#[test]
fn a_window_appears_and_disappears_gradually() {
    let mut desk = Desk::new(1);
    let opacity = |desk: &Desk, id| desk.shell.window(id).map(Window::opacity);
    let id = desk.open(None);
    let mut last = opacity(&desk, id).unwrap();
    assert!(last < 0.2);
    while last < 1.0 {
        desk.wait(FRAME);
        let now = opacity(&desk, id).unwrap();
        assert!(now > last);
        last = now;
    }
    assert!(desk.now < 102.2, "took until {}", desk.now);
    // Nobody waits for one that opens out of sight, and it is all there when
    // somebody goes to look.
    let hidden = desk.shell.open(desk.shell.view(4), None);
    assert_eq!(opacity(&desk, hidden), Some(1.0));
    // One that is closed at once does not become more visible before it goes.
    let id = desk.open(None);
    desk.wait(FRAME);
    desk.shell.close(id);
    let before = opacity(&desk, id).unwrap();
    assert!(before < 0.3);
    desk.wait(1.0);
    assert_eq!(opacity(&desk, id), None);
    desk.assert_at_rest();
}

#[test]
fn a_window_that_opens_on_another_screen_leaves_the_focus_alone() {
    let mut desk = Desk::new(1);
    let right = SCREEN.translated(vec2(1600.0, 0.0));
    desk.shell.add_screen("B".into(), right);
    let there = desk.shell.workspaces.iter().position(|w| w.screen == 1);
    let id = desk.shell.open(desk.shell.view(there.unwrap()), None);
    assert!(desk.shell.window(id).unwrap().is_visible());
    assert_eq!(desk.slot(2), right.inset(10.0));
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    desk.shell.show(id);
    assert_eq!(desk.shell.focused(), Some(id));
}

#[test]
fn a_floating_window_opens_on_the_screen_whatever_its_size() {
    for (size, at) in [(vec2(300.0, 200.0), 0.0), (vec2(4000.0, 2000.0), 1.0)] {
        let mut desk = Desk::new(0);
        let position = vec2(at, at);
        desk.shell.open(
            desk.shell.view(0),
            Some(Floating {
                size,
                spot: Spot::Share(position),
            }),
        );
        assert!(SCREEN.contains(desk.slot(1).min()), "{size:?}");
    }
}

#[test]
fn the_cursor_has_a_place_to_go_to_with_the_focus() {
    let mut desk = Desk::at_the_end(Side::Left, 2);
    let middle = |desk: &Desk| desk.shell.middle().unwrap();
    assert!(desk.shell.focus_side(Side::Left));
    assert_eq!(middle(&desk), LEFT.center());
    assert!(!desk.shell.focus_side(Side::Left), "nothing is there");
    assert!(!desk.shell.join_side(Side::Left));
    assert!(
        desk.shell.move_side(Side::Left, KEY_STEP),
        "it stays, but is meant"
    );
    assert!(!desk.shell.switch_to(0), "the screen is the same");

    // Tabs are not a part of the contents.
    assert!(desk.shell.join_side(Side::Right));
    let contents = desk.shell.contents(WindowId(1)).unwrap();
    assert_eq!(middle(&desk), contents.center());
    assert!(contents.center().y > desk.slot(1).center().y);

    // One that is mostly out of sight.
    let floating = desk.open(Some(vec2(400.0, 300.0)));
    for _ in 0..20 {
        desk.shell.move_side(Side::Left, KEY_STEP);
    }
    assert_eq!(desk.shell.focused(), Some(floating));
    assert_eq!(middle(&desk), vec2(0.0, 450.0));

    // Another screen without any windows.
    let next = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), next);
    let there = desk.shell.screens()[1].workspace;
    assert!(desk.shell.switch_to(there));
    assert_eq!(middle(&desk), next.center());
}

#[test]
fn a_tile_that_opens_at_a_cursor_in_the_middle_comes_second() {
    // Hyprland 0.57 does the same.
    let mut desk = Desk::new(1);
    let open = |desk: &mut Desk| {
        desk.shell.pointer_moved(desk.shell.middle().unwrap());
        let id = desk.open(None);
        desk.slot(id.0).center()
    };
    let second = open(&mut desk);
    assert!(second.x > desk.slot(1).center().x);
    desk.shell.focus_side(Side::Left);
    let third = open(&mut desk);
    assert!(third.y > desk.slot(1).center().y);
}

/// Two windows on the first of two monitors, and one on the second, which is in use.
fn busy_on_the_second() -> (Desk, WindowId) {
    let mut desk = Desk::new(2);
    (desk.shell).add_screen("B".into(), Rect::new(1600.0, 0.0, 1280.0, 1024.0));
    desk.shell.switch_to(desk.shell.screens()[1].workspace);
    let used = desk.open(None);
    desk.wait(1.0);
    assert_eq!(desk.shell.focused(), Some(used));
    (desk, used)
}

#[test]
fn a_program_that_sends_its_window_away_takes_the_focus_from_nobody() {
    let mut desk = Desk::new(3);
    (desk.shell).add_screen("B".into(), Rect::new(1600.0, 0.0, 1280.0, 1024.0));
    desk.shell.focus(WindowId(2));
    assert_eq!(desk.shell.interrupted_by(WindowId(3), 1), None);
    assert!(!desk.shell.move_to_screen(WindowId(3), 1));
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
    assert_eq!(desk.shell.screen_of(WindowId(3)), Some(1));
    assert_eq!(desk.slots()[1], RIGHT);
    // One in front of others does not pass it on to those either.
    let floating = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.focus(WindowId(1));
    assert!(!desk.shell.move_to_screen(floating, 1));
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
}

#[test]
fn a_program_that_wants_to_be_where_somebody_works_would_interrupt_them() {
    let (mut desk, used) = busy_on_the_second();
    assert_eq!(desk.shell.interrupted_by(WindowId(1), 1), Some(used));
    // Also from where nobody can see it.
    desk.shell.focus(WindowId(1));
    desk.shell.send_to(5);
    desk.shell.focus(used);
    assert_eq!(desk.shell.interrupted_by(WindowId(1), 1), Some(used));
    // It would indeed.
    let mut other = busy_on_the_second().0;
    other.shell.move_to_screen(WindowId(1), 1);
    assert_eq!(other.shell.focused(), Some(WindowId(1)));
    // Not where it is already, nor by what is in use, nor where nobody is.
    assert_eq!(desk.shell.interrupted_by(WindowId(2), 0), None);
    assert_eq!(desk.shell.interrupted_by(used, 0), None);
    desk.shell.focus(WindowId(2));
    assert_eq!(desk.shell.interrupted_by(used, 0), Some(WindowId(2)));
    assert_eq!(desk.shell.interrupted_by(WindowId(2), 1), None);
    desk.shell.focus(used);
    desk.shell.send_to(7);
    assert_eq!(desk.shell.focused(), None);
    assert_eq!(desk.shell.interrupted_by(WindowId(2), 1), None);
}

#[test]
fn whoever_uses_a_window_goes_with_it_to_another_screen() {
    let mut desk = busy_on_the_second().0;
    desk.shell.focus(WindowId(1));
    // The cursor has to come along then.
    assert!(desk.shell.move_to_screen(WindowId(1), 1));
    (desk.shell).request_fullscreen(WindowId(1), Some(FullscreenKind::Pseudo));
    desk.wait(1.0);
    assert_eq!(desk.shell.active_screen(), 1);
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    let middle = desk.shell.middle().unwrap();
    assert!(desk.shell.screens()[1].area.contains(middle));
    assert_eq!(desk.shell.window_at(middle), Some(WindowId(1)));
    // Nothing happens if it is there already, or in the hand.
    assert!(!desk.shell.move_to_screen(WindowId(1), 1));
    desk.shell.request_fullscreen(WindowId(1), None);
    desk.wait(1.0);
    desk.grab(1, vec2(0.5, 0.5));
    desk.move_to(desk.cursor + vec2(200.0, 100.0), 0.3);
    assert!(!desk.shell.move_to_screen(WindowId(1), 0));
    assert!(desk.shell.is_dragging(WindowId(1)));
}

#[test]
fn a_program_that_goes_to_another_screen_keeps_the_room_that_the_user_has_given_it() {
    let now = |desk: &Desk| {
        let fullscreen = desk.shell.fullscreen(WindowId(1));
        fullscreen.map(|it| (it.kind, it.by_user, it.by_program))
    };
    for kind in [Pseudo, Real] {
        // The same as if it had stayed where it was.
        for screen in [0, 1] {
            let mut desk = busy_on_the_second().0;
            desk.shell.focus(WindowId(1));
            desk.shell.set_fullscreen(WindowId(1), Some(kind));
            desk.wait(1.0);
            desk.shell.move_to_screen(WindowId(1), screen);
            desk.shell.request_fullscreen(WindowId(1), Some(Pseudo));
            assert_eq!(now(&desk), Some((kind, true, true)), "{screen}");
            desk.wait(1.0);
            let area = match kind {
                Pseudo => desk.shell.tiling_area(screen),
                Real => desk.shell.screens()[screen].area,
            };
            assert_eq!(desk.slot(1), area);
            desk.shell.request_fullscreen(WindowId(1), None);
            let left = (kind == Pseudo).then_some((Pseudo, true, false));
            assert_eq!(now(&desk), left, "{screen}");
            // Nothing is left behind.
            desk.shell.focus(WindowId(2));
            assert_eq!(desk.shell.fullscreen(WindowId(2)), None);
        }
    }
    // What nobody has asked for does not come from going there.
    let mut desk = busy_on_the_second().0;
    desk.shell.move_to_screen(WindowId(1), 1);
    assert_eq!(now(&desk), None);
}

#[test]
fn a_window_stays_what_it_is_when_its_program_goes_to_another_screen() {
    let visit = |desk: &mut Desk, id| {
        desk.shell.move_to_screen(id, 1);
        (desk.shell).request_fullscreen(id, Some(FullscreenKind::Pseudo));
        desk.wait(1.0);
        desk.shell.request_fullscreen(id, None);
        desk.wait(1.0);
        assert_eq!(desk.shell.screen_of(id), Some(1));
    };
    let mut desk = busy_on_the_second().0;
    desk.shell.focus(WindowId(2));
    let small = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.toggle_sticky(small);
    visit(&mut desk, small);
    assert!(desk.shell.is_sticky(small));
    desk.shell.switch_to(6);
    desk.wait(1.0);
    assert!(desk.shell.is_around(small));

    let mut desk = busy_on_the_second().0;
    desk.shell.focus(WindowId(1));
    desk.shell.stow(WindowId(1));
    // It does not come out of there by itself.
    assert!(!desk.shell.move_to_screen(WindowId(1), 1));
    assert!(desk.shell.is_stowed(WindowId(1)));
    desk.shell.focus(WindowId(2));
    desk.shell.toggle_scratchpad();
    visit(&mut desk, WindowId(1));
    desk.shell.focus(WindowId(1));
    desk.shell.toggle_scratchpad();
    assert!(desk.shell.is_stowed(WindowId(1)));
}

#[test]
fn what_takes_the_place_of_the_focused_tile_gets_the_focus() {
    // 1 is the left half, 2 the upper right quarter and 3 the lower one.
    let leave: [fn(&mut Shell); 2] = [|shell| shell.close(WindowId(3)), |shell| shell.send_to(4)];
    for leave in leave {
        let mut desk = Desk::new(3);
        desk.shell.hover(WindowId(1));
        desk.shell.hover(WindowId(3));
        leave(&mut desk.shell);
        assert_eq!(desk.shell.focused(), Some(WindowId(2)), "not the last one");
        assert_eq!(desk.slots()[1], RIGHT);
    }

    // One that has a tab leaves the slot to that.
    let mut desk = Desk::new(3);
    desk.shell.join_side(Side::Top);
    desk.shell.hover(WindowId(1));
    desk.shell.hover(WindowId(3));
    desk.shell.close(WindowId(3));
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));

    // Closing one that is not focused changes nothing.
    let mut desk = Desk::new(3);
    desk.shell.hover(WindowId(1));
    desk.shell.close(WindowId(3));
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
}

#[test]
fn a_dialog_gives_the_focus_back_to_where_it_came_from() {
    let mut desk = Desk::new(2);
    desk.shell.hover(WindowId(1));
    let size = vec2(300.0, 200.0);
    let position = vec2(0.9, 0.5);
    let dialog = desk.shell.open(
        desk.shell.view(0),
        Some(Floating {
            size,
            spot: Spot::Share(position),
        }),
    );
    desk.shell.close(dialog);
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));

    // Whoever sends it away goes on with what was behind it.
    desk.shell.open(
        desk.shell.view(0),
        Some(Floating {
            size,
            spot: Spot::Share(position),
        }),
    );
    desk.shell.send_to(4);
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
}

#[test]
fn the_user_stays_on_their_screen_when_another_one_goes_away() {
    let mut desk = Desk::new(1);
    let next = |x| Rect::new(x, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), next(1600.0));
    desk.shell.add_screen("C".into(), next(2880.0));
    let there = desk.shell.screens()[1].workspace;
    desk.shell.switch_to(there);
    desk.shell.remove_screen("A");
    assert_eq!(desk.shell.active_workspace(), there);

    // Its workspaces are on the first screen left, and so is the user.
    desk.shell.add_screen("A".into(), SCREEN);
    desk.shell.remove_screen("B");
    assert_eq!(desk.shell.active_screen, 0);
}

#[test]
fn a_window_sent_to_an_empty_workspace_stays_on_its_screen() {
    let mut desk = Desk::new(1);
    let right = SCREEN.translated(vec2(1600.0, 0.0));
    desk.shell.add_screen("B".into(), right);
    desk.shell.pointer_moved(right.center());
    for (workspace, screen) in [(5, 1), (0, 0)] {
        let id = desk.open(None);
        desk.shell.send_to(workspace);
        assert_eq!(desk.shell.screen_of(id), Some(screen));
        desk.wait(2.0);
    }
    // One that has windows stays where it is, even if nobody sees it.
    desk.shell.pointer_moved(SCREEN.center());
    let id = desk.open(None);
    desk.shell.send_to(5);
    assert_eq!(desk.shell.screen_of(id), Some(1));
}

#[test]
fn keys_lose_no_window_while_every_screen_is_off() {
    let keys: [fn(&mut Shell); 7] = [
        |shell| shell.send_to(4),
        |shell| _ = shell.move_side(Side::Left, KEY_STEP),
        |shell| _ = shell.join_side(Side::Left),
        |shell| _ = shell.switch_to(3),
        |shell| shell.toggle_floating(WindowId(2)),
        |shell| shell.toggle_split(),
        |shell| shell.resize_side(Side::Left, KEY_STEP),
    ];
    for floats in [false, true] {
        let mut desk = Desk::new(2);
        if floats {
            desk.shell.toggle_floating(WindowId(2));
        }
        desk.shell.remove_screen("A");
        for key in keys {
            key(&mut desk.shell);
        }
        desk.shell.add_screen("A".into(), SCREEN);
        for id in [WindowId(1), WindowId(2)] {
            let cell = &desk.shell.cells[desk.shell.window(id).unwrap().cell];
            assert!(cell.focus.contains(&id));
            let is_tile = !desk.shell.window(id).unwrap().is_floating();
            assert_eq!(cell.tree.contains(id), is_tile);
        }
    }
}

// --- cells, scrolling and the overview -------------------------------------

/// Where a window can be seen, however its workspace is looked at.
fn on_screen(desk: &Desk, id: u32) -> Rect {
    let nodes = desk.shell.seen(WindowId(id)).unwrap();
    let (min, max) = (nodes[0], nodes[nodes.len() - 1]);
    Rect::from_min_size(min, max - min)
}

/// Windows 1 and 2 are in the cell in the middle, and 3 is in the one to the right of it,
/// which is the one that can be seen.
fn desk_with_two_cells() -> Desk {
    let mut desk = Desk::new(2);
    assert!(desk.shell.look_side(Side::Right));
    desk.open(None);
    desk.wait(2.0);
    desk
}

#[test]
fn every_workspace_has_nine_cells_that_are_tiled_for_themselves() {
    let mut desk = Desk::new(0);
    let sides = [Side::Left, Side::Top, Side::Right, Side::Bottom];
    // Once around the one in the middle.
    let around = [
        Side::Top,
        Side::Right,
        Side::Bottom,
        Side::Bottom,
        Side::Left,
        Side::Left,
        Side::Top,
        Side::Top,
    ];
    desk.open(None);
    for (count, side) in around.into_iter().enumerate() {
        assert!(desk.shell.look_side(side));
        assert_eq!(desk.shell.focused(), None);
        let id = desk.open(None);
        assert_eq!(desk.shown(), [count as u32 + 2]);
        assert_eq!(desk.shell.window(id).unwrap().slot(), WHOLE);
    }
    desk.wait(2.0);
    desk.assert_at_rest();
    let summary = desk.shell.workspace(0);
    assert!(summary.is_shown && !summary.is_empty);
    for side in sides {
        let ends = (0..5).filter(|_| desk.shell.look_side(side)).count();
        assert!(ends < GRID, "there is an end on every side");
    }
}

#[test]
fn looking_around_moves_everything_as_one() {
    let mut desk = desk_with_two_cells();
    assert_eq!(on_screen(&desk, 3), WHOLE);
    desk.shell.look_side(Side::Left);
    assert_eq!(
        desk.slots(),
        [LEFT, RIGHT, WHOLE.translated(vec2(PITCH, 0.0))]
    );
    assert_eq!(desk.shown(), [1, 2], "clicks go by where windows belong");
    let mut last = -PITCH;
    for frame in 0..60 {
        let x = on_screen(&desk, 1).x - LEFT.x;
        assert!(x >= last, "frame {frame}: {x} after {last}");
        assert!((on_screen(&desk, 2).x - RIGHT.x - x).abs() < 1e-6);
        assert!((on_screen(&desk, 3).x - WHOLE.x - PITCH - x).abs() < 1e-6);
        if frame == 0 {
            assert_eq!(x, -PITCH, "nothing jumps");
        }
        // What passes by has to be drawn.
        for id in 1..=3 {
            let is_seen = on_screen(&desk, id).overlaps(SCREEN);
            assert!(!is_seen || desk.shell.is_around(WindowId(id)), "{id}");
        }
        last = x;
        desk.wait(FRAME);
    }
    desk.assert_at_rest();
    assert_eq!(on_screen(&desk, 1), LEFT);
    assert!(!desk.shell.is_around(WindowId(3)));
}

#[test]
fn fingers_pull_a_workspace_which_then_goes_on_to_a_cell() {
    // How far they pull, how fast, and how many cells further that is.
    for (by, seconds, expected) in [
        (vec2(300.0, 0.0), 0.5, vec2(0.0, 0.0)),
        (vec2(1000.0, 0.0), 0.5, vec2(1.0, 0.0)),
        (vec2(-1000.0, 40.0), 0.5, vec2(-1.0, 0.0)),
        (vec2(500.0, 0.0), 0.1, vec2(1.0, 0.0)),
        (vec2(60.0, 560.0), 0.5, vec2(0.0, 1.0)),
        (vec2(900.0, -600.0), 0.3, vec2(1.0, -1.0)),
        // Not further than one, however hard.
        (vec2(800.0, 0.0), 0.05, vec2(1.0, 0.0)),
    ] {
        let mut desk = Desk::new(2);
        let start = desk.shell.view(0).place();
        let frames = (seconds / FRAME).ceil();
        for _ in 0..frames as u32 {
            desk.shell.scroll(by * PULL / frames, desk.now);
            desk.wait(FRAME);
        }
        let seen = LEFT.min() - on_screen(&desk, 1).min();
        assert!((seen - by).length() < 1e-6, "{seen:?} for {by:?}");
        // Holding still is not letting go.
        if seconds > 0.4 {
            desk.wait(0.5);
            assert_eq!(LEFT.min() - on_screen(&desk, 1).min(), seen);
            assert!(!desk.shell.is_animating());
        }
        desk.shell.end_scroll(desk.now);
        assert_eq!(desk.shell.view(0).place() - start, expected, "{by:?}");
        desk.wait(2.0);
        desk.assert_at_rest();
        assert!(desk.shell.camera(0).is_plain());
    }
}

#[test]
fn a_workspace_gives_a_little_beyond_its_last_cell() {
    let mut desk = Desk::at_the_end(Side::Left, 1);
    for _ in 0..40 {
        desk.shell.scroll(vec2(-100.0, 0.0) * PULL, desk.now);
        desk.wait(FRAME);
    }
    let x = on_screen(&desk, 1).x - WHOLE.x;
    assert!((50.0..250.0).contains(&x), "{x}");
    // The way back begins at once.
    desk.shell.scroll(vec2(600.0, 0.0) * PULL, desk.now);
    assert!(on_screen(&desk, 1).x < WHOLE.x + 40.0);
    desk.wait(0.2);
    desk.shell.end_scroll(desk.now);
    desk.wait(2.0);
    assert_eq!(on_screen(&desk, 1), WHOLE);
}

#[test]
fn keys_go_on_to_the_next_cell() {
    let mut desk = desk_with_two_cells();
    let next_door = desk.shell.active_cell();
    // The focus goes where a window is, and there to the one that is closest.
    assert!(desk.shell.focus_side(Side::Left));
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
    assert!(!desk.shell.focus_side(Side::Top));
    assert_eq!(desk.shell.active_cell(), desk.shell.view(0));
    assert!(desk.shell.focus_side(Side::Right));
    assert_eq!(desk.shell.active_cell(), next_door);
    assert!(!desk.shell.focus_side(Side::Right), "there is nothing");
    assert_eq!(desk.shell.focused(), Some(WindowId(3)));

    // From an empty cell, over another empty one.
    desk.shell.look_side(Side::Top);
    assert_eq!(desk.shell.focused(), None);
    assert!(desk.shell.focus_side(Side::Bottom));
    assert_eq!(desk.shell.focused(), Some(WindowId(3)));
    desk.shell.focus_side(Side::Left);
    desk.shell.look_side(Side::Left);
    desk.wait(2.0);
    assert!(desk.shell.focus_side(Side::Right));
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));

    // A window goes on once there is nothing left on its way, even to where nothing is.
    desk.shell.move_side(Side::Right, KEY_STEP);
    assert_eq!(desk.shell.active_cell(), next_door);
    assert_eq!(desk.shell.focused(), Some(WindowId(2)));
    desk.wait(2.0);
    assert_eq!(desk.slots()[1..], [LEFT, RIGHT], "it comes in on the left");
    desk.shell.move_side(Side::Left, KEY_STEP);
    desk.shell.move_side(Side::Left, KEY_STEP);
    desk.shell.move_side(Side::Left, KEY_STEP);
    desk.shell.move_side(Side::Left, KEY_STEP);
    assert_eq!(desk.shown(), [2]);
    desk.shell.move_side(Side::Left, KEY_STEP);
    desk.wait(2.0);
    assert_eq!(desk.slot(2), WHOLE, "this is where the workspace ends");
    desk.assert_at_rest();
}

#[test]
fn a_tile_that_goes_to_the_next_cell_never_leaves_the_screen() {
    let mut desk = Desk::new(1);
    desk.shell.move_side(Side::Right, KEY_STEP);
    for _ in 0..60 {
        // It is as large there, so all that moves is what is behind it.
        let (body, camera) = (desk.shell.body(WindowId(1)).unwrap(), desk.shell.camera(0));
        let off = (camera.show(body.center()) - WHOLE.center()).length();
        assert!(off < 5.0, "{off}");
        desk.wait(FRAME);
    }
    desk.assert_at_rest();
}

#[test]
fn a_floating_window_goes_on_to_the_next_cell_when_most_of_it_is_over_the_edge() {
    let mut desk = Desk::new(1);
    let id = desk.open(Some(vec2(400.0, 300.0)));
    let start = desk.shell.active_cell();
    let mut presses = 0;
    while desk.shell.active_cell() == start {
        desk.shell.move_side(Side::Right, KEY_STEP);
        presses += 1;
        assert!(presses < 30);
    }
    assert_eq!(presses, 17, "from the middle to the edge");
    assert_eq!(desk.shell.focused(), Some(id));
    desk.wait(2.0);
    let slot = desk.slot(id.0);
    assert!(slot.overlaps(SCREEN) && slot.x < 0.0, "{slot:?}");
    desk.assert_at_rest();
}

#[test]
fn the_overview_shows_all_cells_and_goes_to_the_one_that_is_picked() {
    let mut desk = desk_with_two_cells();
    desk.shell.set_fullscreen(WindowId(3), Some(Real));
    assert_eq!(desk.shell.covering(0), Some(WindowId(3)));
    desk.shell.toggle_overview();
    assert_eq!(desk.shell.covering(0), None);
    desk.wait(2.0);
    assert!(!desk.shell.is_animating());
    let cells = desk.shell.cells_seen(0).unwrap();
    assert_eq!(desk.shell.far(), 1.0);
    for (i, (cell, is_marked)) in cells.iter().enumerate() {
        assert_eq!(SCREEN.nearest(cell.min()), cell.min(), "{cell:?}");
        assert!(SCREEN.contains(cell.max()), "{cell:?}");
        assert!(!cells[..i].iter().any(|(other, _)| other.overlaps(*cell)));
        assert!(!is_marked, "the window in it is");
    }
    // Every window can be seen in its cell, as it is but smaller, as far as one can tell.
    for (id, cell) in [(1, 4), (2, 4), (3, 5)] {
        let seen = on_screen(&desk, id);
        assert!(cells[cell].0.inset(-0.1).contains(seen.min()), "{id}");
        assert!(cells[cell].0.inset(-0.1).contains(seen.max()), "{id}");
        assert_eq!(desk.shell.window_at(seen.center()), Some(WindowId(id)));
        let slot = desk.slot(id);
        let stretch = (seen.w / slot.w) / (seen.h / slot.h);
        assert!((1.0..1.02).contains(&stretch), "{stretch}");
    }
    assert_eq!(desk.shown(), [1, 2, 3]);

    // Pointing at an empty cell chooses it, and at a window as well.
    desk.shell.point_out(cells[6].0.center());
    assert!(desk.shell.cells_seen(0).unwrap()[6].1);
    assert_eq!(desk.shell.focused(), None);
    assert!(!desk.shell.is_animating(), "nothing has moved");
    desk.shell.focus(WindowId(1));
    let before = on_screen(&desk, 1);
    desk.shell.toggle_overview();
    assert!((on_screen(&desk, 1).min() - before.min()).length() < 1e-6);
    desk.wait(2.0);
    assert_eq!(on_screen(&desk, 1), LEFT);
    assert_eq!(desk.shown(), [1, 2]);
    assert_eq!(desk.shell.cells_seen(0), None);
    desk.assert_at_rest();
}

#[test]
fn the_overview_has_the_same_space_everywhere() {
    let upright = Rect::new(0.0, 0.0, 900.0, 1600.0);
    for (area, usable) in [
        (SCREEN, SCREEN),
        (upright, upright),
        // With a bar at the top, and one on the left.
        (SCREEN, Rect::new(0.0, 40.0, 1600.0, 860.0)),
        (SCREEN, Rect::new(50.0, 0.0, 1550.0, 900.0)),
    ] {
        let mut desk = Desk::new(1);
        desk.shell.update_screen("A", area, usable);
        desk.shell.toggle_overview();
        desk.wait(2.0);
        let cells = desk.shell.cells_seen(0).unwrap().map(|(cell, _)| cell);
        let (first, last) = (cells[0], cells[CELLS - 1]);
        let mut spaces = vec![first.x - usable.x, first.y - usable.y];
        spaces.push(usable.max().x - last.max().x);
        spaces.push(usable.max().y - last.max().y);
        for i in 0..CELLS {
            if i % GRID > 0 {
                spaces.push(cells[i].x - cells[i - 1].max().x);
            }
            if i >= GRID {
                spaces.push(cells[i].y - cells[i - GRID].max().y);
            }
        }
        let least = spaces.iter().copied().fold(f64::MAX, f64::min);
        let most = spaces.iter().copied().fold(0.0, f64::max);
        assert!(least > 5.0 && most < 17.0, "{spaces:?}");
        assert!(most - least < 0.5, "{spaces:?}");
    }

    // Bars that leave nothing are no reason to lose track of everything.
    let mut desk = Desk::new(1);
    desk.shell
        .update_screen("A", SCREEN, Rect::new(0.0, 900.0, 1600.0, 0.0));
    desk.shell.toggle_overview();
    desk.wait(2.0);
    let (_, _, point) = desk.shell.locate(SCREEN.center()).unwrap();
    assert!(point.is_finite());
}

#[test]
fn a_window_is_carried_to_another_cell_in_the_overview() {
    for floats in [false, true] {
        let mut desk = desk_with_two_cells();
        if floats {
            desk.shell.toggle_floating(WindowId(3));
        }
        desk.shell.toggle_overview();
        desk.wait(2.0);
        let cells = desk.shell.cells_seen(0).unwrap();
        desk.cursor = on_screen(&desk, 3).center();
        let before = on_screen(&desk, 3);
        desk.shell.begin_drag(WindowId(3), desk.cursor, desk.now);
        assert!((on_screen(&desk, 3).min() - before.min()).length() < 1e-6);
        desk.move_to(cells[1].0.center(), 0.5);
        desk.wait(0.3);
        let carried = on_screen(&desk, 3);
        assert!(
            (carried.center() - desk.cursor).length() < 30.0,
            "{carried:?}"
        );
        assert!(
            carried.w < 500.0,
            "it is as small as the others: {carried:?}"
        );
        assert!(desk.shell.cells_seen(0).unwrap()[1].1, "it would go there");
        assert!(!desk.shell.cells_seen(0).unwrap()[5].1);
        desk.shell.end_drag(desk.now);
        let dropped = on_screen(&desk, 3);
        assert!((carried.min() - dropped.min()).length() < 1e-6, "no jump");
        desk.wait(2.0);
        assert!(
            cells[1].0.contains(on_screen(&desk, 3).center()),
            "{floats}"
        );
        assert_eq!(Some(desk.shell.view(0)), CellId::of(0).nth(1));
        assert!(!desk.shell.cells_seen(0).unwrap()[1].1);
        desk.shell.toggle_overview();
        desk.wait(2.0);
        assert_eq!(desk.shown(), [3]);
        assert_eq!(
            desk.shell.window(WindowId(3)).unwrap().is_floating(),
            floats
        );
        if !floats {
            assert_eq!(desk.slot(3), WHOLE);
        }
        desk.assert_at_rest();
    }
}

#[test]
fn a_window_in_the_hand_comes_along_when_the_workspace_scrolls() {
    let mut desk = Desk::new(2);
    desk.grab(2, vec2(0.5, 0.5));
    // Even one that still clings to its slot.
    desk.shell.look_side(Side::Bottom);
    for _ in 0..40 {
        let held = on_screen(&desk, 2);
        assert!(held.contains(desk.cursor), "{held:?}");
        desk.wait(FRAME);
    }
    desk.shell.end_drag(desk.now);
    desk.wait(2.0);
    assert_eq!(desk.shown(), [2]);
    assert_eq!(desk.slot(2), WHOLE);
    desk.shell.look_side(Side::Top);
    desk.wait(2.0);
    assert_eq!(desk.slot(1), WHOLE, "the other one has the room to itself");
    desk.assert_at_rest();
}

#[test]
fn another_workspace_takes_the_place_of_all_that_can_be_seen() {
    for overview in [false, true] {
        let mut desk = desk_with_two_cells();
        let there = desk.shell.open(desk.shell.view(1), None);
        if overview {
            desk.shell.toggle_overview();
        } else {
            // On the way from one cell to the other both can be seen.
            desk.shell.look_side(Side::Left);
        }
        desk.wait(if overview { 2.0 } else { 0.1 });
        desk.shell.switch_to(1);
        let mut last: Vec<_> = (1..=4).map(|id| on_screen(&desk, id).x).collect();
        for _ in 0..90 {
            desk.wait(FRAME);
            for id in 1..=4 {
                let (seen, last) = (on_screen(&desk, id), &mut last[id as usize - 1]);
                let is_drawn = desk.shell.is_around(WindowId(id));
                let is_near = seen.overlaps(SCREEN) || *last > -1600.0 && *last < 1600.0;
                if is_drawn && is_near {
                    assert!((seen.x - *last).abs() < 500.0, "{id} jumped");
                }
                *last = seen.x;
            }
        }
        assert_eq!(desk.shown(), [there.0]);
        for id in 1..=3 {
            assert!(!desk.shell.is_around(WindowId(id)), "{id} is still there");
        }
        assert!(on_screen(&desk, there.0).overlaps(SCREEN));
        if overview {
            desk.shell.toggle_overview();
            desk.wait(2.0);
        }
        desk.assert_at_rest();
    }
}

#[test]
fn a_window_is_shown_in_whatever_cell_it_is() {
    let mut desk = desk_with_two_cells();
    desk.shell.show(WindowId(1));
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    desk.wait(2.0);
    assert_eq!(on_screen(&desk, 1), LEFT);
    // From another workspace it comes like any other, and does not scroll meanwhile.
    desk.shell.switch_to(4);
    desk.wait(2.0);
    desk.shell.show(WindowId(3));
    assert!(on_screen(&desk, 3).y == WHOLE.y);
    desk.wait(2.0);
    assert_eq!(on_screen(&desk, 3), WHOLE);
    desk.assert_at_rest();
}

#[test]
fn each_screen_looks_at_a_cell_of_its_own() {
    let mut desk = Desk::new(1);
    let area = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), area);
    desk.shell.pointer_moved(vec2(2000.0, 500.0));
    let there = desk.open(None);
    assert!(desk.shell.look_side(Side::Right));
    let next = desk.open(None);
    desk.wait(2.0);
    assert_eq!(on_screen(&desk, 1), WHOLE);
    assert_eq!(on_screen(&desk, next.0), area.inset(10.0));
    assert!(!desk.shell.is_around(there));

    // In the overview each has its own, and a window goes from one to the other.
    desk.shell.toggle_overview();
    desk.wait(2.0);
    let [here, over_there] = [0, 1].map(|screen| desk.shell.cells_seen(screen).unwrap());
    assert!(area.contains(on_screen(&desk, there.0).center()));
    desk.cursor = on_screen(&desk, 1).center();
    desk.shell.begin_drag(WindowId(1), desk.cursor, desk.now);
    desk.move_to(over_there[0].0.center(), 0.5);
    desk.wait(0.2);
    desk.shell.end_drag(desk.now);
    desk.wait(2.0);
    assert!(over_there[0].0.contains(on_screen(&desk, 1).center()));
    assert!(
        !here
            .iter()
            .any(|(cell, _)| cell.contains(on_screen(&desk, 1).center()))
    );
    desk.shell.toggle_overview();
    desk.wait(2.0);
    assert_eq!(desk.slot(1), area.inset(10.0));
    desk.assert_at_rest();
}

#[test]
fn a_workspace_that_is_left_while_fingers_pull_at_it_still_goes_to_a_cell() {
    let mut desk = Desk::new(2);
    desk.shell.scroll(vec2(300.0, -90.0) * PULL, desk.now);
    desk.wait(FRAME);
    let before = on_screen(&desk, 1);
    desk.shell.switch_to(1);
    assert_eq!(on_screen(&desk, 1), before, "nothing jumps");
    desk.shell.end_scroll(desk.now);
    desk.wait(2.0);
    assert!(desk.shell.camera(0).is_plain());
    desk.assert_at_rest();
}

#[test]
fn what_has_the_focus_is_not_behind_a_fullscreen_window() {
    for kind in [Pseudo, Real] {
        // A program that brings up a tile ends the fullscreen of another one.
        let mut desk = Desk::new(2);
        desk.shell.set_fullscreen(WindowId(1), Some(kind));
        desk.shell.show(WindowId(2));
        assert_eq!(desk.shell.focused(), Some(WindowId(2)));
        assert!(!desk.shell.is_fullscreen(WindowId(1)));
        assert_eq!(desk.slots(), [LEFT, RIGHT]);

        // One that floats comes to the front instead.
        let floating = desk.open(Some(vec2(300.0, 200.0)));
        desk.shell.set_fullscreen(WindowId(1), Some(kind));
        assert_eq!(desk.shell.focused(), Some(WindowId(1)));
        assert_eq!(desk.shell.window_at(SCREEN.center()), Some(WindowId(1)));
        desk.shell.show(floating);
        assert_eq!(desk.shell.focused(), Some(floating));
        assert_eq!(desk.shell.window_at(SCREEN.center()), Some(floating));
        assert!(desk.shell.is_fullscreen(WindowId(1)));

        // A program that covers everything gets the focus along with that.
        desk.shell.set_fullscreen(WindowId(1), None);
        desk.shell.focus(WindowId(2));
        desk.shell.request_fullscreen(WindowId(1), Some(kind));
        assert_eq!(desk.shell.focused(), Some(WindowId(1)));

        // Nobody means a window of which only the edge looks out behind it.
        desk.shell.hover(floating);
        desk.shell.hover(WindowId(2));
        assert_eq!(desk.shell.focused(), Some(WindowId(1)));
        assert!(desk.shell.is_fullscreen(WindowId(1)));
    }
}

#[test]
fn a_window_sent_to_a_fullscreen_one_can_be_seen_there() {
    let mut desk = Desk::new(1);
    desk.shell.set_fullscreen(WindowId(1), Some(Pseudo));
    desk.shell.switch_to(3);
    let floating = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.send_to(0);
    let tile = desk.open(None);
    desk.shell.switch_to(0);
    assert_eq!(desk.shell.focused(), Some(floating));
    assert!(desk.shell.is_fullscreen(WindowId(1)));
    desk.shell.switch_to(3);
    desk.shell.focus(tile);
    desk.shell.send_to(0);
    desk.shell.switch_to(0);
    assert_eq!(desk.shell.focused(), Some(tile));
    assert!(!desk.shell.is_fullscreen(WindowId(1)));
}

#[test]
fn a_dialog_leaves_its_window_as_large_as_it_is() {
    for kind in [Pseudo, Real] {
        let mut desk = Desk::new(2);
        desk.shell.set_fullscreen(WindowId(1), Some(kind));
        let large = desk.slot(1);
        let (size, spot) = (vec2(300.0, 200.0), Spot::Over(WindowId(1)));
        let cell = desk.shell.active_cell();
        let dialog = desk.shell.open(cell, Some(Floating { size, spot }));
        desk.wait(1.0);
        assert_eq!(desk.slot(1), large);
        assert_eq!(desk.shell.focused(), Some(dialog));
        assert_eq!(desk.shell.window_at(SCREEN.center()), Some(dialog));
        assert_eq!(desk.slot(dialog.0).center(), large.center());

        // Whoever moves it, with a key or by hand, has not asked for anything else.
        desk.shell.move_side(Side::Left, KEY_STEP);
        desk.grab(dialog.0, vec2(0.5, 0.5));
        desk.move_to(vec2(400.0, 300.0), 0.3);
        desk.shell.end_drag(desk.now);
        assert!(desk.shell.is_fullscreen(WindowId(1)));
        assert_eq!(desk.shell.window_at(vec2(400.0, 300.0)), Some(dialog));
        desk.shell.close(dialog);
        assert_eq!(desk.shell.focused(), Some(WindowId(1)));
        assert_eq!(desk.slot(1), large);
    }
}

#[test]
fn a_dialog_opens_in_front_of_its_window() {
    let mut desk = Desk::new(2);
    let open = |desk: &mut Desk, owner: u32, size| {
        let spot = Spot::Over(WindowId(owner));
        let cell = desk.shell.window(WindowId(owner)).unwrap().cell();
        let id = desk.shell.open(cell, Some(Floating { size, spot }));
        desk.slot(id.0)
    };
    let size = vec2(300.0, 200.0);
    assert_eq!(open(&mut desk, 1, size).center(), LEFT.center().round());
    assert_eq!(open(&mut desk, 2, size).center(), RIGHT.center().round());
    // All of it is on the screen, even if it is wider than its window.
    let wide = open(&mut desk, 1, vec2(1200.0, 200.0));
    assert_eq!((wide.x, wide.center().y), (0.0, LEFT.center().y));

    // The same in a cell that nobody is looking at.
    desk.shell.look_side(Side::Right);
    desk.wait(1.0);
    let there = open(&mut desk, 2, size);
    let off = there.center() - desk.slot(2).center();
    assert!(off.length() < 1.0, "off by {off:?}");
    desk.shell.look_side(Side::Left);
    // And if its window is gone, in the middle.
    desk.shell.close(WindowId(2));
    desk.wait(1.0);
    let spot = Spot::Over(WindowId(2));
    let cell = desk.shell.active_cell();
    let id = desk.shell.open(cell, Some(Floating { size, spot }));
    assert_eq!(desk.slot(id.0).center(), SCREEN.center());
}

#[test]
fn a_window_floats_again_where_it_did() {
    let mut desk = Desk::new(2);
    let id = WindowId(2);
    desk.shell.toggle_floating(id);
    desk.shell.resize_side(Side::Left, KEY_STEP);
    desk.shell.move_side(Side::Top, KEY_STEP);
    let before = desk.slot(2);
    desk.shell.toggle_floating(id);
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
    desk.shell.toggle_floating(id);
    assert_eq!(desk.slot(2), before);

    // Also on another screen, as far as that is large enough.
    desk.shell.toggle_floating(id);
    let right = Rect::new(1600.0, 0.0, 640.0, 480.0);
    desk.shell.add_screen("B".into(), right);
    desk.shell.move_side(Side::Right, KEY_STEP);
    assert_eq!(desk.shell.screen_of(id), Some(1));
    desk.shell.toggle_floating(id);
    let there = desk.slot(2);
    assert_eq!(there, there.moved_inside(right));
    assert!(there.w <= right.w && there.h <= right.h);
}

#[test]
fn a_program_can_say_which_edges_of_its_window_move() {
    let (left, right) = (Some(Side::Left), Some(Side::Right));
    let (top, bottom) = (Some(Side::Top), Some(Side::Bottom));
    for (edges, expected) in [
        ([None, right], [0.0, 0.0, 30.0, 0.0]),
        ([bottom, None], [0.0, 0.0, 0.0, 20.0]),
        ([top, left], [30.0, 20.0, 0.0, 0.0]),
        ([bottom, right], [0.0, 0.0, 30.0, 20.0]),
        // Nobody says so, and this is the lower left corner.
        ([None, None], [30.0, 0.0, 0.0, 20.0]),
    ] {
        let [down, across] = edges;
        let mut desk = Desk::new(0);
        let id = desk.open(Some(vec2(400.0, 300.0)));
        let before = desk.slot(id.0);
        let start = before.at(vec2(0.1, 0.9));
        desk.shell.begin_resize(id, start, [across, down]);
        desk.shell.resize_to(start + vec2(30.0, 20.0));
        let after = desk.slot(id.0);
        let (min, max) = (after.min() - before.min(), after.max() - before.max());
        assert_eq!([min.x, min.y, max.x, max.y], expected, "{edges:?}");
    }
}

#[test]
fn the_hand_knows_which_edges_can_move() {
    // The only tile has nowhere to go.
    let mut desk = Desk::new(1);
    desk.shell
        .begin_resize(WindowId(1), vec2(300.0, 200.0), CORNER);
    assert_eq!(desk.shell.edges_in_hand(), [None, None]);
    desk.shell.end_resize();
    // Two side by side share an edge, whichever half of them is held.
    desk.open(None);
    for (x, side) in [(100.0, Side::Left), (700.0, Side::Right)] {
        desk.shell.begin_resize(WindowId(1), vec2(x, 200.0), CORNER);
        assert_eq!(desk.shell.edges_in_hand(), [Some(side), None]);
        desk.shell.end_resize();
    }
    let id = desk.open(Some(vec2(400.0, 300.0)));
    let corner = desk.slot(id.0).at(vec2(0.9, 0.1));
    desk.shell.begin_resize(id, corner, CORNER);
    let expected = [Some(Side::Right), Some(Side::Top)];
    assert_eq!(desk.shell.edges_in_hand(), expected);
}

#[test]
fn a_held_key_moves_in_smaller_steps() {
    let mut desk = Desk::new(2);
    desk.shell.resize_side(Side::Left, KEY_STEP);
    assert_eq!(desk.slot(2).w, RIGHT.w + KEY_STEP);
    desk.shell.resize_side(Side::Left, HELD_STEP);
    assert_eq!(desk.slot(2).w, RIGHT.w + KEY_STEP + HELD_STEP);
    desk.shell.toggle_floating(WindowId(2));
    let before = desk.slot(2);
    desk.shell.move_side(Side::Top, HELD_STEP);
    let expected = before.translated(vec2(0.0, -HELD_STEP));
    assert_eq!(desk.slot(2), expected);
}

#[test]
fn a_window_knows_what_can_be_seen_of_it() {
    let mut desk = Desk::new(2);
    let right = desk.shell.contents(WindowId(2)).unwrap();
    assert_eq!(desk.shell.contents_in_view(WindowId(2)), Some(right));
    // Only the part that is on the screen, if it hangs over the edge.
    let id = desk.open(Some(vec2(400.0, 300.0)));
    desk.shell.begin_resize(id, vec2(610.0, 310.0), CORNER);
    desk.shell.end_resize();
    for _ in 0..25 {
        desk.shell.move_side(Side::Bottom, HELD_STEP);
    }
    let seen = desk.shell.contents_in_view(id).unwrap();
    assert!(seen.h < desk.shell.contents(id).unwrap().h, "{seen:?}");
    assert_eq!(seen.max().y, SCREEN.max().y);

    // The same place on the screen in another cell, and nothing from elsewhere.
    desk.shell.look_side(Side::Right);
    desk.wait(1.0);
    assert_eq!(desk.shell.contents_in_view(WindowId(2)), None);
    let there = desk.open(None);
    let seen = desk.shell.contents_in_view(there).unwrap();
    assert_eq!(seen, seen.within(SCREEN).unwrap());
    // They are smaller in the overview.
    desk.shell.toggle_overview();
    assert_eq!(desk.shell.contents_in_view(there), None);
}

#[test]
fn the_scratchpad_comes_to_wherever_the_user_is() {
    let mut desk = Desk::new(2);
    let id = WindowId(2);
    desk.shell.stow(id);
    // What is left takes the room and the focus.
    assert_eq!(desk.slot(1), Rect::new(10.0, 10.0, 1580.0, 880.0));
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    assert!(desk.shell.is_stowed(id) && !desk.shell.windows[&id].is_visible());
    desk.wait(1.0);
    assert!(!desk.shell.is_around(id));
    let area = Rect::new(10.0, 10.0, 1580.0, 880.0);

    for workspace in [0, 3] {
        desk.shell.switch_to(workspace);
        desk.shell.toggle_scratchpad();
        assert_eq!(desk.shell.focused(), Some(id));
        assert!(desk.shell.windows[&id].is_floating());
        assert_eq!(desk.slot(2).center(), area.center());
        desk.wait(1.0);
        // It is an ordinary window there, and comes back to where it was left.
        desk.shell.toggle_scratchpad();
        assert!(desk.shell.is_stowed(id));
        assert_ne!(desk.shell.focused(), Some(id));
        desk.wait(1.0);
    }
}

#[test]
fn the_scratchpad_remembers_places_and_the_order_of_windows() {
    let mut desk = Desk::new(1);
    let [a, b] = [0, 1].map(|_| desk.open(Some(vec2(400.0, 300.0))));
    for _ in 0..3 {
        desk.shell.move_side(Side::Left, KEY_STEP);
    }
    let places = [desk.slot(a.0), desk.slot(b.0)];
    assert_ne!(places[0], places[1]);
    desk.shell.stow(b);
    desk.shell.stow(a);
    desk.shell.toggle_scratchpad();
    assert_eq!([desk.slot(a.0), desk.slot(b.0)], places);
    let order = desk.shell.stacking();
    desk.shell.toggle_scratchpad();
    assert_eq!(desk.shell.focused(), Some(WindowId(1)));
    desk.shell.toggle_scratchpad();
    assert_eq!(desk.shell.stacking(), order);

    // One that somebody makes a tile, or sends elsewhere, does not go back.
    desk.shell.toggle_floating(a);
    desk.shell.focus(b);
    desk.shell.send_to(5);
    desk.shell.toggle_scratchpad();
    assert!(!desk.shell.is_stowed(a) && !desk.shell.is_stowed(b));
}

#[test]
fn former_tiles_in_the_scratchpad_do_not_hide_each_other() {
    let mut desk = Desk::new(12);
    for id in 1..=12 {
        desk.shell.stow(WindowId(id));
    }
    desk.shell.toggle_scratchpad();
    let area = Rect::new(10.0, 10.0, 1580.0, 880.0);
    let places: Vec<_> = (1..=4).map(|id| desk.slot(id)).collect();
    for (i, place) in places.iter().enumerate() {
        assert_eq!(place.within(area), Some(*place));
        assert!(!places[..i].contains(place), "{places:?}");
    }
}

#[test]
fn a_window_from_the_scratchpad_can_be_in_front_of_a_fullscreen_one() {
    let mut desk = Desk::new(2);
    desk.shell.stow(WindowId(2));
    desk.shell.set_fullscreen(WindowId(1), Some(Real));
    desk.shell.toggle_scratchpad();
    let middle = desk.slot(2).center();
    assert_eq!(desk.shell.window_at(middle), Some(WindowId(2)));
    // If it is behind, somebody who asks for it wants to see it.
    desk.shell.focus(WindowId(1));
    desk.shell.toggle_scratchpad();
    assert_eq!(desk.shell.window_at(middle), Some(WindowId(2)));
    assert!(desk.shell.is_fullscreen(WindowId(1)));
    desk.shell.toggle_scratchpad();
    assert!(desk.shell.is_stowed(WindowId(2)));
}

#[test]
fn a_program_can_show_its_window_from_the_scratchpad() {
    let mut desk = Desk::new(1);
    let ids = [0, 1].map(|_| desk.open(Some(vec2(400.0, 300.0))));
    desk.shell.stow(ids[0]);
    desk.shell.stow(ids[1]);
    desk.shell.show(ids[0]);
    assert_eq!(desk.shell.focused(), Some(ids[0]));
    assert_eq!(desk.shell.active_workspace(), 0);
    // A dialog goes where the window goes that it belongs to.
    let spot = Spot::Over(ids[0]);
    let size = vec2(200.0, 100.0);
    let dialog = (desk.shell).open(desk.shell.active_cell(), Some(Floating { size, spot }));
    desk.shell.toggle_scratchpad();
    assert!(desk.shell.is_stowed(dialog));
}

#[test]
fn the_scratchpad_works_on_every_screen() {
    let mut desk = Desk::new(1);
    let small = Rect::new(1600.0, 0.0, 1280.0, 720.0);
    let id = desk.open(Some(vec2(700.0, 500.0)));
    let place = desk.slot(id.0);
    desk.shell.stow(id);
    desk.wait(1.0);
    desk.shell.add_screen("B".into(), small);
    desk.shell.pointer_moved(small.center());
    desk.shell.toggle_scratchpad();
    let there = desk.slot(id.0);
    assert_eq!(there.within(small), Some(there));
    // It came from above, and not across the other screen.
    let body = desk.shell.body(id).unwrap().upright_rect();
    assert!(body.max().y <= 0.0 && body.x >= small.x, "{body:?}");
    desk.shell.toggle_scratchpad();
    desk.shell.remove_screen("B");
    desk.shell.toggle_scratchpad();
    assert_eq!(desk.slot(id.0), place);
}

/// A tab that a browser has let go of, held near its top left corner.
fn tear_off(desk: &mut Desk, cursor: Vec2, kin: &[u32]) -> u32 {
    desk.cursor = cursor;
    let (cell, size) = (desk.shell.active_cell(), vec2(600.0, 400.0));
    let held_at = vec2(50.0, 20.0);
    let id = (desk.shell).open_in_hand(cell, size, false, held_at, cursor, desk.now);
    (desk.shell).set_kin(kin.iter().map(|id| WindowId(*id)).collect());
    id.0
}

#[test]
fn a_torn_off_tab_opens_in_the_hand() {
    let mut desk = Desk::new(1);
    let before = desk.slots();
    let id = tear_off(&mut desk, vec2(300.0, 200.0), &[1]);
    assert_eq!(desk.seen(id).round(), Rect::new(250.0, 180.0, 600.0, 400.0));
    assert_eq!(desk.shell.carried(), Some(WindowId(id)));
    assert_eq!(desk.shell.focused(), Some(WindowId(id)));
    // Whoever it is dragged over does not see it, and nothing makes room for it yet.
    assert_eq!(desk.shell.window_at(desk.cursor), Some(WindowId(1)));
    assert_eq!(desk.slot(1), before[0]);

    desk.move_to(vec2(1200.0, 450.0), 0.3);
    desk.wait(0.2);
    desk.shell.end_drag(desk.now);
    desk.wait(2.0);
    assert_eq!((desk.slot(1), desk.slot(id)), (LEFT, RIGHT));
    desk.assert_at_rest();
}

#[test]
fn tabs_stay_where_one_can_be_put_back() {
    for (kin, moves_at_once) in [(&[1][..], false), (&[], true)] {
        let mut desk = Desk::with_preview(true, 1);
        let whole = desk.slot(1);
        tear_off(&mut desk, vec2(300.0, 60.0), kin);
        desk.move_to(vec2(1200.0, 450.0), 0.4);
        desk.wait(0.2);
        assert_eq!(desk.slot(1) != whole, moves_at_once, "{kin:?}");
        // Somebody who stays there wants it there.
        desk.wait(0.6);
        assert_eq!(desk.slot(1), LEFT, "{kin:?}");
        // And can change their mind all the same.
        desk.move_to(vec2(300.0, 30.0), 0.4);
        desk.wait(0.2);
        assert_eq!(desk.slot(1) == LEFT, !moves_at_once, "{kin:?}");
    }
}

#[test]
fn a_torn_off_tab_that_is_taken_back_leaves_nothing_behind() {
    let mut desk = Desk::with_preview(true, 2);
    let before = desk.slots();
    let id = tear_off(&mut desk, vec2(300.0, 60.0), &[1]);
    desk.move_to(vec2(1200.0, 450.0), 0.3);
    desk.wait(0.3);
    assert_ne!(desk.slot(2), before[1]);
    desk.shell.close(WindowId(id));
    desk.wait(2.0);
    assert_eq!(desk.slots(), before);
    desk.assert_at_rest();
}

#[test]
fn a_torn_off_window_can_float() {
    let mut desk = Desk::new(1);
    let (cell, size) = (desk.shell.active_cell(), vec2(600.0, 400.0));
    let cursor = vec2(300.0, 200.0);
    desk.cursor = cursor;
    let held_at = vec2(50.0, 20.0);
    let id = (desk.shell).open_in_hand(cell, size, true, held_at, cursor, desk.now);
    desk.move_to(vec2(700.0, 300.0), 0.4);
    desk.wait(0.3);
    desk.shell.end_drag(desk.now);
    desk.wait(2.0);
    assert_eq!(desk.slot(id.0), Rect::new(650.0, 280.0, 600.0, 400.0));
    assert_eq!(desk.slot(1), Rect::new(10.0, 10.0, 1580.0, 880.0));
}

/// Fingers that pull so far sideways, in what a touchpad calls px, and do not let go.
fn slide(desk: &mut Desk, by: f64, seconds: f64) {
    let frames = (seconds / FRAME).ceil();
    for _ in 0..frames as u32 {
        desk.shell.slide(by / frames, desk.now);
        desk.wait(FRAME);
    }
}

/// Where the left edge of a window can be seen on the screen.
fn left_edge(desk: &Desk, id: u32) -> f64 {
    desk.shell.seen(WindowId(id)).unwrap()[0].x
}

/// A window on each of the first two workspaces, and the user on the first one.
fn two_workspaces() -> Desk {
    let mut desk = Desk::new(1);
    desk.shell.open(CellId::middle_of(1), None);
    desk.wait(1.0);
    desk
}

#[test]
fn a_workspace_follows_the_fingers_and_the_next_one_looks_in() {
    let mut desk = two_workspaces();
    let around = |desk: &Desk| [1, 2].map(|id| desk.shell.is_around(WindowId(id)));
    assert_eq!(around(&desk), [true, false]);
    slide(&mut desk, 0.25 * SWIPE, 0.3);
    assert_eq!(around(&desk), [true, true]);
    let way = 1600.0 + 80.0;
    assert!((left_edge(&desk, 1) - (10.0 - 0.25 * way)).abs() < 0.1);
    assert!((left_edge(&desk, 2) - (10.0 + 0.75 * way)).abs() < 0.1);
    // Nothing is decided yet, and clicks go where they went before.
    assert_eq!(desk.shell.active_workspace(), 0);
    assert_eq!(desk.slot(1), Rect::new(10.0, 10.0, 1580.0, 880.0));

    // Back where it was, nothing has happened.
    slide(&mut desk, -0.25 * SWIPE, 0.3);
    desk.wait(0.2);
    assert!(!desk.shell.end_slide(desk.now));
    desk.wait(1.0);
    assert_eq!(around(&desk), [true, false]);
    desk.assert_at_rest();
}

#[test]
fn a_workspace_goes_on_from_where_the_fingers_left_it() {
    // Slowly for more than half of the way, or for less but fast.
    for (share, seconds, rest, there) in [
        (0.6, 0.5, 0.2, true),
        (0.3, 0.1, 0.0, true),
        (0.3, 0.5, 0.2, false),
    ] {
        let mut desk = two_workspaces();
        slide(&mut desk, share * SWIPE, seconds);
        desk.wait(rest);
        let before = [1, 2].map(|id| left_edge(&desk, id));
        assert_eq!(desk.shell.end_slide(desk.now), there);
        let after = [1, 2].map(|id| left_edge(&desk, id));
        for (before, after) in before.into_iter().zip(after) {
            assert!((before - after).abs() < 1e-6, "{share}: {before} {after}");
        }
        assert_eq!(desk.shell.active_workspace(), usize::from(there));
        // It does not turn around on the way.
        let mut last = after[1];
        for _ in 0..90 {
            desk.wait(FRAME);
            let now = left_edge(&desk, 2);
            let is_onwards = if there {
                now < last + 0.5
            } else {
                now > last - 60.0
            };
            assert!(is_onwards, "{share}: {last} {now}");
            last = now;
        }
        let shown = if there { 2 } else { 1 };
        assert_eq!(desk.shown(), [shown]);
        assert_eq!(left_edge(&desk, shown), 10.0);
        desk.assert_at_rest();
        assert_eq!(desk.shell.last_workspace(), there.then_some(0));
    }
}

#[test]
fn fingers_find_an_empty_workspace_behind_the_last_one() {
    let mut desk = two_workspaces();
    // There is nothing before the first one, so it resists.
    slide(&mut desk, -SWIPE, 0.3);
    let edge = left_edge(&desk, 1);
    assert!((100.0..230.0).contains(&edge), "{edge}");
    assert!(!desk.shell.end_slide(desk.now));
    desk.wait(1.0);
    for (at, there) in [(1, true), (2, true), (2, false)] {
        slide(&mut desk, SWIPE, 0.2);
        assert_eq!(desk.shell.end_slide(desk.now), there);
        assert_eq!(desk.shell.active_workspace(), at);
        desk.wait(1.0);
    }
    // And the way back leads past nothing but windows.
    slide(&mut desk, -SWIPE, 0.2);
    assert!(desk.shell.end_slide(desk.now));
    assert_eq!(desk.shell.active_workspace(), 1);
}

#[test]
fn a_key_is_faster_than_fingers_that_still_pull() {
    let mut desk = two_workspaces();
    desk.shell.open(CellId::middle_of(4), None);
    desk.wait(1.0);
    slide(&mut desk, 0.4 * SWIPE, 0.2);
    let before = [1, 2].map(|id| left_edge(&desk, id));
    desk.shell.switch_to(4);
    let after = [1, 2].map(|id| left_edge(&desk, id));
    assert!((before[0] - after[0]).abs() < 1e-6 && (before[1] - after[1]).abs() < 1e-6);
    assert!(!desk.shell.end_slide(desk.now));
    desk.wait(1.5);
    assert_eq!(desk.shown(), [3]);
    desk.assert_at_rest();
}

#[test]
fn fingers_pull_the_overview_open_and_shut() {
    let mut desk = Desk::new(2);
    let rise = |desk: &mut Desk, by: f64| {
        for _ in 0..20 {
            desk.shell.rise(by * RISE / 20.0, desk.now);
            desk.wait(FRAME);
        }
        desk.wait(0.1);
    };
    // Downwards there is nothing.
    rise(&mut desk, -1.0);
    assert!(!desk.shell.is_overview());
    rise(&mut desk, 0.3);
    assert!((desk.shell.far() - 0.3).abs() < 1e-6);
    desk.shell.end_rise(desk.now);
    desk.wait(1.0);
    assert!(!desk.shell.is_overview() && desk.shell.far() == 0.0);

    rise(&mut desk, 0.7);
    desk.shell.end_rise(desk.now);
    desk.wait(1.0);
    assert!(desk.shell.is_overview() && desk.shell.far() == 1.0);

    rise(&mut desk, -0.7);
    desk.shell.end_rise(desk.now);
    desk.wait(1.0);
    assert!(!desk.shell.is_overview());
    assert_eq!(desk.slots(), [LEFT, RIGHT]);
    desk.assert_at_rest();
}

#[test]
fn fingers_go_through_workspaces_in_the_overview_step_by_step() {
    let mut desk = two_workspaces();
    desk.shell.toggle_overview();
    desk.wait(1.0);
    slide(&mut desk, 0.4 * SWIPE, 0.2);
    assert_eq!(desk.shell.active_workspace(), 0);
    slide(&mut desk, 0.4 * SWIPE, 0.2);
    assert_eq!(desk.shell.active_workspace(), 1);
    assert!(desk.shell.is_overview());
    desk.shell.end_slide(desk.now);
    desk.shell.toggle_overview();
    desk.wait(1.0);
    assert_eq!(desk.shown(), [2]);
}

#[test]
fn a_window_with_its_own_key_comes_and_goes_by_itself() {
    let mut desk = Desk::new(2);
    let own = desk.open(Some(vec2(500.0, 300.0)));
    desk.shell.give_own_key(own);
    let other = desk.open(Some(vec2(400.0, 200.0)));
    desk.shell.stow(other);
    desk.wait(1.0);
    assert_eq!(desk.shown(), [1, 2, own.0]);
    let place = desk.slot(own.0);

    // The key of all the others does not touch it, whether it is there or not.
    desk.shell.toggle_scratchpad();
    assert_eq!(desk.shown(), [1, 2, own.0, other.0]);
    desk.shell.toggle_own(own);
    assert_eq!(desk.shown(), [1, 2, other.0]);
    desk.shell.toggle_scratchpad();
    desk.shell.toggle_scratchpad();
    assert_eq!(desk.shown(), [1, 2, other.0]);

    // It comes to where the user is, and has the focus there.
    desk.shell.switch_to(3);
    desk.shell.toggle_own(own);
    desk.wait(1.0);
    assert_eq!(desk.shown(), [own.0]);
    assert_eq!(desk.shell.focused(), Some(own));
    assert_eq!(desk.slot(own.0), place);
    // Also from another workspace, instead of going away there.
    desk.shell.switch_to(0);
    desk.shell.toggle_own(own);
    desk.wait(1.0);
    assert_eq!(desk.shown(), [1, 2, own.0, other.0]);
    assert_eq!(desk.slot(own.0), place);
    desk.assert_at_rest();
}

#[test]
fn a_tile_can_be_called_by_its_key_as_well() {
    let mut desk = Desk::new(2);
    desk.shell.toggle_own(WindowId(2));
    desk.wait(1.0);
    assert_eq!(desk.slot(1), Rect::new(10.0, 10.0, 1580.0, 880.0));
    let place = desk.slot(2);
    assert_eq!(place.center(), vec2(800.0, 450.0));
    assert!(desk.shell.window(WindowId(2)).unwrap().is_floating());
    desk.shell.toggle_own(WindowId(2));
    desk.wait(1.0);
    assert_eq!(desk.shown(), [1]);
    // Whoever chooses it from a list sees it, and nothing else.
    desk.shell.stow(WindowId(1));
    desk.shell.show(WindowId(2));
    assert_eq!((desk.shown(), desk.slot(2)), (vec![2], place));
}

/// Two screens side by side, and the user on the left one.
fn two_screens(windows: usize) -> Desk {
    let mut desk = Desk::new(windows);
    let area = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), area);
    desk.wait(2.0);
    desk
}

#[test]
fn a_sticky_window_stays_in_view_wherever_the_user_goes() {
    let mut desk = Desk::new(2);
    let small = desk.open(Some(vec2(300.0, 200.0)));
    desk.wait(2.0);
    desk.shell.toggle_sticky(small);
    let place = desk.slot(small.0);
    let is_still = |desk: &mut Desk, what| {
        for _ in 0..30 {
            desk.wait(0.05);
            let seen = desk.shell.camera_of(small).show_rect(desk.seen(small.0));
            assert!(
                (seen.min() - place.min()).length() < 1e-6,
                "{what}: {seen:?}"
            );
            assert!(desk.shell.is_around(small), "{what}");
        }
        desk.assert_at_rest();
        assert_eq!(desk.slot(small.0), place, "{what}");
    };
    desk.shell.switch_to(4);
    is_still(&mut desk, "another workspace");
    // It is not in the way of what is there.
    let tile = desk.open(None);
    desk.wait(2.0);
    desk.shell.switch_to(0);
    assert_ne!(desk.shell.focused(), Some(small));
    desk.shell.switch_to(4);
    assert_eq!(desk.shell.focused(), Some(tile));
    desk.shell.look_side(Side::Right);
    is_still(&mut desk, "another cell");
    // It is all there is, so somebody can type into it.
    assert_eq!(desk.shell.focused(), Some(small));

    // Fingers pull at everything else.
    desk.shell.scroll(vec2(200.0, 0.0) * PULL, desk.now);
    let seen = desk.shell.camera_of(small).show_rect(desk.seen(small.0));
    assert!((seen.min() - place.min()).length() < 1e-6, "{seen:?}");
    desk.shell.end_scroll(desk.now);
    is_still(&mut desk, "fingers");

    desk.shell.toggle_sticky(small);
    assert!(!desk.shell.is_sticky(small));
    is_still(&mut desk, "not sticky any more");
    desk.shell.switch_to(0);
    desk.wait(2.0);
    assert!(!desk.shell.windows[&small].visible);
}

#[test]
fn a_sticky_window_is_one_that_floats() {
    let mut desk = Desk::new(2);
    let tile = WindowId(1);
    desk.shell.toggle_sticky(tile);
    desk.wait(2.0);
    assert!(desk.shell.is_sticky(tile) && desk.shell.windows[&tile].is_floating());
    desk.assert_at_rest();
    // As a tile it has a place of its own again.
    desk.shell.toggle_floating(tile);
    assert!(!desk.shell.is_sticky(tile));
    // Neither does one that was sent away come back.
    desk.shell.toggle_sticky(tile);
    desk.shell.focus(tile);
    desk.shell.send_to(3);
    desk.shell.switch_to(5);
    desk.wait(2.0);
    assert_eq!(desk.shell.windows[&tile].cell.workspace, 3);
    desk.shell.show(tile);
    desk.shell.toggle_sticky(tile);
    desk.shell.stow(tile);
    assert!(desk.shell.is_stowed(tile) && !desk.shell.is_sticky(tile));
}

#[test]
fn a_sticky_window_that_is_fullscreen_waits_where_it_is() {
    let mut desk = Desk::new(1);
    let video = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.toggle_sticky(video);
    let place = desk.slot(video.0);
    for kind in [Pseudo, Real] {
        desk.shell.set_fullscreen(video, Some(kind));
        desk.shell.switch_to(1);
        desk.wait(2.0);
        assert_eq!(desk.shell.windows[&video].cell.workspace, 0, "{kind:?}");
        assert!(!desk.shell.is_around(video), "{kind:?}");
        desk.shell.switch_to(0);
        desk.shell.set_fullscreen(video, None);
        desk.shell.switch_to(1);
        desk.wait(2.0);
        assert_eq!(desk.shell.windows[&video].cell.workspace, 1, "{kind:?}");
        assert_eq!(desk.slot(video.0), place, "{kind:?}");
        desk.shell.switch_to(0);
    }
}

#[test]
fn a_sticky_window_belongs_to_its_screen() {
    let mut desk = two_screens(1);
    let small = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.toggle_sticky(small);
    let place = desk.slot(small.0);
    // The other screen goes its own way.
    desk.shell.pointer_moved(vec2(2000.0, 500.0));
    desk.shell.switch_to(6);
    desk.wait(2.0);
    assert_eq!(desk.slot(small.0), place);
    // The hand takes it over there, and from then on it stays there.
    desk.grab(small.0, vec2(0.5, 0.5));
    desk.move_to(vec2(2200.0, 500.0), 0.2);
    desk.wait(0.3);
    desk.shell.end_drag(desk.now);
    desk.wait(2.0);
    let there = desk.slot(small.0);
    assert!(desk.shell.screens[1].area.contains(there.center()));
    desk.shell.switch_to(7);
    desk.wait(2.0);
    assert_eq!(desk.slot(small.0), there);
    assert_eq!(desk.shell.windows[&small].cell.workspace, 7);
}

#[test]
fn a_workspace_moves_to_the_screen_beside_and_the_user_with_it() {
    let mut desk = two_screens(2);
    let small = desk.open(Some(vec2(300.0, 200.0)));
    let shown =
        |desk: &Desk| -> Vec<_> { desk.shell.screens.iter().map(|s| s.workspace).collect() };
    assert_eq!(shown(&desk), [0, 1]);
    assert!(!desk.shell.move_workspace(Side::Left));
    assert_eq!(shown(&desk), [0, 1]);

    // Nothing else is in use, so the screen it leaves gets an empty one.
    assert!(desk.shell.move_workspace(Side::Right));
    desk.wait(2.0);
    assert_eq!(shown(&desk), [2, 0]);
    assert_eq!(desk.shell.active_screen(), 1);
    desk.assert_at_rest();
    let there = desk.shell.screens[1].area;
    for window in desk.shell.windows.values() {
        assert!(there.contains(window.slot.center()));
    }
    assert!(desk.shell.windows[&small].is_floating());

    // Back there it takes the place of that, and the other screen shows what it had.
    desk.shell.pointer_moved(vec2(2000.0, 500.0));
    assert!(desk.shell.move_workspace(Side::Left));
    assert_eq!(shown(&desk)[0], 0);
    assert_eq!(desk.shell.active_screen(), 0);

    // What the user had there before comes first.
    desk.shell.switch_to(5);
    desk.open(None);
    desk.shell.switch_to(0);
    assert!(desk.shell.move_workspace(Side::Right));
    assert_eq!(shown(&desk), [5, 0]);
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn a_workspace_that_was_put_on_a_screen_stays_there() {
    let mut desk = Desk::new(1);
    desk.shell
        .add_screen("B".into(), Rect::new(1600.0, 0.0, 1280.0, 1024.0));
    desk.shell.pointer_moved(vec2(2000.0, 500.0));
    let there = 5;
    desk.shell.switch_to(there);
    desk.open(None);
    // It comes from B, but somebody has put it on C since.
    desk.shell.remove_screen("B");
    desk.shell
        .add_screen("C".into(), Rect::new(1600.0, 0.0, 1280.0, 1024.0));
    desk.shell.switch_to(there);
    assert_eq!(desk.shell.active_screen(), 0);
    assert!(desk.shell.move_workspace(Side::Right));
    desk.shell.switch_to(8);
    desk.shell
        .add_screen("B".into(), Rect::new(2880.0, 0.0, 1280.0, 1024.0));
    assert_eq!(
        desk.shell.screens[desk.shell.workspaces[there].screen].name,
        "C"
    );
}

/// A second screen on the right, and workspaces that belong to certain screens.
fn claiming(claims: &[(&str, &[usize])]) -> Config {
    let mut config = Config::default();
    for (name, workspaces) in claims {
        let output = config.output.entry((*name).into()).or_default();
        output.workspaces = workspaces.to_vec();
    }
    config
}

#[test]
fn workspaces_are_on_the_screen_they_belong_to() {
    let right = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    let shown =
        |desk: &Desk| -> Vec<_> { desk.shell.screens.iter().map(|s| s.workspace).collect() };
    let on = |desk: &Desk, index: usize| {
        let screen = desk.shell.workspaces[index].screen;
        desk.shell.screens[screen].name.clone()
    };
    let mut desk = Desk::configured(&claiming(&[("B", &[0, 8])]), 1);
    desk.shell.switch_to(8);
    desk.open(None);
    assert_eq!(shown(&desk), [8], "nobody else is there to show it");

    // It gets them once it is there, even the one that somebody is looking at.
    desk.shell.add_screen("B".into(), right);
    assert_eq!((on(&desk, 0), on(&desk, 8)), ("B".into(), "B".into()));
    assert_eq!(shown(&desk), [1, 0]);
    assert_eq!(desk.shell.active_screen(), 0);

    // That is where windows are sent, and where one goes to see them.
    let small = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.send_to(8);
    assert_eq!((shown(&desk), desk.shell.active_screen()), (vec![1, 0], 0));
    assert!(desk.shell.switch_to(8));
    assert_eq!((shown(&desk), desk.shell.active_screen()), (vec![1, 8], 1));
    assert_eq!(desk.slot(2), right.inset(10.0));
    assert!(right.contains(desk.slot(small.0).center()));

    // Nothing new begins on a workspace of another screen.
    desk.shell.pointer_moved(SCREEN.center());
    desk.open(None);
    while let Some(next) = desk.shell.neighbour(false) {
        assert_ne!(next, 8);
        assert!(!desk.shell.switch_to(next));
        desk.open(None);
    }
    assert_eq!(desk.shell.active_workspace(), WORKSPACES - 1);

    // By hand it can be somewhere else, until one comes back to it.
    desk.shell.show_workspace(8);
    assert!(desk.shell.move_workspace(Side::Left));
    assert_eq!(on(&desk, 8), "A");
    desk.shell.switch_to(1);
    assert!(desk.shell.switch_to(8));
    assert_eq!(on(&desk, 8), "B");
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn workspaces_move_when_the_configuration_says_so() {
    let mut desk = Desk::new(1);
    let right = Rect::new(1600.0, 0.0, 1280.0, 1024.0);
    desk.shell.add_screen("B".into(), right);
    let state =
        |desk: &Desk| -> Vec<_> { desk.shell.screens.iter().map(|s| s.workspace).collect() };
    assert_eq!(state(&desk), [0, 1]);
    desk.shell.reconfigure(&claiming(&[("B", &[0, 5])]));
    assert_eq!(state(&desk), [2, 0], "B showed an empty one");
    assert_eq!(desk.slot(1), right.inset(10.0));
    // The next screen in line gets them once the first one is gone.
    desk.shell
        .reconfigure(&claiming(&[("B", &[0, 5]), ("A", &[5])]));
    assert_eq!(desk.shell.workspaces[5].screen, 0);
    desk.shell.remove_screen("A");
    assert_eq!(desk.shell.workspaces[5].screen, 0);
    assert_eq!(state(&desk), [0]);
    // All of them belong somewhere else, and still there is something to see.
    let all: Vec<_> = (0..WORKSPACES).collect();
    desk.shell.reconfigure(&claiming(&[("B", &all)]));
    desk.shell.add_screen("A".into(), SCREEN);
    assert_eq!(state(&desk).len(), 2);
    desk.wait(2.0);
    desk.assert_at_rest();
}

#[test]
fn a_window_opens_in_the_place_of_the_one_it_comes_from() {
    for fullscreen in [
        None,
        Some(FullscreenKind::Pseudo),
        Some(FullscreenKind::Real),
    ] {
        let mut desk = Desk::new(2);
        let terminal = desk.shell.focused().unwrap();
        desk.shell.set_fullscreen(terminal, fullscreen);
        let cell = desk.shell.active_cell();
        let expected = desk
            .shell
            .contents_for_new(cell, Some(terminal), false, None);
        let id = desk.shell.open_over(terminal).unwrap();
        assert_eq!(desk.shell.focused(), Some(id));
        assert_eq!(desk.shell.contents(id), expected, "{fullscreen:?}");
        assert_eq!(desk.shell.fullscreen_kind(id), fullscreen);
        assert!(desk.shell.window(terminal).unwrap().is_covered());
        desk.shell.close(id);
        assert_eq!(desk.shell.focused(), Some(terminal));
        assert!(!desk.shell.window(terminal).unwrap().is_covered());
        let is_left = fullscreen.filter(|kind| *kind == FullscreenKind::Pseudo);
        assert_eq!(desk.shell.fullscreen_kind(terminal), is_left);
    }
    // If somebody works in another window by now, that stays so.
    let mut desk = Desk::new(2);
    let (terminal, other) = (WindowId(1), WindowId(2));
    desk.shell.focus(other);
    let id = desk.shell.open_over(terminal).unwrap();
    assert_eq!(desk.shell.focused(), Some(other));
    assert!(desk.shell.window(id).unwrap().is_covered());
}

#[test]
fn a_dialog_that_waits_for_an_answer_has_the_focus() {
    let mut desk = Desk::new(2);
    let (window, other) = (WindowId(1), WindowId(2));
    let dialog = desk.open(Some(vec2(300.0, 200.0)));
    desk.shell.set_dialogs(BTreeMap::from([(window, dialog)]));
    for _ in 0..2 {
        desk.shell.focus(other);
        assert_eq!(desk.shell.focused(), Some(other));
        desk.shell.focus(window);
        assert_eq!(desk.shell.focused(), Some(dialog));
    }
    desk.shell.focus(other);
    desk.shell.focus(window);
    desk.shell.close(dialog);
    assert_eq!(desk.shell.focused(), Some(window));
    // Two that wait for each other must not hold up aura.
    desk.shell
        .set_dialogs(BTreeMap::from([(window, other), (other, window)]));
    desk.shell.focus(window);
    assert!(desk.shell.focused().is_some());
}
