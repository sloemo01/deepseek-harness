//! Dock hit-testing, pane constraints, and floating geometry.

mod layout;

pub use layout::*;

pub const MAX_DOCK_PANES: usize = 4;
pub const MIN_PANE_FRACTION: f64 = 0.12;
pub const DOCK_EDGE_FRACTION: f64 = 0.25;
pub const DRAG_THRESHOLD: f64 = 4.;
pub const FLOAT_RESISTANCE: f64 = 120.;
pub const FLOAT_DEFAULT_SIZE: Size = Size {
    width: 380.,
    height: 300.,
};
pub const FLOAT_MIN_SIZE: Size = Size {
    width: 220.,
    height: 140.,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Before,
    After,
}

impl Zone {
    pub fn split(self) -> Option<(Axis, Direction)> {
        Some(match self {
            Self::Center => return None,
            Self::Left => (Axis::Row, Direction::Before),
            Self::Right => (Axis::Row, Direction::After),
            Self::Top => (Axis::Column, Direction::Before),
            Self::Bottom => (Axis::Column, Direction::After),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub size: Size,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatBounds {
    pub top: f64,
    pub size: Size,
}

impl Rect {
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x
            && x <= self.x + self.size.width
            && y >= self.y
            && y <= self.y + self.size.height
    }

    pub fn zone(self, x: f64, y: f64, edge: f64) -> Zone {
        if self.size.width <= 0. || self.size.height <= 0. {
            return Zone::Center;
        }
        let x = (x - self.x) / self.size.width;
        let y = (y - self.y) / self.size.height;
        let mut closest = (x, Zone::Left);
        for candidate in [
            (1. - x, Zone::Right),
            (y, Zone::Top),
            (1. - y, Zone::Bottom),
        ] {
            if candidate.0 < closest.0 {
                closest = candidate;
            }
        }
        if closest.0 < edge {
            closest.1
        } else {
            Zone::Center
        }
    }

    pub fn moved(self, dx: f64, dy: f64) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    pub fn resized(self, dx: f64, dy: f64, min: Size) -> Self {
        Self {
            size: Size {
                width: min.width.max(self.size.width + dx),
                height: min.height.max(self.size.height + dy),
            },
            ..self
        }
    }

    pub fn legal(self, bounds: FloatBounds) -> Self {
        let width = self.size.width.min(bounds.size.width);
        let height = self.size.height.min(bounds.size.height - bounds.top);
        Self {
            x: 0_f64.max(self.x.min(bounds.size.width - width)),
            y: bounds.top.max(self.y.min(bounds.size.height - height)),
            size: Size { width, height },
        }
    }

    pub fn resisted(self, bounds: FloatBounds) -> Self {
        let legal = self.legal(bounds);
        let resist = |delta: f64| FLOAT_RESISTANCE * delta / (FLOAT_RESISTANCE + delta.abs());
        legal.moved(resist(self.x - legal.x), resist(self.y - legal.y))
    }

    pub fn unresisted(self, bounds: FloatBounds) -> Self {
        let legal = self.legal(bounds);
        let unresist = |delta: f64| {
            let shown = delta.abs().min(FLOAT_RESISTANCE * 0.99);
            delta.signum() * FLOAT_RESISTANCE * shown / (FLOAT_RESISTANCE - shown)
        };
        legal.moved(unresist(self.x - legal.x), unresist(self.y - legal.y))
    }

    pub fn bounded_resize(self, bounds: FloatBounds, min: Size) -> Self {
        Self {
            size: Size {
                width: min
                    .width
                    .max(self.size.width.min(bounds.size.width - self.x)),
                height: min
                    .height
                    .max(self.size.height.min(bounds.size.height - self.y)),
            },
            ..self
        }
    }

    pub fn at_drop(x: f64, y: f64, size: Size) -> Self {
        Self {
            x: (x - 60.).max(0.),
            y: (y - 14.).max(0.),
            size,
        }
    }
}

pub fn insertion_index(tabs: &[Rect], x: f64) -> usize {
    tabs.iter()
        .take_while(|r| x >= r.x + r.size.width / 2.)
        .count()
}

pub fn passed_threshold(start: (f64, f64), pointer: (f64, f64)) -> bool {
    (start.0 - pointer.0).abs() >= DRAG_THRESHOLD || (start.1 - pointer.1).abs() >= DRAG_THRESHOLD
}

pub fn divider_sizes(sizes: &[f64], index: usize, delta: f64) -> Vec<f64> {
    let mut sizes = sizes.to_vec();
    if index < sizes.len().saturating_sub(1) {
        sizes[index] += delta;
        sizes[index + 1] -= delta;
    }
    sizes
}

pub fn clamp_sizes(sizes: &[f64], minimum: f64) -> Vec<f64> {
    if sizes.is_empty() {
        return Vec::new();
    }
    let equal = 1. / sizes.len() as f64;
    let floor = minimum.min(equal);
    let mut shares: Vec<_> = sizes
        .iter()
        .map(|n| if n.is_finite() { n.max(0.) } else { 0. })
        .collect();
    let total: f64 = shares.iter().sum();
    if total <= 0. || !total.is_finite() || floor == equal {
        return vec![equal; sizes.len()];
    }
    for share in &mut shares {
        *share /= total;
    }
    let mut pinned = vec![false; sizes.len()];
    loop {
        let mut changed = false;
        for (pinned, share) in pinned.iter_mut().zip(&shares) {
            if !*pinned && *share < floor {
                *pinned = true;
                changed = true;
            }
        }
        if !changed {
            return shares;
        }
        let free = pinned.iter().filter(|&&v| !v).count();
        let remainder = 1. - (pinned.len() - free) as f64 * floor;
        let free_total: f64 = pinned
            .iter()
            .zip(&shares)
            .filter(|(pinned, _)| !**pinned)
            .map(|(_, share)| *share)
            .sum();
        for (pinned, share) in pinned.iter().zip(&mut shares) {
            *share = if *pinned {
                floor
            } else {
                *share / free_total * remainder
            };
        }
    }
}

pub struct PaneMeasure {
    pub pane: Size,
    pub strip: Size,
    pub chips_width: f64,
    pub fill_width: f64,
    pub split_control_width: f64,
}

pub struct SplitMinimums {
    pub divider: f64,
    pub chip: f64,
    pub body: f64,
}

pub const SPLIT_MINIMUMS: SplitMinimums = SplitMinimums {
    divider: 0.,
    chip: 100.,
    body: 48.,
};

impl PaneMeasure {
    pub fn halves_fit(&self, axis: Axis, min: SplitMinimums) -> bool {
        if self.pane.width <= 0. || self.pane.height <= 0. || self.strip.width <= 0. {
            return true;
        }
        let borders = (self.pane.width - self.strip.width).max(0.);
        match axis {
            Axis::Row => {
                (self.pane.width - min.divider) / 2. - borders
                    >= min.chip
                        + (self.strip.width
                            - self.chips_width
                            - self.fill_width
                            - self.split_control_width)
                            .max(0.)
            }
            Axis::Column => {
                (self.pane.height - min.divider) / 2. - borders >= self.strip.height + min.body
            }
        }
    }
}

pub const SPRING_MAX_VELOCITY: f64 = 1500.;
pub const SPRING_DEADLINE_MS: u64 = 900;
pub const SPRING_MAX_FRAME_MS: u64 = 64;
pub const SPRING_STALL_MS: u64 = 250;
const OMEGA: f64 = std::f64::consts::TAU / 0.32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringAxis {
    pub position: f64,
    pub velocity: f64,
}

impl SpringAxis {
    pub fn step(mut self, target: f64, frame_seconds: f64) -> Self {
        let count = (frame_seconds * 480.).ceil().max(1.) as usize;
        let step = frame_seconds / count as f64;
        for _ in 0..count {
            self.velocity += (-OMEGA * OMEGA * (self.position - target)
                - 2. * 0.72 * OMEGA * self.velocity)
                * step;
            self.position += self.velocity * step;
        }
        self
    }

    pub fn launch(self, target: f64, reach: f64) -> Self {
        let offset = self.position - target;
        let velocity = if offset == 0. {
            0.
        } else if self.velocity.signum() != offset.signum() {
            self.velocity
        } else {
            offset.signum()
                * self
                    .velocity
                    .abs()
                    .min(OMEGA * (reach - offset.abs()).max(0.))
        };
        Self { velocity, ..self }
    }

    pub fn settled(self, target: f64) -> bool {
        (self.position - target).abs() <= 1. && self.velocity.abs() <= 60.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_up_a_resisted_float_keeps_its_drawn_position() {
        let bounds = FloatBounds {
            top: 40.,
            size: Size {
                width: 800.,
                height: 600.,
            },
        };
        let desired = Rect {
            x: -200.,
            y: -45.,
            size: FLOAT_DEFAULT_SIZE,
        };
        let drawn = desired.resisted(bounds);
        assert!(drawn.x > desired.x && drawn.x < 0.);
        assert!(drawn.y > desired.y && drawn.y < bounds.top);
        let again = drawn.unresisted(bounds).resisted(bounds);
        assert!((again.x - drawn.x).abs() < 1e-9);
        assert!((again.y - drawn.y).abs() < 1e-9);
    }

    #[test]
    fn divider_commit_enforces_every_share_without_changing_total() {
        let dragged = divider_sizes(&[0.5, 0.4, 0.1], 0, 0.5);
        let clamped = clamp_sizes(&dragged, MIN_PANE_FRACTION);
        assert_eq!(&clamped[1..], &[MIN_PANE_FRACTION; 2]);
        assert!((clamped.iter().sum::<f64>() - 1.).abs() < 1e-12);
    }

    #[test]
    fn equal_edges_keep_the_oracle_order_and_midpoints_insert_after() {
        let r = Rect {
            x: 0.,
            y: 0.,
            size: Size {
                width: 100.,
                height: 100.,
            },
        };
        assert_eq!(r.zone(5., 5., DOCK_EDGE_FRACTION), Zone::Left);
        assert_eq!(r.zone(8., 3., DOCK_EDGE_FRACTION), Zone::Top);
        assert_eq!(r.zone(50., 50., DOCK_EDGE_FRACTION), Zone::Center);
        assert_eq!(insertion_index(&[r], 50.), 1);
    }
}
