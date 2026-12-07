//! Warns about objects that take the same floor in plan without being meant to: a conveyor's band
//! crossing another's or running through a Station, two Stations on top of each other. A model like
//! that still runs, since an MU moves between objects whatever the distance, so it is a warning,
//! found only when warnings are asked for and never on a run's path.
//!
//! Each placed instance is cut into convex pieces: a conveyor's band into one rectangle per chord of
//! its centreline, as a view draws it, anything else into the rectangle of its dimensions around its
//! position, turned by its rotation. The pieces go into a grid of cells, so only pieces sharing a
//! cell are compared, and two overlap where clipping one by the other leaves an area: touching
//! along an edge is fine. Instances without a position are left out, since a view places them.

use crate::{Model, Problem, path};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A grid cell's side, in metres.
const CELL: f64 = 2.0;
/// The least area in square metres two pieces share that counts as an overlap, so that objects
/// placed edge to edge, as attaching puts them, never warn through rounding.
const LEAST_AREA: f64 = 1e-4;
/// The least difference in metres between two heights that counts.
const HEIGHT_DIFFERS: f64 = 0.01;

#[derive(Debug, Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

/// One convex piece of an instance's footprint.
#[derive(Debug, Clone, Copy)]
enum Piece {
    /// A chord of a conveyor's centreline, from `from` to `to`, at the distances along it, in the
    /// order its MUs travel, and the heights there, `half` its half width.
    Chord { from: Point, to: Point, along: (f64, f64), z: (f64, f64), half: f64 },
    /// An object's rectangle: its centre, half its length and width, its rotation in radians and
    /// its height.
    Rectangle { centre: Point, half: (f64, f64), angle: f64, z: f64 },
}

/// An instance's shape: its pieces, and what the overlap check needs to know of it.
struct Shape {
    index: usize,
    is_conveyor: bool,
    /// How long a conveyor is, along the way its MUs travel.
    length: f64,
    /// How far from its middle or end an object reaches: half the diagonal of a rectangle, and
    /// half a conveyor's width.
    reach: f64,
    pieces: Vec<Piece>,
}

