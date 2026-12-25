//! The floor each placed instance takes, seen from above, as convex pieces: a conveyor's band as one
//! rectangle per chord of its centreline, as a view draws it, anything else as the rectangle of its
//! dimensions around its position, turned by its rotation. What the checks of overlaps
//! (`overlap.rs`) and of the hall (`hall.rs`) compare, with the geometry they share.

use crate::layout::{LayoutUse, Point};
use crate::{Model, path};

/// The least area in square metres two pieces share that counts, so that objects placed edge to
/// edge, as attaching puts them, never warn through rounding.
pub(crate) const LEAST_AREA: f64 = 1e-4;

/// One convex piece of an instance's footprint.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Piece {
    /// A chord of a conveyor's centreline, from `from` to `to`, at the distances along it, in the
    /// order its MUs travel, and the heights there, `half` its half width.
    Chord { from: Point, to: Point, along: (f64, f64), z: (f64, f64), half: f64 },
    /// An object's rectangle: its centre, half its length and width, its rotation in radians and
    /// its height.
    Rectangle { centre: Point, half: (f64, f64), angle: f64, z: f64 },
}

/// An instance's shape: its pieces, and what the overlap check needs to know of it.
pub(crate) struct Shape {
    pub index: usize,
    pub is_conveyor: bool,
    /// How long a conveyor is, along the way its MUs travel.
    pub length: f64,
    /// How far from its middle or end an object reaches: half the diagonal of a rectangle, and
    /// half a conveyor's width.
    pub reach: f64,
    /// How far up it stands from where it is.
    pub height: f64,
    pub pieces: Vec<Piece>,
}

impl Model {
    /// The footprint of the instance at `index`, none if it has no position or its path has a
    /// segment whose values are wrong.
    pub(crate) fn shape(&self, index: usize) -> Option<Shape> {
        let instance = &self.instances[index];
        let position = instance.position?;
        // A table is an icon on the canvas and takes no floor (ADR 0044).
        let resolved = self.resolve(index).filter(|resolved| !crate::is_table(resolved.built_in))?;
        let height = resolved.attributes.dimensions.map_or(0.0, |size| size.height);
        if let Some((segments, laid)) = crate::conveyor_laid(&resolved, position) {
            if !segments.iter().all(|&segment| path::sound(segment)) {
                return None;
            }
            let half = laid.width / 2.0;
            let points = path::drawing(&segments, laid, 2.0).points;
            let pieces = points
                .windows(2)
                .filter(|pair| pair[1].0 > pair[0].0)
                .map(|pair| {
                    let ((a0, p0), (a1, p1)) = (pair[0], pair[1]);
                    Piece::Chord { from: Point { x: p0.x, y: p0.y }, to: Point { x: p1.x, y: p1.y }, along: (a0, a1), z: (p0.z, p1.z), half }
                })
                .collect();
            return Some(Shape { index, is_conveyor: true, length: path::path_length(&segments), reach: half, height, pieces });
        }
        let size = resolved.attributes.dimensions?;
        let half = (size.length / 2.0, size.width / 2.0);
        let piece = Piece::Rectangle { centre: Point { x: position.x, y: position.y }, half, angle: size.rotation_degrees.to_radians(), z: position.z };
        Some(Shape { index, is_conveyor: false, length: 0.0, reach: half.0.hypot(half.1), height, pieces: vec![piece] })
    }
}

/// A chord cut to the stretch from `low` to `high` along its conveyor, none if nothing is left. A
/// rectangle stays as it is.
pub(crate) fn trim(piece: Piece, low: f64, high: f64) -> Option<Piece> {
    let Piece::Chord { from, to, along, z, half } = piece else { return Some(piece) };
    let (start, end) = (along.0.max(low), along.1.min(high));
    if end <= start {
        return None;
    }
    let at = |distance: f64| {
        let share = (distance - along.0) / (along.1 - along.0);
        (Point { x: from.x + (to.x - from.x) * share, y: from.y + (to.y - from.y) * share }, z.0 + (z.1 - z.0) * share)
    };
    let ((from, z0), (to, z1)) = (at(start), at(end));
    Some(Piece::Chord { from, to, along: (start, end), z: (z0, z1), half })
}

/// The piece as far as it lies between the heights `low` and `high`, none if nowhere.
pub(crate) fn between(piece: Piece, low: f64, high: f64) -> Option<Piece> {
    match piece {
        Piece::Chord { along, z, .. } if z.0 != z.1 => {
            let at = |height: f64| along.0 + (along.1 - along.0) * (height - z.0) / (z.1 - z.0);
            let (one, other) = (at(low), at(high));
            trim(piece, one.min(other), one.max(other))
        }
        Piece::Chord { z: (z, _), .. } | Piece::Rectangle { z, .. } => (low < z && z < high).then_some(piece),
    }
}

