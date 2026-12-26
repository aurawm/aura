//! Tiling: a binary tree of splits in which every leaf is a slot. A slot has one
//! window in it, or several as tabs.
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
/// A window dropped this far from all edges of a tile, as a fraction of its size,
/// becomes a tab.
const TAB_ZONE: f64 = 0.3;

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
    /// The windows in a slot, in the order of their tabs. There is at least one.
    Slot(Vec<Id>),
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
pub struct Place<Id> {
    /// The window whose slot it shares, and its position among the tabs there.
    /// If that window is gone the rest applies.
    tab: Option<(Id, usize)>,
    /// The slot or group of slots that makes room.
    beside: Path,
    side: Side,
    /// Share of the space the new window gets.
    share: f64,
}

impl<Id: Copy> Place<Id> {
    /// The window it shares a slot with.
    pub fn companion(&self) -> Option<Id> {
        self.tab.map(|(id, _)| id)
    }

    /// Next to the slot instead of in it.
    pub fn outside(self, side: Side) -> Self {
        Self {
            tab: None,
            side,
            share: 0.5,
            ..self
        }
    }
}

/// What it takes to put a window into a slot that is taken.
#[derive(Debug, Clone, Copy)]
pub struct Tabs<Id> {
    /// How much of a slot, from the top, the tabs take up, in px.
    pub height: f64,
    /// A window that has tabs already because the new one is about to join it.
    pub offered: Option<Id>,
}

impl<Id: Copy + PartialEq> Tabs<Id> {
    /// The part of a slot that belongs to the tabs.
    fn height_in(&self, ids: &[Id], slot: Rect) -> f64 {
        let has_tabs = ids.len() > 1 || self.offered.is_some_and(|id| ids.contains(&id));
        if has_tabs {
            self.height.min(slot.h)
        } else {
            0.0
        }
    }
}