impl Model {
    /// Warns, once for each pair, about placed instances whose footprints overlap in plan. Two
    /// connected objects may overlap where they meet: a conveyor's end as far as the object at
    /// that end reaches, and two objects without a path anywhere but over one's centre.
    pub(crate) fn overlap_warnings(&self) -> Vec<Problem> {
        let shapes: Vec<Shape> = (0..self.instances.len()).filter_map(|index| self.shape(index)).collect();
        // Which end of a conveyor meets which other instance: its exit end its successors, its
        // entry end its predecessors.
        let index: HashMap<&str, usize> = self.instances.iter().enumerate().map(|(i, instance)| (instance.name.as_str(), i)).collect();
        let mut connected: HashSet<(usize, usize)> = HashSet::new();
        for connection in &self.connections {
            connected.insert((index[connection.from.as_str()], index[connection.to.as_str()]));
        }
        let shape_of: HashMap<usize, &Shape> = shapes.iter().map(|shape| (shape.index, shape)).collect();

        // Every piece, by its shape, and the cells each covers.
        let pieces: Vec<(usize, Piece)> = shapes.iter().enumerate().flat_map(|(s, shape)| shape.pieces.iter().map(move |&piece| (s, piece))).collect();
        let mut cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let mut covers: Vec<(i64, i64, i64, i64)> = Vec::with_capacity(pieces.len());
        for (p, (_, piece)) in pieces.iter().enumerate() {
            let (min, max) = bounds(&corners(*piece));
            let cell = |value: f64| (value / CELL).floor() as i64;
            let cover = (cell(min.x), cell(min.y), cell(max.x), cell(max.y));
            for cx in cover.0..=cover.2 {
                for cy in cover.1..=cover.3 {
                    cells.entry((cx, cy)).or_default().push(p as u32);
                }
            }
            covers.push(cover);
        }

        let mut found: BTreeMap<(usize, usize), (Point, f64, f64)> = BTreeMap::new();
        let mut candidates: Vec<u32> = Vec::new();
        for (a, &(shape_a, piece_a)) in pieces.iter().enumerate() {
            candidates.clear();
            let cover = covers[a];
            for cx in cover.0..=cover.2 {
                for cy in cover.1..=cover.3 {
                    candidates.extend(cells[&(cx, cy)].iter().copied().filter(|&b| b as usize > a));
                }
            }
            candidates.sort_unstable();
            candidates.dedup();
            for &b in &candidates {
                let (shape_b, piece_b) = pieces[b as usize];
                let (first, second) = (&shapes[shape_a], &shapes[shape_b]);
                if first.index == second.index {
                    continue;
                }
                let pair = (first.index.min(second.index), first.index.max(second.index));
                if found.contains_key(&pair) {
                    continue;
                }
                let joined = (connected.contains(&(first.index, second.index)), connected.contains(&(second.index, first.index)));
                if (joined.0 || joined.1) && !first.is_conveyor && !second.is_conveyor {
                    // Two objects without a path, joined: only one over the other's centre.
                    if let (Piece::Rectangle { centre: ca, .. }, Piece::Rectangle { centre: cb, .. }) = (piece_a, piece_b)
                        && (inside(cb, &corners(piece_a)) || inside(ca, &corners(piece_b)))
                    {
                        let (za, zb) = (height(piece_a, ca), height(piece_b, cb));
                        let centre = if inside(cb, &corners(piece_a)) { cb } else { ca };
                        let (z_low, z_high) = if first.index < second.index { (za, zb) } else { (zb, za) };
                        found.insert(pair, (centre, z_low, z_high));
                    }
                    continue;
                }
                // A conveyor's end where it meets the other is left out, as far as that reaches.
                let trimmed = |piece: Piece, shape: &Shape, other: &Shape, exits_to: bool, enters_from: bool| {
                    let reach = if other.is_conveyor { other.reach.max(shape.reach) * 2.0 } else { other.reach + shape.reach };
                    let low = if enters_from { reach } else { f64::NEG_INFINITY };
                    let high = if exits_to { shape.length - reach } else { f64::INFINITY };
                    trim(piece, low, high)
                };
                let Some(piece_a) = trimmed(piece_a, first, second, joined.0, joined.1) else { continue };
                let Some(piece_b) = trimmed(piece_b, second, first, joined.1, joined.0) else { continue };
                let Some(at) = overlap(&corners(piece_a), &corners(piece_b)) else { continue };
                let (za, zb) = (height(piece_a, at), height(piece_b, at));
                let (z_low, z_high) = if first.index < second.index { (za, zb) } else { (zb, za) };
                found.insert(pair, (at, z_low, z_high));
            }
        }

        found
            .into_iter()
            .map(|((i, j), (at, zi, zj))| {
                let (name, other) = (&self.instances[i].name, &self.instances[j].name);
                let (conveyor_i, conveyor_j) = (shape_of[&i].is_conveyor, shape_of[&j].is_conveyor);
                let place = format!("({}, {})", rounded(at.x), rounded(at.y));
                let what = match (conveyor_i, conveyor_j) {
                    (true, true) => format!("it crosses conveyor `{other}` in plan around {place} m"),
                    (true, false) => format!("it runs through `{other}` around {place} m"),
                    (false, true) => format!("conveyor `{other}` runs through it around {place} m"),
                    (false, false) => format!("it overlaps `{other}` around {place} m"),
                };
                let joined = connected.contains(&(i, j)) || connected.contains(&(j, i));
                let message = if (zi - zj).abs() > HEIGHT_DIFFERS {
                    format!(
                        "{what}{}. It is at a height of {} m there and `{other}` at {} m, so one may pass under the other, but the top view shows them taking the same floor, and a real plant would need a bridge or a tunnel for that: make sure it is meant, or move one of them",
                        if joined { ", further than where they're connected" } else { "" },
                        rounded(zi),
                        rounded(zj)
                    )
                } else if joined {
                    format!("{what}, further than where they're connected, so they would run into each other: move one of them, or attach them")
                } else {
                    format!("{what}, and they aren't connected, so they would run into each other: move one of them")
                };
                Problem { pointer: format!("/instances/{i}"), name: Some(name.clone()), message }
            })
            .collect()
    }

