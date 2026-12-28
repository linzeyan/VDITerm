use std::cmp::Reverse;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Area {
    pub fn halves(self, beside: bool, share: f32) -> [Area; 2] {
        if beside {
            let w = (self.w as f32 * share) as usize;
            [Area { w, ..self }, Area { x: self.x + w, w: self.w - w, ..self }]
        } else {
            let h = (self.h as f32 * share) as usize;
            [Area { h, ..self }, Area { y: self.y + h, h: self.h - h, ..self }]
        }
    }

    pub fn inside(self, border: usize) -> Area {
        let (w, h) = (self.w.saturating_sub(2 * border), self.h.saturating_sub(2 * border));
        Area { x: self.x + border, y: self.y + border, w, h }
    }

    pub fn contains(self, x: f64, y: f64) -> bool {
        let within = |at: f64, start: usize, length: usize| at >= start as f64 && at < (start + length) as f64;
        within(x, self.x, self.w) && within(y, self.y, self.h)
    }

    pub fn center(self) -> (f64, f64) {
        ((self.x + self.w / 2) as f64, (self.y + self.h / 2) as f64)
    }
}

/// How a tab is divided. Panes are known by their session's id.
#[derive(Debug, PartialEq)]
pub enum Tree {
    Pane(usize),
    /// A pane that takes no space until the user wants to see it again.
    Folded(usize),
    /// `share` is how much of the space the first one gets, out of 1.
    Split {
        beside: bool,
        share: f32,
        halves: Box<[Tree; 2]>,
    },
}

impl Tree {
    /// Where the panes are, without the folded ones.
    pub fn areas(&self, area: Area) -> Vec<(usize, Area)> {
        match self {
            Tree::Pane(id) => vec![(*id, area)],
            Tree::Folded(_) => Vec::new(),
            Tree::Split { beside, share, halves } => halves
                .iter()
                .zip(parts(halves, area, *beside, *share))
                .flat_map(|(half, area)| half.areas(area))
                .collect(),
        }
    }

    /// All panes, also the folded ones.
    pub fn ids(&self) -> Vec<usize> {
        match self {
            Tree::Pane(id) | Tree::Folded(id) => vec![*id],
            Tree::Split { halves, .. } => halves.iter().flat_map(Tree::ids).collect(),
        }
    }

    /// The panes that are not folded.
    pub fn shown(&self) -> Vec<usize> {
        self.areas(Area::default()).into_iter().map(|(id, _)| id).collect()
    }

    /// Whether all of it is folded.
    fn hidden(&self) -> bool {
        match self {
            Tree::Pane(_) => false,
            Tree::Folded(_) => true,
            Tree::Split { halves, .. } => halves.iter().all(Tree::hidden),
        }
    }

    /// Fold all panes but these.
    pub fn show(&mut self, these: impl Fn(usize) -> bool + Copy) {
        match self {
            Tree::Pane(id) | Tree::Folded(id) => {
                *self = if these(*id) { Tree::Pane(*id) } else { Tree::Folded(*id) };
            }
            Tree::Split { halves, .. } => halves.iter_mut().for_each(|half| half.show(these)),
        }
    }

    /// The first folded pane after this one, starting over at the end.
    fn next_folded(&self, id: usize) -> Option<usize> {
        let (mut ids, shown) = (self.ids(), self.shown());
        let at = ids.iter().position(|pane| *pane == id)?;
        ids.rotate_left(at);
        ids.into_iter().find(|id| !shown.contains(id))
    }

    /// Fold a pane, or show all panes if any is folded. Returns the one to go to, or None for a pane alone in its tab.
    pub fn fold(&mut self, area: Area, id: usize) -> Option<usize> {
        if let Some(back) = self.next_folded(id) {
            self.show(|_| true);
            return Some(back);
        }
        let panes = self.areas(area);
        let (x, y) = panes.iter().find(|(pane, _)| *pane == id).filter(|_| panes.len() > 1)?.1.center();
        self.show(|pane| pane != id);
        self.at(area, x, y)
    }