/// Which of `count` tabs along the top of `slot` is at `x`.
pub fn tab_index(slot: Rect, count: usize, x: f64) -> usize {
    let along = (x - slot.x) / slot.w.max(1.0) * count as f64;
    (along.max(0.0) as usize).min(count.saturating_sub(1))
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
    pub fn insert(&mut self, id: Id, place: &Place<Id>) {
        if let Some((companion, index)) = place.tab
            && let Some(tabs) = self.slot_mut(companion)
        {
            tabs.insert(index.min(tabs.len()), id);
            return;
        }
        let new = Node::Slot(vec![id]);
        let Some(mut node) = self.root.as_mut() else {
            self.root = Some(new);
            return;
        };
        for &child in &place.beside {
            match node {
                Node::Split(split) => node = &mut split.children[child],
                Node::Slot(_) => break,
            }
        }
        let old = std::mem::replace(node, Node::Slot(Vec::new()));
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
    pub fn remove(&mut self, id: Id) -> Option<Place<Id>> {
        fn remove<Id: Copy + PartialEq>(node: &mut Node<Id>, id: Id) -> Option<Place<Id>> {
            let Node::Split(split) = node else {
                return None;
            };
            for child in 0..2 {
                if split.children[child].is_only(id) {
                    let share = [split.ratio, 1.0 - split.ratio][child];
                    let side = Side::of_child(split.axis, child);
                    let gone = Node::Slot(Vec::new());
                    let survivor = std::mem::replace(&mut split.children[1 - child], gone);
                    *node = survivor;
                    return Some(Place {
                        tab: None,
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

        let slot = Place {
            tab: None,
            beside: self.path_to(id)?,
            side: Side::Right,
            share: 0.5,
        };
        if let Some(tabs) = self.slot_mut(id).filter(|tabs| tabs.len() > 1) {
            let index = tabs.iter().position(|other| *other == id)?;
            tabs.remove(index);
            return Some(Place {
                tab: Some((tabs[0], index)),
                ..slot
            });
        }
        let root = self.root.as_mut()?;
        if root.is_only(id) {
            self.root = None;
            return Some(slot);
        }
        remove(root, id)
    }

    /// Exchanges the slots of two windows, along with whatever shares them.
    pub fn swap(&mut self, a: Id, b: Id) {
        let (first, second) = (self.tabs(a).to_vec(), self.tabs(b).to_vec());
        if first.is_empty() || second.is_empty() || first == second {
            return;
        }
        // Both are found before either moves, or the second one would be found
        // where the first one went.
        let paths = [self.path_to(a), self.path_to(b)];
        for (path, tabs) in paths.iter().flatten().zip([second, first]) {
            if let Some(Node::Slot(slot)) = self.node_mut(path) {
                *slot = tabs;
            }
        }
    }

    /// The windows in the same slot as `id`, itself included, in the order of
    /// their tabs.
    pub fn tabs(&self, id: Id) -> &[Id] {
        fn find<Id: Copy + PartialEq>(node: &Node<Id>, id: Id) -> Option<&[Id]> {
            match node {
                Node::Slot(ids) => ids.contains(&id).then_some(ids),
                Node::Split(split) => split.children.iter().find_map(|child| find(child, id)),
            }
        }
        (self.root.as_ref())
            .and_then(|root| find(root, id))
            .unwrap_or_default()
    }

    fn slot_mut(&mut self, id: Id) -> Option<&mut Vec<Id>> {
        let path = self.path_to(id)?;
        match self.node_mut(&path)? {
            Node::Slot(ids) => Some(ids),
            Node::Split(_) => None,
        }
    }

    fn node_mut(&mut self, path: &Path) -> Option<&mut Node<Id>> {
        let mut node = self.root.as_mut()?;
        for &child in path {
            let Node::Split(split) = node else {
                return None;
            };
            node = &mut split.children[child];
        }
        Some(node)
    }

    /// Where every slot goes when the tree fills `area`, and what is in it.
    pub fn arrange(&self, area: Rect, gap: f64) -> Vec<(&[Id], Rect)> {
        fn arrange<'a, Id>(
            node: &'a Node<Id>,
            area: Rect,
            gap: f64,
            out: &mut Vec<(&'a [Id], Rect)>,
        ) {
            match node {
                Node::Slot(ids) => out.push((ids, area)),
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

    /// Where a new window goes: it splits the slot of `beside`, or the last one,
    /// along its longer side. If there are tabs in it, it becomes one of them.
    pub fn place_for_new(&self, beside: Option<Id>, area: Rect, gap: f64) -> Place<Id> {
        let slots = self.arrange(area, gap);
        let target = beside
            .and_then(|id| slots.iter().find(|(ids, _)| ids.contains(&id)))
            .or(slots.last());
        let side = match target {
            Some((_, rect)) if rect.h > rect.w => Side::Bottom,
            _ => Side::Right,
        };
        let last = target.and_then(|(ids, _)| ids.last().copied());
        let neighbour = beside
            .filter(|id| target.is_some_and(|(ids, _)| ids.contains(id)))
            .or(last);
        Place {
            tab: neighbour
                .filter(|_| target.is_some_and(|(ids, _)| ids.len() > 1))
                .and_then(|id| self.place_among(id)?.tab),
            beside: neighbour
                .and_then(|id| self.path_to(id))
                .unwrap_or_default(),
            side,
            share: 0.5,
        }
    }

    /// The place right after `id` among the tabs in its slot.
    pub fn place_among(&self, id: Id) -> Option<Place<Id>> {
        let index = self.tabs(id).iter().position(|other| *other == id)?;
        Some(Place {
            tab: Some((id, index + 1)),
            beside: self.path_to(id)?,
            side: Side::Right,
            share: 0.5,
        })
    }

    /// The place among the tabs that are at `point`, if there are any.
    pub fn place_among_tabs_at(
        &self,
        point: Vec2,
        area: Rect,
        gap: f64,
        tabs: Tabs<Id>,
    ) -> Option<Place<Id>> {
        let slots = self.arrange(area, gap);
        let (ids, slot) = (slots.into_iter()).find(|(_, slot)| slot.contains(point))?;
        if point.y - slot.y >= tabs.height_in(ids, slot) {
            return None;
        }
        // It will have a tab as well, and that should be at the cursor.
        let index = tab_index(slot, ids.len() + 1, point.x);
        Some(Place {
            tab: Some((ids[0], index)),
            ..self.place_among(ids[0])?
        })
    }

    /// Where a window dropped at `point` goes: into the half of the tile under
    /// the cursor that is closest to it. Right at an edge shared by several
    /// nested groups, the outermost group makes room instead, so that every
    /// arrangement can be reached by dragging. In the middle of a tile it
    /// becomes a tab, if `tabs` allows for that.
    pub fn place_at(&self, point: Vec2, area: Rect, gap: f64, tabs: Option<Tabs<Id>>) -> Place<Id> {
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
        let ids = match node {
            Some(Node::Slot(ids)) => ids.as_slice(),
            _ => &[],
        };
        // Tabs that are only offered do not count. If they moved the middle of the
        // tile the cursor might not be in it any more, the offer would be taken back,
        // and that would put the cursor into the middle again.
        let there = tabs.map(|tabs| Tabs {
            offered: None,
            ..tabs
        });
        let head = there.map_or(0.0, |tabs| tabs.height_in(ids, tile));
        let below = Rect::new(tile.x, tile.y + head, tile.w, tile.h - head);
        let uv = below.uv_of(point);
        let (side, distance) = [
            (Side::Left, uv.x),
            (Side::Right, 1.0 - uv.x),
            (Side::Top, uv.y),
            (Side::Bottom, 1.0 - uv.y),
        ]
        .into_iter()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("there are four sides");
        if tabs.is_some()
            && distance > TAB_ZONE
            && let Some(place) = ids.last().and_then(|last| self.place_among(*last))
        {
            return place;
        }

        // Groups that share this edge with the tile, outermost first.
        let outermost = rects
            .iter()
            .position(|rect| (side.edge_of(*rect) - side.edge_of(tile)).abs() < 0.5)
            .unwrap_or(path.len());
        let groups = path.len() - outermost;
        if groups > 0 {
            let length = match side.axis() {
                Axis::X => below.w,
                Axis::Y => below.h,
            };
            let band = GROUP_BAND.min(length * 0.35 / groups as f64);
            let level = (distance.max(0.0) * length / band) as usize;
            path.truncate(outermost + level.min(groups));
        }

        Place {
            tab: None,
            beside: path,
            side,
            share: 0.5,
        }
    }

    /// The place that spans the whole of one side.
    pub fn place_along(&self, side: Side) -> Place<Id> {
        Place {
            tab: None,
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
            Node::Slot(_) => None,
        }
    }

    pub fn set_ratio(&mut self, path: &Path, ratio: f64) {
        if let Some(Node::Split(split)) = self.node_mut(path) {
            split.ratio = ratio.clamp(0.05, 0.95);
        }
    }

    fn path_to(&self, id: Id) -> Option<Path> {
        fn find<Id: Copy + PartialEq>(node: &Node<Id>, id: Id, path: &mut Path) -> bool {
            match node {
                Node::Slot(ids) => ids.contains(&id),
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

impl<Id: PartialEq> Node<Id> {
    /// Whether this is a slot with nothing but `id` in it.
    fn is_only(&self, id: Id) -> bool {
        matches!(self, Node::Slot(ids) if *ids == [id])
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
        let slot = windows.iter().find(|(ids, _)| ids.contains(&id));
        slot.unwrap().1
    }

    const TABS: Tabs<u32> = Tabs {
        height: 28.0,
        offered: None,
    };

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
                let before = tree.clone();
                let place = tree.remove(victim).unwrap();
                assert!(!tree.contains(victim));
                assert_tiles(&tree);

                let mut undone = tree.clone();
                undone.insert(victim, &place);
                assert_eq!(
                    before.arrange(AREA, GAP),
                    undone.arrange(AREA, GAP),
                    "a window can be put back exactly where it was"
                );
            }
            let point = AREA.at(vec2(random(&mut seed), random(&mut seed)));
            let tabs = (random(&mut seed) < 0.5).then_some(TABS);
            let place = tree.place_at(point, AREA, GAP, tabs);
            assert!(tabs.is_some() || place.companion().is_none());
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
            let place = tree.place_at(vec2(x, 250.0), AREA, GAP, None);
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
        let slots = tree.arrange(AREA, GAP);
        let windows: Vec<_> = slots.iter().map(|(ids, rect)| (ids[0], *rect)).collect();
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
        let before = [0, 1, 3].map(|id| rect_of(&tree, id));
        tree.swap(0, 3);
        assert_eq!([3, 1, 0].map(|id| rect_of(&tree, id)), before);
    }

    /// 0 on the left, and on the right 1 with two more as tabs.
    fn with_tabs() -> Tree<u32> {
        let mut tree = grown(2);
        for id in [2, 3] {
            let place = tree.place_among(id - 1).unwrap();
            tree.insert(id, &place);
        }
        tree
    }

    #[test]
    fn a_window_dropped_on_the_middle_of_another_becomes_a_tab() {
        let mut tree = grown(2);
        let middle = rect_of(&tree, 1).center();
        assert_eq!(
            tree.place_at(middle, AREA, GAP, None).companion(),
            None,
            "only if that was wanted"
        );
        let place = tree.place_at(middle, AREA, GAP, Some(TABS));
        tree.insert(2, &place);
        assert_eq!(tree.tabs(1), [1, 2]);
        assert_eq!(rect_of(&tree, 2), rect_of(&tree, 1));

        let near_the_edge = rect_of(&tree, 1).at(vec2(0.2, 0.5));
        let place = tree.place_at(near_the_edge, AREA, GAP, Some(TABS));
        assert_eq!(place.companion(), None);
    }

    #[test]
    fn a_tab_goes_where_the_cursor_is_among_the_others() {
        let tree = with_tabs();
        let slot = rect_of(&tree, 1);
        let at = |x: f64, y: f64| {
            let point = vec2(slot.x + slot.w * x, slot.y + y);
            let place = tree.place_among_tabs_at(point, AREA, GAP, TABS)?;
            let mut tree = tree.clone();
            tree.insert(9, &place);
            Some(tree.tabs(9).to_vec())
        };
        assert_eq!(at(0.1, 5.0), Some(vec![9, 1, 2, 3]));
        assert_eq!(at(0.6, 5.0), Some(vec![1, 2, 9, 3]));
        assert_eq!(at(0.99, 5.0), Some(vec![1, 2, 3, 9]));
        assert_eq!(at(0.6, 40.0), None, "below the tabs");

        // A window has no tabs, unless one is being offered.
        let point = rect_of(&tree, 0).at(vec2(0.1, 0.01));
        let offered = Tabs {
            offered: Some(0),
            ..TABS
        };
        let place = |tabs| tree.place_among_tabs_at(point, AREA, GAP, tabs);
        assert_eq!(place(TABS), None);
        assert_eq!(place(offered).unwrap().tab, Some((0, 0)));
    }

    #[test]
    fn new_windows_join_tabs_but_never_start_them() {
        let mut tree = with_tabs();
        let slots = tree.arrange(AREA, GAP).len();
        let place = tree.place_for_new(Some(2), AREA, GAP);
        tree.insert(4, &place);
        assert_eq!(tree.tabs(4), [1, 2, 4, 3], "right after the one in use");
        assert_eq!(tree.arrange(AREA, GAP).len(), slots);

        let place = tree.place_for_new(Some(0), AREA, GAP);
        tree.insert(5, &place);
        assert_eq!(tree.tabs(5), [5]);
    }

    #[test]
    fn a_tab_can_leave_and_come_back() {
        let tree = with_tabs();
        for id in 1..=3 {
            let mut changed = tree.clone();
            let place = changed.remove(id).unwrap();
            assert_eq!(changed.tabs(id), []);
            let mut next_to_it = changed.clone();
            changed.insert(id, &place);
            assert_eq!(changed, tree);

            next_to_it.insert(id, &place.outside(Side::Left));
            assert_eq!(next_to_it.tabs(id), [id]);
            assert_eq!(rect_of(&next_to_it, id).x, rect_of(&tree, id).x);
            assert_tiles(&next_to_it);
        }

        // Nobody is left to share a slot with.
        let mut tree = grown(2);
        let place = tree.place_among(1).unwrap();
        tree.remove(1);
        tree.insert(2, &place);
        assert_eq!(tree.tabs(2), [2]);
    }

    #[test]
    fn swapping_takes_everything_in_a_slot_along() {
        let mut tree = with_tabs();
        let (alone, shared) = (rect_of(&tree, 0), rect_of(&tree, 1));
        tree.swap(0, 2);
        assert_eq!(rect_of(&tree, 0), shared);
        assert_eq!(rect_of(&tree, 2), alone);
        assert_eq!(tree.tabs(1), [1, 2, 3]);
        let before = tree.clone();
        tree.swap(1, 3);
        assert_eq!(tree, before, "they are in the same slot");
    }
}
