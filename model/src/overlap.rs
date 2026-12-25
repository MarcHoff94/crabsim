//! Warns about objects that take the same floor in plan without being meant to: a conveyor's band
//! crossing another's or running through a Station, two Stations on top of each other. A model like
//! that still runs, since an MU moves between objects whatever the distance, so it is a warning,
//! found only when warnings are asked for and never on a run's path.
//!
//! Each placed instance is cut into convex pieces (`footprint.rs`). The pieces go into a grid of
//! cells, so only pieces sharing a cell are compared, and two overlap where clipping one by the
//! other leaves an area: touching along an edge is fine. Instances without a position are left out,
//! since a view places them.
//!
//! Two overlapping objects run into each other unless one passes under the other: it does where the
//! lower one's top, its height above where it stands, is no higher than the upper one stands.

use crate::footprint::{Piece, Shape, bounds, corners, inside, shared, trim};
use crate::layout::Point;
use crate::{Model, Problem};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A grid cell's side, in metres.
const CELL: f64 = 2.0;
/// The least difference in metres between two heights that counts.
const HEIGHT_DIFFERS: f64 = 0.01;
/// How far in metres one may reach into the other's height and still pass it, for rounding.
const LEAST: f64 = 0.001;

/// Two placed instances whose footprints overlap in plan, and one place where they do: one where
/// they run into each other if there is any.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Overlap {
    /// Their places in the model's instances, the lower first.
    pub pair: (usize, usize),
    at: Point,
    /// How high each stands there, and how tall each is.
    z: (f64, f64),
    tall: (f64, f64),
    conveyors: (bool, bool),
    joined: bool,
}

impl Overlap {
    /// Whether one of them passes under the other, everywhere they overlap.
    pub(crate) fn passes(&self) -> bool {
        let clear = |low: f64, tall: f64, high: f64| high - low > HEIGHT_DIFFERS && low + tall <= high + LEAST;
        clear(self.z.0, self.tall.0, self.z.1) || clear(self.z.1, self.tall.1, self.z.0)
    }

    /// Where, as a message says it.
    pub(crate) fn place(&self) -> String {
        format!("({}, {}) m", rounded(self.at.x), rounded(self.at.y))
    }
}

impl Model {
    /// The pairs of placed instances whose footprints overlap in plan, each once, in file order. Two
    /// connected objects may overlap where they meet: a conveyor's end as far as the object at
    /// that end reaches, and two objects without a path anywhere but over one's centre.
    pub(crate) fn overlaps(&self) -> Vec<Overlap> {
        let shapes: Vec<Shape> = (0..self.instances.len()).filter_map(|index| self.shape(index)).collect();
        // Which end of a conveyor meets which other instance: its exit end its successors, its
        // entry end its predecessors.
        let index: HashMap<&str, usize> = self.instances.iter().enumerate().map(|(i, instance)| (instance.name.as_str(), i)).collect();
        let mut connected: HashSet<(usize, usize)> = HashSet::new();
        for connection in &self.connections {
            connected.insert((index[connection.from.as_str()], index[connection.to.as_str()]));
        }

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

        let mut found: BTreeMap<(usize, usize), Overlap> = BTreeMap::new();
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
                // One place where they run into each other says it all, and one where they pass
                // only until such a place is found.
                if found.get(&pair).is_some_and(|known| !known.passes()) {
                    continue;
                }
                let joined = (connected.contains(&(first.index, second.index)), connected.contains(&(second.index, first.index)));
                let mut overlap = |at: Point, z: (f64, f64)| {
                    let turned = first.index > second.index;
                    let of = |a: f64, b: f64| if turned { (b, a) } else { (a, b) };
                    let conveyors = if turned { (second.is_conveyor, first.is_conveyor) } else { (first.is_conveyor, second.is_conveyor) };
                    let here = Overlap { pair, at, z: of(z.0, z.1), tall: of(first.height, second.height), conveyors, joined: joined.0 || joined.1 };
                    if !here.passes() || !found.contains_key(&pair) {
                        found.insert(pair, here);
                    }
                };
                if (joined.0 || joined.1) && !first.is_conveyor && !second.is_conveyor {
                    // Two objects without a path, joined: only one over the other's centre.
                    if let (Piece::Rectangle { centre: ca, .. }, Piece::Rectangle { centre: cb, .. }) = (piece_a, piece_b)
                        && (inside(cb, &corners(piece_a)) || inside(ca, &corners(piece_b)))
                    {
                        overlap(if inside(cb, &corners(piece_a)) { cb } else { ca }, (height(piece_a, ca), height(piece_b, cb)));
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
                let Some((at, _)) = shared(&corners(piece_a), &corners(piece_b)) else { continue };
                overlap(at, (height(piece_a, at), height(piece_b, at)));
            }
        }

        found.into_values().collect()
    }

    /// Warns about each of [`Model::overlaps`], also where one passes under the other.
    pub(crate) fn overlap_warnings(&self) -> Vec<Problem> {
        let warning = |overlap: Overlap| {
            let Overlap { pair: (i, j), z: (zi, zj), tall, conveyors, joined, .. } = overlap;
            let (name, other) = (&self.instances[i].name, &self.instances[j].name);
            let place = overlap.place();
            let what = match conveyors {
                (true, true) => format!("it crosses conveyor `{other}` in plan around {place}"),
                (true, false) => format!("it runs through `{other}` around {place}"),
                (false, true) => format!("conveyor `{other}` runs through it around {place}"),
                (false, false) => format!("it overlaps `{other}` around {place}"),
            };
            let further = if joined { ", further than where they're connected" } else { "" };
            let message = if overlap.passes() {
                format!(
                    "{what}{further}. It is at a height of {} m there and `{other}` at {} m, so one may pass under the other, but the top view shows them taking the same floor, and a real plant would need a bridge or a tunnel for that: make sure it is meant, or move one of them",
                    rounded(zi),
                    rounded(zj)
                )
            } else if (zi - zj).abs() > HEIGHT_DIFFERS {
                let (lower, tall) = if zi < zj { (name, tall.0) } else { (other, tall.1) };
                format!(
                    "{what}{further}. It is at a height of {} m there and `{other}` at {} m, which isn't enough for one to pass under the other, since `{lower}` is {} m high: move one of them, or take the upper one higher",
                    hundredths(zi),
                    hundredths(zj),
                    hundredths(tall)
                )
            } else if joined {
                format!("{what}{further}, so they would run into each other: move one of them, or attach them")
            } else {
                format!("{what}, and they aren't connected, so they would run into each other: move one of them")
            };
            Problem { pointer: format!("/instances/{i}"), name: Some(name.clone()), message }
        };
        self.overlaps().into_iter().map(warning).collect()
    }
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

/// Metres to the decimetre, as a warning says where.
fn rounded(value: f64) -> f64 {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// Metres to the centimetre, for heights that are close.
fn hundredths(value: f64) -> f64 {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}
