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
    /// `share` is how much of the space the first one gets, out of 1.
    Split {
        beside: bool,
        share: f32,
        halves: Box<[Tree; 2]>,
    },
}

impl Tree {
    pub fn areas(&self, area: Area) -> Vec<(usize, Area)> {
        match self {
            Tree::Pane(id) => vec![(*id, area)],
            Tree::Split { beside, share, halves } => {
                halves.iter().zip(area.halves(*beside, *share)).flat_map(|(half, area)| half.areas(area)).collect()
            }
        }
    }

    pub fn ids(&self) -> Vec<usize> {
        self.areas(Area::default()).into_iter().map(|(id, _)| id).collect()
    }

    pub fn split(&mut self, id: usize, new: usize, beside: bool) {
        match self {
            Tree::Pane(pane) if *pane == id => {
                let halves = Box::new([Tree::Pane(id), Tree::Pane(new)]);
                *self = Tree::Split { beside, share: 0.5, halves };
            }
            Tree::Pane(_) => {}
            Tree::Split { halves, .. } => halves.iter_mut().for_each(|half| half.split(id, new, beside)),
        }
    }

    /// Add a number to all ids.
    pub fn shift(&mut self, by: usize) {
        match self {
            Tree::Pane(id) => *id += by,
            Tree::Split { halves, .. } => halves.iter_mut().for_each(|half| half.shift(by)),
        }
    }

    /// What is left without that pane: its neighbour takes over the space.
    pub fn remove(self, id: usize) -> Option<Tree> {
        match self {
            Tree::Pane(pane) => (pane != id).then_some(self),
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
        let parts = area.halves(*beside, *share);
        let near = if *beside {
            Area { x: parts[1].x.saturating_sub(reach), w: 2 * reach, ..area }
        } else {
            Area { y: parts[1].y.saturating_sub(reach), h: 2 * reach, ..area }
        };
        if near.contains(at.0, at.1) {
            return Some((halves[1].ids()[0], *beside));
        }
        halves.iter().zip(parts).find_map(|(half, area)| half.divider(area, at, reach))
    }

    /// Move the divider before `pane` to a point, but leave every pane its `smallest` width and height.
    /// Returns whether it moved.
    pub fn drag(&mut self, area: Area, pane: usize, at: (f64, f64), smallest: (usize, usize)) -> bool {
        let Tree::Split { beside, share, halves } = self else { return false };
        if halves[1].ids()[0] != pane {
            let parts = area.halves(*beside, *share);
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
    fn arrows_go_to_the_pane_on_that_side() {
        let areas = three().areas(WINDOW);
        assert_eq!(neighbour(&areas, 3, Direction::Up), Some(2));
        assert_eq!(neighbour(&areas, 3, Direction::Left), Some(1));
        assert_eq!(neighbour(&areas, 2, Direction::Down), Some(3));
        assert_eq!(neighbour(&areas, 1, Direction::Left), None);
        assert!(neighbour(&areas, 1, Direction::Right).is_some());
    }
}