/// The piece as it lies in the layout a model stands in, in the layout's own coordinates.
pub(crate) fn in_layout(piece: Piece, stands: &LayoutUse) -> Piece {
    match piece {
        Piece::Chord { from, to, along, z, half } => Piece::Chord { from: stands.in_layout(from), to: stands.in_layout(to), along, z, half },
        Piece::Rectangle { centre, half, angle, z } => Piece::Rectangle { centre: stands.in_layout(centre), half, angle: angle - stands.rotation_degrees.to_radians(), z },
    }
}

/// The piece's four corners, counterclockwise.
pub(crate) fn corners(piece: Piece) -> [Point; 4] {
    match piece {
        Piece::Chord { from, to, half, .. } => {
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let length = dx.hypot(dy);
            let (nx, ny) = if length > 0.0 { (-dy / length * half, dx / length * half) } else { (0.0, half) };
            [
                Point { x: from.x - nx, y: from.y - ny },
                Point { x: to.x - nx, y: to.y - ny },
                Point { x: to.x + nx, y: to.y + ny },
                Point { x: from.x + nx, y: from.y + ny },
            ]
        }
        Piece::Rectangle { centre, half, angle, .. } => {
            let (sin, cos) = angle.sin_cos();
            let corner = |u: f64, v: f64| Point { x: centre.x + u * cos - v * sin, y: centre.y + u * sin + v * cos };
            [corner(-half.0, -half.1), corner(half.0, -half.1), corner(half.0, half.1), corner(-half.0, half.1)]
        }
    }
}

pub(crate) fn bounds(points: &[Point]) -> (Point, Point) {
    let mut min = Point { x: f64::MAX, y: f64::MAX };
    let mut max = Point { x: f64::MIN, y: f64::MIN };
    for point in points {
        (min.x, min.y) = (min.x.min(point.x), min.y.min(point.y));
        (max.x, max.y) = (max.x.max(point.x), max.y.max(point.y));
    }
    (min, max)
}

/// Which side of the edge from `a` to `b` the point is: positive to its left.
pub(crate) fn cross(a: Point, b: Point, point: Point) -> f64 {
    (b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x)
}

/// Whether `point` lies strictly inside the convex, counterclockwise polygon.
pub(crate) fn inside(point: Point, polygon: &[Point; 4]) -> bool {
    (0..4).all(|k| cross(polygon[k], polygon[(k + 1) % 4], point) > 1e-9)
}

/// A polygon's area in square metres, below 0 where it turns clockwise.
pub(crate) fn signed_area(polygon: &[Point]) -> f64 {
    let twice: f64 = edges(polygon).map(|(p, q)| p.x * q.y - q.x * p.y).sum();
    twice / 2.0
}

/// A polygon's edges, the last back to its first point.
pub(crate) fn edges(polygon: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    (0..polygon.len()).map(|m| (polygon[m], polygon[(m + 1) % polygon.len()]))
}

/// Where a polygon, turning either way and convex or not, and a convex, counterclockwise
/// quadrilateral overlap with some area: the middle of what they share and how many square metres
/// that is, none if no more than [`LEAST_AREA`].
pub(crate) fn shared(subject: &[Point], clip: &[Point; 4]) -> Option<(Point, f64)> {
    let (low_a, high_a) = bounds(subject);
    let (low_b, high_b) = bounds(clip);
    if high_a.x <= low_b.x || high_b.x <= low_a.x || high_a.y <= low_b.y || high_b.y <= low_a.y {
        return None;
    }
    // Sutherland and Hodgman: the subject cut by each edge of the clip in turn.
    let mut shared: Vec<Point> = subject.to_vec();
    for k in 0..4 {
        let (a, b) = (clip[k], clip[(k + 1) % 4]);
        let before = std::mem::take(&mut shared);
        for (m, &current) in before.iter().enumerate() {
            let previous = before[(m + before.len() - 1) % before.len()];
            let (now_in, was_in) = (cross(a, b, current) >= 0.0, cross(a, b, previous) >= 0.0);
            if now_in != was_in {
                let (p, c) = (cross(a, b, previous), cross(a, b, current));
                let share = p / (p - c);
                shared.push(Point { x: previous.x + (current.x - previous.x) * share, y: previous.y + (current.y - previous.y) * share });
            }
            if now_in {
                shared.push(current);
            }
        }
        if shared.len() < 3 {
            return None;
        }
    }
    let area = signed_area(&shared).abs();
    if area <= LEAST_AREA {
        return None;
    }
    let count = shared.len() as f64;
    Some((Point { x: shared.iter().map(|p| p.x).sum::<f64>() / count, y: shared.iter().map(|p| p.y).sum::<f64>() / count }, area))
}