    /// Fold all panes but one: the next folded one, or this one if none is. Returns it, or None for a pane alone in its
    /// tab.
    pub fn fill(&mut self, id: usize) -> Option<usize> {
        let one = self.next_folded(id).or((self.ids().len() > 1).then_some(id))?;
        self.show(|pane| pane == one);
        Some(one)
    }

    /// The pane at a point, or the first one.
    pub fn at(&self, area: Area, x: f64, y: f64) -> Option<usize> {
        let panes = self.areas(area);
        panes.iter().find(|(_, area)| area.contains(x, y)).or(panes.first()).map(|(id, _)| *id)
    }

    pub fn split(&mut self, id: usize, new: usize, beside: bool) {
        match self {
            Tree::Pane(pane) if *pane == id => {
                let halves = Box::new([Tree::Pane(id), Tree::Pane(new)]);
                *self = Tree::Split { beside, share: 0.5, halves };
            }
            Tree::Pane(_) | Tree::Folded(_) => {}
            Tree::Split { halves, .. } => halves.iter_mut().for_each(|half| half.split(id, new, beside)),
        }
    }

    /// Add a number to all ids.
    pub fn shift(&mut self, by: usize) {
        match self {
            Tree::Pane(id) | Tree::Folded(id) => *id += by,
            Tree::Split { halves, .. } => halves.iter_mut().for_each(|half| half.shift(by)),
        }
    }

    /// What is left without that pane: its neighbour takes over the space.
    pub fn remove(self, id: usize) -> Option<Tree> {
        match self {
            Tree::Pane(pane) | Tree::Folded(pane) => (pane != id).then_some(self),
            Tree::Split { beside, share, halves } => {
                let [first, second] = *halves;
                match (first.remove(id), second.remove(id)) {
                    (Some(first), Some(second)) => {
                        Some(Tree::Split { beside, share, halves: Box::new([first, second]) })
                    }
                    (first, second) => first.or(second),
                }
            }
        }
    }

    /// The divider within `reach` of a point: the first pane after it, and whether the panes are side by side.
    pub fn divider(&self, area: Area, at: (f64, f64), reach: usize) -> Option<(usize, bool)> {
        let Tree::Split { beside, share, halves } = self else { return None };
        let parts = parts(halves, area, *beside, *share);
        let near = if *beside {
            Area { x: parts[1].x.saturating_sub(reach), w: 2 * reach, ..area }
        } else {
            Area { y: parts[1].y.saturating_sub(reach), h: 2 * reach, ..area }
        };
        if near.contains(at.0, at.1) && !halves.iter().any(Tree::hidden) {
            return Some((halves[1].ids()[0], *beside));
        }
        halves.iter().zip(parts).find_map(|(half, area)| half.divider(area, at, reach))
    }

    /// Move the divider before `pane` to a point, but leave every pane its `smallest` width and height.
    /// Returns whether it moved.
    pub fn drag(&mut self, area: Area, pane: usize, at: (f64, f64), smallest: (usize, usize)) -> bool {
        let Tree::Split { beside, share, halves } = self else { return false };
        if halves[1].ids()[0] != pane {
            let parts = parts(halves, area, *beside, *share);
            return halves.iter_mut().zip(parts).any(|(half, area)| half.drag(area, pane, at, smallest));
        }
        let (at, length, smallest) = if *beside {
            (at.0 - area.x as f64, area.w as f32, smallest.0)
        } else {
            (at.1 - area.y as f64, area.h as f32, smallest.1)
        };
        let [first, second] = halves.each_ref().map(|half| half.least(*beside, smallest) / length);
        if first + second > 1.0 {
            return false;
        }
        let new = (at as f32 / length).clamp(first, 1.0 - second);
        new != std::mem::replace(share, new)
    }