    /// The footprint of the instance at `index`, none if it has no position or its path has a
    /// segment whose values are wrong.
    fn shape(&self, index: usize) -> Option<Shape> {
        let instance = &self.instances[index];
        let position = instance.position?;
        let resolved = self.resolve(index)?;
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
            return Some(Shape { index, is_conveyor: true, length: path::path_length(&segments), reach: half, pieces });
        }
        let size = resolved.attributes.dimensions?;
        let half = (size.length / 2.0, size.width / 2.0);
        let piece = Piece::Rectangle { centre: Point { x: position.x, y: position.y }, half, angle: size.rotation_degrees.to_radians(), z: position.z };
        Some(Shape { index, is_conveyor: false, length: 0.0, reach: half.0.hypot(half.1), pieces: vec![piece] })
    }
}

/// A chord cut to the stretch from `low` to `high` along its conveyor, none if nothing is left. A
/// rectangle stays as it is.
fn trim(piece: Piece, low: f64, high: f64) -> Option<Piece> {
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

/// The piece's height nearest `at`: a rectangle's own, and a chord's where `at` lies along it.
fn height(piece: Piece, at: Point) -> f64 {
    match piece {
        Piece::Rectangle { z, .. } => z,
        Piece::Chord { from, to, z, .. } => {
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let squared = dx * dx + dy * dy;
            let share = if squared > 0.0 { (((at.x - from.x) * dx + (at.y - from.y) * dy) / squared).clamp(0.0, 1.0) } else { 0.0 };
            z.0 + (z.1 - z.0) * share
        }
    }
}

/// The piece's four corners, counterclockwise.
fn corners(piece: Piece) -> [Point; 4] {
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

fn bounds(points: &[Point]) -> (Point, Point) {
    let mut min = Point { x: f64::MAX, y: f64::MAX };
    let mut max = Point { x: f64::MIN, y: f64::MIN };
    for point in points {
        (min.x, min.y) = (min.x.min(point.x), min.y.min(point.y));
        (max.x, max.y) = (max.x.max(point.x), max.y.max(point.y));
    }
    (min, max)
}

/// Which side of the edge from `a` to `b` the point is: positive to its left.
fn cross(a: Point, b: Point, point: Point) -> f64 {
    (b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x)
}

/// Whether `point` lies strictly inside the convex, counterclockwise polygon.
fn inside(point: Point, polygon: &[Point; 4]) -> bool {
    (0..4).all(|k| cross(polygon[k], polygon[(k + 1) % 4], point) > 1e-9)
}

/// Where two convex, counterclockwise quadrilaterals overlap with some area: the middle of what
/// they share, none if they share no more than [`LEAST_AREA`].
fn overlap(subject: &[Point; 4], clip: &[Point; 4]) -> Option<Point> {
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
    let twice: f64 = (0..shared.len())
        .map(|m| {
            let (p, q) = (shared[m], shared[(m + 1) % shared.len()]);
            p.x * q.y - q.x * p.y
        })
        .sum();
    let area = twice / 2.0;
    if area <= LEAST_AREA {
        return None;
    }
    let count = shared.len() as f64;
    Some(Point { x: shared.iter().map(|p| p.x).sum::<f64>() / count, y: shared.iter().map(|p| p.y).sum::<f64>() / count })
}

/// Metres to the decimetre, as a warning says where.
fn rounded(value: f64) -> f64 {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}
