//! Tiling: a binary tree of splits in which every leaf is a window.
//!
//! Like `physics`, this knows nothing about Wayland. It answers three
//! questions: where does each window go, where would a window dropped at this
//! point go, and what is next to this window.

use crate::geom::{Rect, Vec2, vec2};

/// Windows are not split smaller than this, in px, if there is any choice.
const MIN_SIZE: f64 = 48.0;
/// Width, in px, of the strip along a shared edge that selects a whole group
/// of windows rather than the one under the cursor.
const GROUP_BAND: f64 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    fn axis(self) -> Axis {
        match self {
            Side::Left | Side::Right => Axis::X,
            Side::Top | Side::Bottom => Axis::Y,
        }
    }

    /// Which child of a split along [`Side::axis`] is on this side.
    fn child(self) -> usize {
        match self {
            Side::Left | Side::Top => 0,
            Side::Right | Side::Bottom => 1,
        }
    }

    fn of_child(axis: Axis, child: usize) -> Self {
        match (axis, child) {
            (Axis::X, 0) => Side::Left,
            (Axis::X, _) => Side::Right,
            (Axis::Y, 0) => Side::Top,
            (Axis::Y, _) => Side::Bottom,
        }
    }

    pub fn direction(self) -> Vec2 {
        match self {
            Side::Left => vec2(-1.0, 0.0),
            Side::Right => vec2(1.0, 0.0),
            Side::Top => vec2(0.0, -1.0),
            Side::Bottom => vec2(0.0, 1.0),
        }
    }

    fn edge_of(self, rect: Rect) -> f64 {
        match self {
            Side::Left => rect.x,
            Side::Right => rect.x + rect.w,
            Side::Top => rect.y,
            Side::Bottom => rect.y + rect.h,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Node<Id> {
    Leaf(Id),
    Split(Box<Split<Id>>),
}

#[derive(Debug, Clone, PartialEq)]
struct Split<Id> {
    axis: Axis,
    /// Share of the space the first child gets.
    ratio: f64,
    children: [Node<Id>; 2],
}

/// Which child to take at each split, starting at the root.
pub type Path = Vec<usize>;

/// A spot a window can be put into.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// The window or group that makes room.
    beside: Path,
    side: Side,
    /// Share of the space the new window gets.
    share: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tree<Id> {
    root: Option<Node<Id>>,
}

impl<Id> Default for Tree<Id> {
    fn default() -> Self {
        Self { root: None }
    }
}

impl<Id: Copy + PartialEq> Tree<Id> {
    /// Puts `id` at `place`. A place that no longer exists because the tree
    /// changed in the meantime resolves to the closest one that does.
    pub fn insert(&mut self, id: Id, place: &Place) {
        let Some(mut node) = self.root.as_mut() else {
            self.root = Some(Node::Leaf(id));
            return;
        };
        for &child in &place.beside {
            match node {
                Node::Split(split) => node = &mut split.children[child],
                Node::Leaf(_) => break,
            }
        }
        let new = Node::Leaf(id);
        let old = std::mem::replace(node, Node::Leaf(id));
        let (ratio, children) = match place.side.child() {
            0 => (place.share, [new, old]),
            _ => (1.0 - place.share, [old, new]),
        };
        *node = Node::Split(Box::new(Split {
            axis: place.side.axis(),
            ratio,
            children,
        }));
    }

    /// Takes `id` out. Inserting it at the returned place undoes the removal.
    pub fn remove(&mut self, id: Id) -> Option<Place> {
        fn remove<Id: Copy + PartialEq>(node: &mut Node<Id>, id: Id) -> Option<Place> {
            let Node::Split(split) = node else {
                return None;
            };
            for child in 0..2 {
                if split.children[child] == Node::Leaf(id) {
                    let share = [split.ratio, 1.0 - split.ratio][child];
                    let side = Side::of_child(split.axis, child);
                    let survivor =
                        std::mem::replace(&mut split.children[1 - child], Node::Leaf(id));
                    *node = survivor;
                    return Some(Place {
                        beside: Vec::new(),
                        side,
                        share,
                    });
                }
                if let Some(mut place) = remove(&mut split.children[child], id) {
                    place.beside.insert(0, child);
                    return Some(place);
                }
            }
            None
        }

        let root = self.root.as_mut()?;
        if *root == Node::Leaf(id) {
            self.root = None;
            return Some(Place {
                beside: Vec::new(),
                side: Side::Right,
                share: 0.5,
            });
        }
        remove(root, id)
    }

    pub fn swap(&mut self, a: Id, b: Id) {
        fn swap<Id: Copy + PartialEq>(node: &mut Node<Id>, a: Id, b: Id) {
            match node {
                Node::Leaf(id) if *id == a => *id = b,
                Node::Leaf(id) if *id == b => *id = a,
                Node::Leaf(_) => {}
                Node::Split(split) => split.children.iter_mut().for_each(|c| swap(c, a, b)),
            }
        }
        if let Some(root) = &mut self.root {
            swap(root, a, b);
        }
    }

    /// Where every window goes when the tree fills `area`.
    pub fn arrange(&self, area: Rect, gap: f64) -> Vec<(Id, Rect)> {
        fn arrange<Id: Copy>(node: &Node<Id>, area: Rect, gap: f64, out: &mut Vec<(Id, Rect)>) {
            match node {
                Node::Leaf(id) => out.push((*id, area)),
                Node::Split(split) => {
                    let areas = split.divide(area, gap);
                    arrange(&split.children[0], areas[0], gap, out);
                    arrange(&split.children[1], areas[1], gap, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            arrange(root, area, gap, &mut out);
        }
        out
    }

    /// Where a new window goes: it splits `beside`, or the last window, along
    /// its longer side.
    pub fn place_for_new(&self, beside: Option<Id>, area: Rect, gap: f64) -> Place {
        let windows = self.arrange(area, gap);
        let target = beside
            .and_then(|id| windows.iter().find(|(other, _)| *other == id))
            .or(windows.last());
        let side = match target {
            Some((_, rect)) if rect.h > rect.w => Side::Bottom,
            _ => Side::Right,
        };
        Place {
            beside: target
                .and_then(|(id, _)| self.path_to(*id))
                .unwrap_or_default(),
            side,
            share: 0.5,
        }
    }

    /// Where a window dropped at `point` goes: into the half of the tile under
    /// the cursor that is closest to it. Right at an edge shared by several
    /// nested groups, the outermost group makes room instead, so that every
    /// arrangement can be reached by dragging.
    pub fn place_at(&self, point: Vec2, area: Rect, gap: f64) -> Place {
        let mut path = Path::new();
        let mut rects = vec![area];
        let mut node = self.root.as_ref();
        while let Some(Node::Split(split)) = node {
            let areas = split.divide(rects[path.len()], gap);
            let past_first = match split.axis {
                Axis::X => point.x >= areas[1].x - gap * 0.5,
                Axis::Y => point.y >= areas[1].y - gap * 0.5,
            };
            let child = usize::from(past_first);
            path.push(child);
            rects.push(areas[child]);
            node = Some(&split.children[child]);
        }

        let tile = rects[path.len()];
        let uv = tile.uv_of(point);
        let (side, distance) = [
            (Side::Left, uv.x),
            (Side::Right, 1.0 - uv.x),
            (Side::Top, uv.y),
            (Side::Bottom, 1.0 - uv.y),
        ]
        .into_iter()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("there are four sides");

        // Groups that share this edge with the tile, outermost first.
        let outermost = rects
            .iter()
            .position(|rect| (side.edge_of(*rect) - side.edge_of(tile)).abs() < 0.5)
            .unwrap_or(path.len());
        let groups = path.len() - outermost;
        if groups > 0 {
            let length = match side.axis() {
                Axis::X => tile.w,
                Axis::Y => tile.h,
            };
            let band = GROUP_BAND.min(length * 0.35 / groups as f64);
            let level = (distance * length / band) as usize;
            path.truncate(outermost + level.min(groups));
        }

        Place {
            beside: path,
            side,
            share: 0.5,
        }
    }

    /// The place that spans the whole of one side.
    pub fn place_along(&self, side: Side) -> Place {
        Place {
            beside: Path::new(),
            side,
            share: 0.5,
        }
    }

    /// The split whose boundary is the given side of window `id`, if that side
    /// is not the edge of the screen.
    pub fn boundary(&self, id: Id, side: Side) -> Option<Path> {
        let path = self.path_to(id)?;
        let mut found = None;
        let mut node = self.root.as_ref()?;
        for (depth, &child) in path.iter().enumerate() {
            let Node::Split(split) = node else { break };
            if split.axis == side.axis() && child != side.child() {
                found = Some(depth);
            }
            node = &split.children[child];
        }
        found.map(|depth| path[..depth].to_vec())
    }

    /// The ratio of the split at `path` and the length in px it divides.
    pub fn split_at(&self, path: &Path, area: Rect, gap: f64) -> Option<(f64, f64)> {
        let mut area = area;
        let mut node = self.root.as_ref()?;
        for &child in path {
            let Node::Split(split) = node else {
                return None;
            };
            area = split.divide(area, gap)[child];
            node = &split.children[child];
        }
        match node {
            Node::Split(split) => Some((split.ratio, split.length(area, gap))),
            Node::Leaf(_) => None,
        }
    }

    pub fn set_ratio(&mut self, path: &Path, ratio: f64) {
        let Some(mut node) = self.root.as_mut() else {
            return;
        };
        for &child in path {
            let Node::Split(split) = node else { return };
            node = &mut split.children[child];
        }
        if let Node::Split(split) = node {
            split.ratio = ratio.clamp(0.05, 0.95);
        }
    }

    fn path_to(&self, id: Id) -> Option<Path> {
        fn find<Id: Copy + PartialEq>(node: &Node<Id>, id: Id, path: &mut Path) -> bool {
            match node {
                Node::Leaf(other) => *other == id,
                Node::Split(split) => (0..2).any(|child| {
                    path.push(child);
                    let found = find(&split.children[child], id, path);
                    if !found {
                        path.pop();
                    }
                    found
                }),
            }
        }
        let mut path = Path::new();
        find(self.root.as_ref()?, id, &mut path).then_some(path)
    }
}

impl<Id> Split<Id> {
    /// The gap that is actually used: a tile too thin for a full gap gets a
    /// smaller one rather than spilling over its neighbours.
    fn gap(&self, area: Rect, gap: f64) -> f64 {
        gap.min((self.total(area) * 0.25).floor())
    }

    fn total(&self, area: Rect) -> f64 {
        match self.axis {
            Axis::X => area.w,
            Axis::Y => area.h,
        }
    }

    fn length(&self, area: Rect, gap: f64) -> f64 {
        self.total(area) - self.gap(area, gap)
    }

    fn divide(&self, area: Rect, gap: f64) -> [Rect; 2] {
        let gap = self.gap(area, gap);
        let length = self.total(area) - gap;
        let min = MIN_SIZE.min((length * 0.5).floor());
        let first = (length * self.ratio).round().clamp(min, length - min);
        let second = length - first;
        match self.axis {
            Axis::X => [
                Rect::new(area.x, area.y, first, area.h),
                Rect::new(area.x + first + gap, area.y, second, area.h),
            ],
            Axis::Y => [
                Rect::new(area.x, area.y, area.w, first),
                Rect::new(area.x, area.y + first + gap, area.w, second),
            ],
        }
    }
}

/// The window next to `from` on the given side: the closest one, and among
/// equally close ones the one that is most directly beside it.
pub fn neighbor<Id: Copy + PartialEq>(windows: &[(Id, Rect)], from: Id, side: Side) -> Option<Id> {
    let (_, origin) = *windows.iter().find(|(id, _)| *id == from)?;
    let direction = side.direction();
    windows
        .iter()
        .filter(|(id, _)| *id != from)
        .filter_map(|(id, rect)| {
            let ahead = (rect.center() - origin.center()).dot(direction);
            let distance = match side {
                Side::Left => origin.x - rect.max().x,
                Side::Right => rect.x - origin.max().x,
                Side::Top => origin.y - rect.max().y,
                Side::Bottom => rect.y - origin.max().y,
            };
            let overlap = match side.axis() {
                Axis::X => origin.max().y.min(rect.max().y) - origin.y.max(rect.y),
                Axis::Y => origin.max().x.min(rect.max().x) - origin.x.max(rect.x),
            };
            (ahead > 0.0 && overlap > 0.0).then_some((*id, distance.max(0.0), overlap))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)))
        .map(|(id, _, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(10.0, 40.0, 1580.0, 850.0);
    const GAP: f64 = 10.0;

    impl<Id: Copy + PartialEq> Tree<Id> {
        pub fn contains(&self, id: Id) -> bool {
            self.path_to(id).is_some()
        }
    }

    fn rect_of(tree: &Tree<u32>, id: u32) -> Rect {
        let windows = tree.arrange(AREA, GAP);
        windows.iter().find(|(other, _)| *other == id).unwrap().1
    }

    fn grown(count: u32) -> Tree<u32> {
        let mut tree = Tree::default();
        for id in 0..count {
            let place = tree.place_for_new(id.checked_sub(1), AREA, GAP);
            tree.insert(id, &place);
        }
        tree
    }

    fn assert_tiles(tree: &Tree<u32>) {
        let windows = tree.arrange(AREA, GAP);
        for (i, (_, a)) in windows.iter().enumerate() {
            assert!(a.x >= AREA.x && a.y >= AREA.y);
            assert!(a.max().x <= AREA.max().x && a.max().y <= AREA.max().y);
            assert_eq!(*a, a.round(), "tiles are aligned to whole pixels");
            for (_, b) in &windows[i + 1..] {
                let apart_x = (b.x - a.max().x).max(a.x - b.max().x);
                let apart_y = (b.y - a.max().y).max(a.y - b.max().y);
                let roomy = [a, b].iter().all(|r| r.w.min(r.h) >= 2.0 * GAP);
                let expected = if roomy { GAP } else { 0.0 };
                assert!(apart_x.max(apart_y) >= expected, "{a:?} touches {b:?}");
            }
        }
    }

    fn random(seed: &mut u64) -> f64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as f64 / (1_u64 << 53) as f64
    }

    #[test]
    fn one_window_fills_the_screen_and_more_spiral_inwards() {
        assert_eq!(rect_of(&grown(1), 0), AREA);
        let tree = grown(3);
        assert_eq!(rect_of(&tree, 0), Rect::new(10.0, 40.0, 785.0, 850.0));
        assert_eq!(rect_of(&tree, 1), Rect::new(805.0, 40.0, 785.0, 420.0));
        assert_eq!(rect_of(&tree, 2), Rect::new(805.0, 470.0, 785.0, 420.0));
    }

    #[test]
    fn windows_never_overlap_and_land_under_the_cursor() {
        let mut seed = 42;
        let mut tree = grown(1);
        let mut ids = vec![0];
        for id in 1..400 {
            if ids.len() > 7 {
                let victim = ids.swap_remove((random(&mut seed) * ids.len() as f64) as usize);
                let mut before = tree.clone();
                let place = tree.remove(victim).unwrap();
                assert!(!tree.contains(victim));
                assert_tiles(&tree);

                let mut undone = tree.clone();
                undone.insert(victim, &place);
                std::mem::swap(&mut before, &mut undone);
                assert_eq!(
                    before.arrange(AREA, GAP),
                    undone.arrange(AREA, GAP),
                    "a window can be put back exactly where it was"
                );
            }
            let point = AREA.at(vec2(random(&mut seed), random(&mut seed)));
            let place = tree.place_at(point, AREA, GAP);
            tree.insert(id, &place);
            ids.push(id);
            assert_tiles(&tree);
            let miss = rect_of(&tree, id).distance_sq(point).sqrt();
            assert!(miss <= GAP, "dropped at {point:?}, landed {miss}px away");
        }
    }

    #[test]
    fn dropping_at_a_shared_edge_makes_the_whole_group_move() {
        // 0 on the left, 1 above 2 on the right.
        let tree = grown(3);
        let right_edge = AREA.max().x;
        let drop = |x: f64| {
            let mut tree = tree.clone();
            let place = tree.place_at(vec2(x, 250.0), AREA, GAP);
            tree.insert(9, &place);
            rect_of(&tree, 9)
        };
        assert_eq!(drop(right_edge - 5.0), Rect::new(805.0, 40.0, 785.0, 850.0));
        assert_eq!(drop(right_edge - 40.0).h, 850.0, "beside 1 and 2");
        assert_eq!(drop(right_edge - 80.0).h, 420.0, "beside 1 only");
    }

    #[test]
    fn a_stale_place_still_inserts_the_window() {
        let mut tree = grown(5);
        let place = tree.remove(4).unwrap();
        tree.remove(3);
        tree.remove(2);
        tree.insert(4, &place);
        assert!(tree.contains(4));
        assert_tiles(&tree);
    }

    #[test]
    fn neighbors_are_found_by_what_is_on_screen() {
        let tree = grown(3);
        let windows = tree.arrange(AREA, GAP);
        assert_eq!(neighbor(&windows, 2, Side::Left), Some(0));
        assert_eq!(neighbor(&windows, 2, Side::Top), Some(1));
        assert_eq!(neighbor(&windows, 1, Side::Bottom), Some(2));
        assert_eq!(neighbor(&windows, 1, Side::Right), None);
        assert_eq!(neighbor(&windows, 0, Side::Top), None);
    }

    #[test]
    fn a_boundary_can_be_dragged_from_either_side() {
        let mut tree = grown(3);
        let from_left = tree.boundary(0, Side::Right).unwrap();
        assert_eq!(tree.boundary(2, Side::Left), Some(from_left.clone()));
        assert_eq!(tree.boundary(0, Side::Left), None);
        assert_eq!(tree.boundary(1, Side::Right), None);

        let (ratio, length) = tree.split_at(&from_left, AREA, GAP).unwrap();
        tree.set_ratio(&from_left, ratio + 100.0 / length);
        assert_eq!(rect_of(&tree, 0).w, 885.0);
        assert_eq!(rect_of(&tree, 2).w, 685.0);
    }

    #[test]
    fn swapping_exchanges_two_windows_and_nothing_else() {
        let mut tree = grown(4);
        let before = tree.arrange(AREA, GAP);
        tree.swap(0, 3);
        assert_eq!(rect_of(&tree, 0), before[3].1);
        assert_eq!(rect_of(&tree, 3), before[0].1);
        assert_eq!(rect_of(&tree, 1), before[1].1);
    }
}