    /// The width (or height) needed to give every pane at least `smallest`.
    fn least(&self, width: bool, smallest: usize) -> f32 {
        // Shares are rounded down to whole pixels.
        let Tree::Split { beside, share, halves } = self else { return smallest as f32 + 1.0 };
        let [first, second] = halves.each_ref().map(|half| half.least(width, smallest));
        if *beside == width { (first / share).max(second / (1.0 - share)) } else { first.max(second) }
    }
}

/// The space of both halves. One with nothing to show leaves it to the other.
fn parts(halves: &[Tree; 2], area: Area, beside: bool, share: f32) -> [Area; 2] {
    let share = match halves.each_ref().map(Tree::hidden) {
        [true, _] => 0.0,
        [_, true] => 1.0,
        _ => share,
    };
    area.halves(beside, share)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The nearest pane on that side, preferring the one with the longest shared edge.
pub fn neighbour(areas: &[(usize, Area)], from: usize, direction: Direction) -> Option<usize> {
    let from = areas.iter().find(|(id, _)| *id == from)?.1;
    let shared = |a: Area| {
        let overlap =
            |a: usize, a_len: usize, b: usize, b_len: usize| (a + a_len).min(b + b_len).saturating_sub(a.max(b));
        match direction {
            Direction::Left | Direction::Right => overlap(from.y, from.h, a.y, a.h),
            Direction::Up | Direction::Down => overlap(from.x, from.w, a.x, a.w),
        }
    };
    let gap = |a: Area| match direction {
        Direction::Left => from.x.checked_sub(a.x + a.w),
        Direction::Right => a.x.checked_sub(from.x + from.w),
        Direction::Up => from.y.checked_sub(a.y + a.h),
        Direction::Down => a.y.checked_sub(from.y + from.h),
    };
    let candidates = areas.iter().filter(|(_, a)| shared(*a) > 0);
    candidates.filter_map(|&(id, a)| Some((gap(a)?, Reverse(shared(a)), id))).min().map(|(_, _, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Area = Area { x: 0, y: 32, w: 101, h: 80 };

    /// 1 on the left; 2 above 3 on the right.
    fn three() -> Tree {
        let mut tree = Tree::Pane(1);
        tree.split(1, 2, true);
        tree.split(2, 3, false);
        tree
    }

    #[test]
    fn panes_fill_the_window_without_overlap() {
        let areas = three().areas(WINDOW);
        assert_eq!(areas.iter().map(|(_, a)| a.w * a.h).sum::<usize>(), WINDOW.w * WINDOW.h);
        assert_eq!(areas[0], (1, Area { x: 0, y: 32, w: 50, h: 80 }));
        assert_eq!(areas[2], (3, Area { x: 50, y: 72, w: 51, h: 40 }));
    }

    #[test]
    fn closing_a_pane_gives_its_space_to_the_neighbour() {
        let tree = three().remove(2).unwrap();
        assert_eq!(tree.areas(WINDOW)[1], (3, Area { x: 50, y: 32, w: 51, h: 80 }));
        let tree = tree.remove(1).unwrap();
        assert_eq!(tree.areas(WINDOW), [(3, WINDOW)]);
        assert_eq!(tree.remove(3), None);
    }

    #[test]
    fn a_divider_follows_the_pointer_and_only_its_own_panes_change() {
        let mut tree = three();
        assert_eq!(tree.divider(WINDOW, (52.0, 40.0), 4), Some((2, true)));
        assert_eq!(tree.divider(WINDOW, (80.0, 70.0), 4), Some((3, false)));
        assert_eq!(tree.divider(WINDOW, (20.0, 72.0), 4), None, "it ends at the left pane");
        assert!(tree.drag(WINDOW, 3, (80.0, 52.0), (10, 10)));
        assert!(!tree.drag(WINDOW, 3, (80.0, 52.0), (10, 10)));
        let areas = tree.areas(WINDOW);
        assert_eq!(areas[0].1, Area { x: 0, y: 32, w: 50, h: 80 });
        assert_eq!(areas[1].1, Area { x: 50, y: 32, w: 51, h: 20 });
        assert_eq!(areas[2].1, Area { x: 50, y: 52, w: 51, h: 60 });
    }

    #[test]
    fn dragging_too_far_leaves_every_pane_its_smallest_size() {
        let mut tree = three();
        tree.split(2, 4, true);
        for x in [-500.0, 0.0, 100.0, 9000.0] {
            for y in [-500.0, 60.0, 9000.0] {
                for (pane, ..) in tree.areas(WINDOW) {
                    tree.drag(WINDOW, pane, (x, y), (12, 9));
                    let areas = tree.areas(WINDOW);
                    assert!(areas.iter().all(|(_, a)| a.w >= 12 && a.h >= 9), "{pane} to {x},{y}: {areas:?}");
                }
            }
        }
        let small = Area { w: 30, ..WINDOW };
        assert!(!tree.drag(small, 2, (5.0, 40.0), (12, 9)), "no room at all");
    }

    #[test]
    fn a_folded_pane_leaves_its_space_and_comes_back_to_the_same_place() {
        let mut tree = three();
        tree.drag(WINDOW, 2, (30.0, 40.0), (10, 10));
        let before = tree.areas(WINDOW);
        assert!(tree.fold(WINDOW, 1).is_some_and(|id| id != 1));
        assert_eq!(tree.areas(WINDOW), [(2, Area { h: 40, ..WINDOW }), (3, Area { y: 72, h: 40, ..WINDOW })]);
        assert_eq!(tree.ids(), [1, 2, 3], "it still runs, and is saved and closed with its tab");
        assert_eq!(tree.fold(WINDOW, 3), Some(1), "the user is back in it");
        assert_eq!(tree.areas(WINDOW), before);
    }

    #[test]
    fn one_pane_after_another_fills_the_tab() {
        let mut tree = three();
        for (from, to) in [(2, 2), (2, 3), (3, 1), (1, 2)] {
            assert_eq!(tree.fill(from), Some(to));
            assert_eq!(tree.areas(WINDOW), [(to, WINDOW)]);
        }
        assert_eq!(tree.fold(WINDOW, 2), Some(3));
        assert_eq!(tree, three());
        tree.fold(WINDOW, 1);
        assert_eq!(tree.fill(2), Some(1), "the one that was folded, not the one the user is in");
    }

    #[test]
    fn a_pane_alone_in_its_tab_is_never_folded() {
        let mut tree = Tree::Pane(1);
        assert_eq!((tree.fold(WINDOW, 1), tree.fill(1)), (None, None));
        assert_eq!(tree, Tree::Pane(1));
    }

    #[test]
    fn only_dividers_between_two_panes_that_are_shown_can_be_dragged() {
        let mut tree = three();
        tree.fold(WINDOW, 1);
        for x in [0.0, 50.0, 100.0] {
            assert_eq!(tree.divider(WINDOW, (x, 40.0), 4), None);
        }
        assert_eq!(tree.divider(WINDOW, (10.0, 72.0), 4), Some((3, false)), "it is as wide as the window now");
        assert!(tree.drag(WINDOW, 3, (10.0, 52.0), (10, 10)));
        assert_eq!(tree.areas(WINDOW)[0], (2, Area { h: 20, ..WINDOW }));
    }

    #[test]
    fn arrows_go_to_the_pane_on_that_side() {
        let areas = three().areas(WINDOW);
        assert_eq!(neighbour(&areas, 3, Direction::Up), Some(2));
        assert_eq!(neighbour(&areas, 3, Direction::Left), Some(1));
        assert_eq!(neighbour(&areas, 2, Direction::Down), Some(3));
        assert_eq!(neighbour(&areas, 1, Direction::Left), None);
        assert!(neighbour(&areas, 1, Direction::Right).is_some());
    }
}
