//! Finds a hall in what a drawing's layers hold (ADR 0046, spec issue 416, PR L10): the walls'
//! inside, pillars and areas kept clear, each in the layers a person or agent named for it, since
//! a DXF doesn't say that a square is a pillar.
//!
//! CAD programs draw the same thing in many ways: a pillar as a block, a closed line, four lines,
//! a circle or a fill, often several of them on top of each other. So everything here starts from
//! [`Outlines`]: what is closed by itself, and what single lines and arcs close together. What
//! was left out or guessed is said in the notes, for a person to confirm what was found.

use crabsim_dxf::What;
use crabsim_model::hall::{Hall, KeepClear, PillarPlace, Pillars};
use crabsim_model::layout::Point;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// How close ends have to be to meet, and how far apart pillars' places and sizes may be and still
/// be meant to be the same, in metres. Drawings are rarely exact to the millimetre.
const SAME: f64 = 0.005;

/// How far a wall or area as given may be off a curve in the drawing, in metres, so that a round
/// corner is a few corners rather than a hundred.
const CURVE: f64 = 0.02;

/// The thinnest and thickest a pillar is, in metres.
const THINNEST: f64 = 0.04;
const THICKEST: f64 = 3.0;

/// The most pillars a hall can have, and the most shapes looked at for them: an outline, a hatch
/// and a mark for each.
const MOST_PILLARS: usize = 10_000;
const MOST_SHAPES: usize = 3 * MOST_PILLARS;

/// The fewest pillars worth writing as a grid.
const A_GRID: usize = 3;

/// The smallest area kept clear, in square metres: less is an arrow's head or a mark.
const SMALLEST_AREA: f64 = 0.1;

/// The most areas kept clear that are given.
const MOST_AREAS: usize = 1_000;

/// The thickest walls may be drawn, in metres, for their two sides to be taken as one wall's.
const THICKEST_WALL: f64 = 1.0;

/// The most characters an area's name takes from a text.
const LONGEST_NAME: usize = 60;

/// Something on a layer, in metres in the layout.
#[derive(Debug, Clone)]
pub(crate) struct Shape {
    pub(crate) what: What,
    pub(crate) points: Vec<Point>,
    /// How wide the line itself is drawn.
    pub(crate) wide: f64,
    pub(crate) text: Option<String>,
}

/// A layer named for a part of the hall, with what is on it.
#[derive(Debug, Clone)]
pub(crate) struct NamedLayer {
    pub(crate) name: String,
    pub(crate) shapes: Vec<Shape>,
}

/// A closed line, without its first corner again at its end, counter-clockwise.
#[derive(Debug, Clone, PartialEq)]
struct Outline {
    corners: Vec<Point>,
    wide: f64,
    /// The rectangle around it, its line's width included.
    around: Around,
}

/// What of some layers is closed, and how many lines close nothing.
struct Outlines {
    closed: Vec<Outline>,
    open: usize,
}

fn minus(a: Point, b: Point) -> Point {
    Point { x: a.x - b.x, y: a.y - b.y }
}

fn distance(a: Point, b: Point) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn cross(a: Point, b: Point) -> f64 {
    a.x * b.y - a.y * b.x
}

/// The area within `corners`, above 0 when they go round counter-clockwise.
fn area(corners: &[Point]) -> f64 {
    let Some(&first) = corners.first() else { return 0.0 };
    // From its own corner, so that one far from the zero keeps its precision.
    corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| cross(minus(a, first), minus(b, first))).sum::<f64>() / 2.0
}

fn rounded(metres: f64) -> f64 {
    // `+ 0.0` so that nothing becomes -0.
    (metres * 1000.0).round() / 1000.0 + 0.0
}

fn rounded_point(at: Point) -> Point {
    Point { x: rounded(at.x), y: rounded(at.y) }
}

/// The rectangle around things.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Around {
    low: Point,
    high: Point,
}

impl Around {
    fn of(points: impl IntoIterator<Item = Point>) -> Option<Around> {
        points.into_iter().fold(None, |around: Option<Around>, at| {
            let around = around.unwrap_or(Around { low: at, high: at });
            Some(around.with(Around { low: at, high: at }))
        })
    }

    fn with(self, other: Around) -> Around {
        Around {
            low: Point { x: self.low.x.min(other.low.x), y: self.low.y.min(other.low.y) },
            high: Point { x: self.high.x.max(other.high.x), y: self.high.y.max(other.high.y) },
        }
    }

    fn wider(self, by: f64) -> Around {
        Around { low: Point { x: self.low.x - by, y: self.low.y - by }, high: Point { x: self.high.x + by, y: self.high.y + by } }
    }

    fn size(&self) -> Point {
        minus(self.high, self.low)
    }

    fn middle(&self) -> Point {
        Point { x: (self.low.x + self.high.x) / 2.0, y: (self.low.y + self.high.y) / 2.0 }
    }

    fn meets(&self, other: &Around) -> bool {
        self.low.x <= other.high.x && other.low.x <= self.high.x && self.low.y <= other.high.y && other.low.y <= self.high.y
    }
}

/// Whether a shape is a line of some kind, which can close something with others.
fn is_line(what: What) -> bool {
    matches!(what, What::Line | What::Polyline | What::Arc | What::Curve | What::Circle)
}

impl Shape {
    /// Its corners when it is closed by itself.
    fn closed(&self) -> Option<Outline> {
        if !is_line(self.what) && !matches!(self.what, What::Hatch | What::Fill) {
            return None;
        }
        if let ([a, b], true) = (&self.points[..], self.wide > 0.0) {
            // A single wide line is a filled rectangle: an old way to draw a pillar.
            let length = distance(*a, *b);
            let along = minus(*b, *a);
            let out = Point { x: -along.y / length * self.wide / 2.0, y: along.x / length * self.wide / 2.0 };
            return (length > 0.0).then(|| Outline::of(vec![minus(*a, out), minus(*b, out), Point { x: b.x + out.x, y: b.y + out.y }, Point { x: a.x + out.x, y: a.y + out.y }], 0.0))?;
        }
        let (first, last) = (self.points.first()?, self.points.last()?);
        if self.points.len() < 4 || distance(*first, *last) > SAME {
            return None;
        }
        Outline::of(self.points[..self.points.len() - 1].to_vec(), self.wide)
    }

    /// How large it is along x and y when it closes itself, for telling what a layer holds.
    pub(crate) fn closed_size(&self) -> Option<Point> {
        Some(self.closed()?.around.size())
    }
}

impl Outline {
    /// `None` when it encloses nothing.
    fn of(mut corners: Vec<Point>, wide: f64) -> Option<Outline> {
        let within = area(&corners);
        if !within.is_finite() || within.abs() < 1e-6 {
            return None;
        }
        if within < 0.0 {
            corners.reverse();
        }
        let around = Around::of(corners.iter().copied())?.wider(wide / 2.0);
        Some(Outline { corners, wide, around })
    }

    fn round(&self) -> f64 {
        self.corners.iter().zip(self.corners.iter().cycle().skip(1)).map(|(&a, &b)| distance(a, b)).sum()
    }

    /// Whether one of its longer sides goes neither along x nor along y.
    fn is_turned(&self) -> bool {
        let size = self.around.size();
        let long = size.x.max(size.y) / 4.0;
        self.corners.iter().zip(self.corners.iter().cycle().skip(1)).any(|(&a, &b)| {
            let side = minus(b, a);
            side.x.hypot(side.y) > long && side.x.abs().min(side.y.abs()) > 0.02 * side.x.hypot(side.y)
        })
    }

    fn holds(&self, at: Point) -> bool {
        self.corners.iter().zip(self.corners.iter().cycle().skip(1)).filter(|(a, b)| (a.y > at.y) != (b.y > at.y) && at.x < a.x + (b.x - a.x) * (at.y - a.y) / (b.y - a.y)).count() % 2 == 1
    }

    /// Whether `other` lies within it, edges on each other included.
    fn encloses(&self, other: &Outline) -> bool {
        let (own, others) = (self.around.wider(SAME), other.around);
        if own.with(others) != own {
            return false;
        }
        // A corner on the edge may count as outside through rounding, so each is looked at a
        // little towards the other's middle.
        let middle = others.middle();
        other.corners.iter().all(|&at| {
            let far = distance(at, middle).max(SAME);
            let share = 2.0 * SAME / far;
            self.holds(Point { x: at.x + (middle.x - at.x) * share, y: at.y + (middle.y - at.y) * share })
        })
    }

    /// It with every side moved in by half the width it is drawn with.
    fn inside_of_its_line(&self) -> Vec<Point> {
        let count = self.corners.len();
        let along = |from: Point, to: Point| {
            let way = minus(to, from);
            let length = way.x.hypot(way.y).max(1e-12);
            Point { x: way.x / length, y: way.y / length }
        };
        (0..count)
            .map(|place| {
                let at = self.corners[place];
                let (before, after) = (along(self.corners[(place + count - 1) % count], at), along(at, self.corners[(place + 1) % count]));
                // Counter-clockwise, the inside is to the left.
                let (x, y) = (-(before.y + after.y), before.x + after.x);
                let reach = (x * -after.y + y * after.x).max(0.4 * x.hypot(y)).max(1e-9);
                Point { x: at.x + x / reach * self.wide / 2.0, y: at.y + y / reach * self.wide / 2.0 }
            })
            .collect()
    }
}

/// `corners` without those that are less than [`CURVE`] off the way between the others, to the
/// millimetre, from the one at the lower left.
fn simple(corners: &[Point]) -> Vec<Point> {
    let far = |from: Point| (0..corners.len()).max_by(|&a, &b| distance(corners[a], from).total_cmp(&distance(corners[b], from)));
    let Some(first) = corners.first().and_then(|&corner| far(corner)) else { return Vec::new() };
    let second = far(corners[first]).unwrap_or(first);
    let (low, high) = (first.min(second), first.max(second));
    let round: Vec<Point> = corners[low..].iter().chain(&corners[..=low]).copied().collect();
    let mut keep = vec![false; round.len()];
    let mut parts = vec![(0, high - low), (high - low, round.len() - 1)];
    while let Some((from, to)) = parts.pop() {
        keep[from] = true;
        keep[to] = true;
        let way = minus(round[to], round[from]);
        let length = way.x.hypot(way.y);
        let off = |at: usize| if length > 0.0 { (cross(way, minus(round[at], round[from])) / length).abs() } else { distance(round[at], round[from]) };
        if let Some(most) = (from + 1..to).max_by(|&a, &b| off(a).total_cmp(&off(b))).filter(|&at| off(at) >= CURVE) {
            parts.extend([(from, most), (most, to)]);
        }
    }
    // The last is the first again.
    let kept = round.iter().zip(keep).take(corners.len()).filter(|(_, keep)| *keep).map(|(&corner, _)| rounded_point(corner));
    let mut simple: Vec<Point> = kept.collect();
    simple.dedup();
    let first = (0..simple.len()).min_by(|&a, &b| (simple[a].x + simple[a].y).total_cmp(&(simple[b].x + simple[b].y)));
    simple.rotate_left(first.unwrap_or_default());
    simple
}

impl Outlines {
    fn of(layers: &[NamedLayer]) -> Outlines {
        let shapes = || layers.iter().flat_map(|layer| &layer.shapes);
        let mut closed = Vec::new();
        let mut open = Vec::new();
        for shape in shapes() {
            match shape.closed() {
                Some(outline) => closed.push(outline),
                None if is_line(shape.what) && shape.points.len() > 1 => open.push(&shape.points[..]),
                None => {}
            }
        }
        let used = close_together(&open, &mut closed);
        Outlines { closed, open: open.len() - used }
    }
}

/// Points taken as one where they are closer than [`SAME`].
#[derive(Default)]
struct Ends {
    points: Vec<Point>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Ends {
    fn at(&mut self, point: Point) -> usize {
        let (column, row) = ((point.x / SAME).floor() as i64, (point.y / SAME).floor() as i64);
        for x in column.saturating_sub(1)..=column.saturating_add(1) {
            for y in row.saturating_sub(1)..=row.saturating_add(1) {
                if let Some(&there) = self.cells.get(&(x, y)).and_then(|cell| cell.iter().find(|&&there| distance(self.points[there], point) <= SAME)) {
                    return there;
                }
            }
        }
        self.points.push(point);
        self.cells.entry((column, row)).or_default().push(self.points.len() - 1);
        self.points.len() - 1
    }
}

/// Adds what single lines close together where their ends meet: for each group of them the way
/// round its outside, so a cross drawn within a pillar changes nothing. Gives how many of them
/// that took up.
fn close_together(lines: &[&[Point]], closed: &mut Vec<Outline>) -> usize {
    let mut ends = Ends::default();
    let mut seen = HashSet::new();
    let mut used = 0;
    // Each line as its two ends and its points.
    let mut edges: Vec<(usize, usize, &[Point])> = Vec::new();
    for line in lines {
        let (from, to) = (ends.at(line[0]), ends.at(line[line.len() - 1]));
        let middle = line[line.len() / 2];
        // One drawn twice, either way round, is one.
        let place = if line.len() == 2 { (0, 0) } else { ((middle.x / SAME).round() as i64, (middle.y / SAME).round() as i64) };
        if from != to && seen.insert((from.min(to), from.max(to), place)) {
            edges.push((from, to, line));
        } else {
            used += 1;
        }
    }
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); ends.points.len()];
    for (edge, &(from, to, _)) in edges.iter().enumerate() {
        at[from].push(edge);
        at[to].push(edge);
    }
    // What ends somewhere by itself closes nothing.
    let mut left = vec![true; edges.len()];
    let mut loose: Vec<usize> = (0..at.len()).filter(|&end| at[end].len() == 1).collect();
    while let Some(end) = loose.pop() {
        let Some(edge) = at[end].iter().copied().find(|&edge| left[edge]) else { continue };
        left[edge] = false;
        let other = if edges[edge].0 == end { edges[edge].1 } else { edges[edge].0 };
        if at[other].iter().filter(|&&edge| left[edge]).count() == 1 {
            loose.push(other);
        }
    }
    at.iter_mut().for_each(|edges| edges.retain(|&edge| left[edge]));

    // The points of an edge as seen from one of its ends.
    let from_end = |edge: usize, end: usize| -> Vec<Point> {
        let (from, _, points) = edges[edge];
        if from == end { points.to_vec() } else { points.iter().rev().copied().collect() }
    };
    let direction = |points: &[Point]| {
        let next = points.iter().find(|point| distance(**point, points[0]) > SAME / 10.0).copied().unwrap_or(points[points.len() - 1]);
        let way = minus(next, points[0]);
        way.y.atan2(way.x)
    };
    let mut known = vec![false; at.len()];
    for start in 0..at.len() {
        if known[start] || at[start].is_empty() {
            continue;
        }
        let mut group = vec![start];
        known[start] = true;
        let mut next = 0;
        let mut count = 0;
        while let Some(&end) = group.get(next) {
            next += 1;
            for &edge in &at[end] {
                count += 1;
                let other = if edges[edge].0 == end { edges[edge].1 } else { edges[edge].0 };
                if !std::mem::replace(&mut known[other], true) {
                    group.push(other);
                }
            }
        }
        // Round the outside with the inside to the left, from the end furthest to the left, always
        // by the first line met turning counter-clockwise from the one come by.
        let begin = group.iter().copied().min_by(|&a, &b| (ends.points[a].x, ends.points[a].y).partial_cmp(&(ends.points[b].x, ends.points[b].y)).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(start);
        let (mut end, mut back) = (begin, std::f64::consts::PI);
        let mut corners = Vec::new();
        let mut first = None;
        for _ in 0..=count {
            let turned = |edge: usize| {
                let turned = (direction(&from_end(edge, end)) - back).rem_euclid(std::f64::consts::TAU);
                // Back the way it came only where there is no other.
                if turned < 1e-9 { std::f64::consts::TAU } else { turned }
            };
            let Some(edge) = at[end].iter().copied().min_by(|&a, &b| turned(a).total_cmp(&turned(b))) else { break };
            if first == Some((edge, end)) {
                break;
            }
            first.get_or_insert((edge, end));
            let points = from_end(edge, end);
            corners.extend_from_slice(&points[..points.len() - 1]);
            end = if edges[edge].0 == end { edges[edge].1 } else { edges[edge].0 };
            back = direction(&points.iter().rev().copied().collect::<Vec<_>>());
        }
        if let Some(outline) = Outline::of(corners, 0.0) {
            closed.push(outline);
            used += count / 2;
        }
    }
    used
}

/// What was found, with what to know about it.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) hall: Hall,
    /// How many pillars there are, those in grids one by one.
    pub(crate) pillars: usize,
    pub(crate) notes: Vec<String>,
}

fn many(count: usize, one: &str, more: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {more}") }
}

fn names(layers: &[NamedLayer]) -> String {
    const NAMED: usize = 3;
    let named: Vec<String> = layers.iter().take(NAMED).map(|layer| format!("`{}`", layer.name)).collect();
    match layers.len().saturating_sub(NAMED) {
        0 => named.join(", "),
        more => format!("{} and {more} more", named.join(", ")),
    }
}

impl Found {
    /// The inside of the walls, in the layers that hold them.
    pub(crate) fn find_walls(&mut self, layers: &[NamedLayer]) {
        let found = Outlines::of(layers);
        let Some(around) = around_all(layers) else {
            self.notes.push(format!("no walls: {} hold no lines", names(layers)));
            return;
        };
        let size = around.size();
        let largest = found.closed.iter().max_by(|a, b| area(&a.corners).total_cmp(&area(&b.corners)));
        // A piece of wall between two gates is closed too, and a room: the hall is most of it all.
        let outside = largest.filter(|outline| area(&outline.corners) >= size.x * size.y / 2.0);
        let Some(outside) = outside else {
            if size.x > 0.0 && size.y > 0.0 {
                self.hall.outline = rectangle(around);
                self.notes.push(format!(
                    "outline: the lines on {} don't close around a hall, as where a gate is open, so it is the rectangle around all of them, the walls' thickness included: check it",
                    names(layers)
                ));
            } else {
                self.notes.push(format!("no walls: the lines on {} go round nothing", names(layers)));
            }
            return;
        };
        // Walls drawn by both their sides: the inner one is as far in all the way round.
        let own = area(&outside.corners);
        let inner = |outline: &&Outline| {
            let apart = (own - area(&outline.corners)) / outside.round();
            apart > SAME && apart <= THICKEST_WALL && outside.encloses(outline)
        };
        let inside = found.closed.iter().filter(inner).min_by(|a, b| area(&a.corners).total_cmp(&area(&b.corners)));
        let inside = inside.unwrap_or(outside);
        self.hall.outline = simple(&if inside.wide > 0.0 { inside.inside_of_its_line() } else { inside.corners.clone() });
    }

    /// The pillars, in the layers that hold them, in grids where they stand in one.
    pub(crate) fn find_pillars(&mut self, layers: &[NamedLayer]) {
        let found = Outlines::of(layers);
        let layers = names(layers);
        if found.closed.len() > MOST_SHAPES {
            self.notes.push(format!("no pillars: {layers} hold {} closed shapes, more than pillars can be", found.closed.len()));
            return;
        }
        let (mut large, mut small) = (0, 0);
        let mut shapes: Vec<(Around, bool)> = Vec::new();
        for outline in &found.closed {
            let around = outline.around;
            let size = around.size();
            if size.x.max(size.y) > THICKEST {
                large += 1;
            } else {
                shapes.push((around, outline.is_turned()));
            }
        }
        let mut boxes = together(shapes, &mut large);
        boxes.retain(|(around, _)| {
            let size = around.size();
            small += usize::from(size.x.min(size.y) < THINNEST);
            size.x.min(size.y) >= THINNEST
        });
        if large > 0 {
            self.notes.push(format!("pillars: {} on {layers} left out, larger than {THICKEST} m", many(large, "shape", "shapes")));
        }
        if small > 0 {
            self.notes.push(format!("pillars: {} on {layers} left out, thinner than {} mm", many(small, "shape", "shapes"), THINNEST * 1000.0));
        }
        let turned = boxes.iter().filter(|(_, turned)| *turned).count();
        if turned > 0 {
            self.notes.push(format!("pillars: {} turned against the layout's axes, given as the rectangle around", if turned == 1 { "1 is".to_string() } else { format!("{turned} are") }));
        }
        if boxes.is_empty() {
            self.notes.push(match found.open {
                0 => format!("no pillars: {layers} hold nothing closed of a pillar's size"),
                open => format!("no pillars: {layers} hold nothing closed of a pillar's size, and {}", many(open, "line that closes nothing", "lines that close nothing")),
            });
        }
        if boxes.len() > MOST_PILLARS {
            self.notes.push(format!("no pillars: {} shapes on {layers} are of a pillar's size, and a hall can have {MOST_PILLARS} at most", boxes.len()));
            return;
        }
        self.pillars = boxes.len();
        self.hall.pillars = by_size(boxes.into_iter().map(|(around, _)| around)).into_iter().flat_map(|(size, middles)| grids(size, middles)).collect();
    }

    /// The areas kept clear, in the layers that hold them, named by the text in each or else by
    /// their layer.
    pub(crate) fn find_keep_clear(&mut self, layers: &[NamedLayer]) {
        let (mut open, mut small) = (0, 0);
        let mut areas: Vec<(usize, Outline)> = Vec::new();
        for (place, layer) in layers.iter().enumerate() {
            let found = Outlines::of(std::slice::from_ref(layer));
            open += found.open;
            for outline in found.closed {
                if area(&outline.corners) < SMALLEST_AREA {
                    small += 1;
                } else {
                    areas.push((place, outline));
                }
            }
        }
        areas.sort_by(|(_, a), (_, b)| area(&b.corners).total_cmp(&area(&a.corners)));
        let mut kept: Vec<(usize, Outline)> = Vec::new();
        let mut beyond = 0;
        for (place, outline) in areas {
            // An area's edge, its hatch and the room left in that for its name are one area.
            if kept.iter().any(|(_, larger)| larger.encloses(&outline)) {
                continue;
            }
            if kept.len() == MOST_AREAS {
                beyond += 1;
                continue;
            }
            kept.push((place, outline));
        }
        // From left to right and up, as a person reads them.
        kept.sort_by(|(_, a), (_, b)| {
            let (a, b) = (a.around.low, b.around.low);
            a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
        });
        let mut taken: HashSet<String> = HashSet::new();
        for (place, outline) in &kept {
            let layer = &layers[*place];
            let middle = outline.around.middle();
            let says = |shape: &&Shape| shape.text.as_ref().is_some_and(|text| shape.what == What::Text && text.chars().filter(|letter| letter.is_alphabetic()).count() > 1) && outline.holds(shape.points[0]);
            let text = layer.shapes.iter().filter(says).min_by(|a, b| distance(a.points[0], middle).total_cmp(&distance(b.points[0], middle)));
            let name: String = text.and_then(|shape| shape.text.as_deref()).unwrap_or(&layer.name).chars().take(LONGEST_NAME).collect();
            let name = name.trim();
            let mut unique = name.to_string();
            let mut number = 2;
            while !taken.insert(unique.clone()) {
                unique = format!("{name} {number}");
                number += 1;
            }
            self.hall.keep_clear.push(KeepClear { name: unique, area: simple(&outline.corners), up_to: None });
        }
        let layers = names(layers);
        if kept.is_empty() {
            self.notes.push(format!("no areas kept clear: nothing closed on {layers} is large enough"));
        }
        if beyond > 0 {
            self.notes.push(format!("keep_clear: the {MOST_AREAS} largest areas on {layers}, {beyond} smaller ones left out"));
        }
        if open > 0 {
            self.notes.push(format!("keep_clear: {} on {layers} left out, closing no area", many(open, "line", "lines")));
        }
        if small > 0 {
            self.notes.push(format!("keep_clear: {} on {layers} left out, smaller than {SMALLEST_AREA} m²", many(small, "shape", "shapes")));
        }
    }

    /// Takes out what a layout couldn't be saved with, such as an outline that crosses itself.
    pub(crate) fn check(&mut self, walls: &[NamedLayer]) {
        // An outline replaced and areas left out can only be wrong once each.
        for _ in 0..3 {
            let layout = crabsim_model::Layout { hall: self.hall.clone(), ..Default::default() };
            let problems = layout.check();
            if problems.is_empty() {
                return;
            }
            let mut wrong_areas: Vec<usize> = Vec::new();
            for problem in problems {
                let part: Vec<&str> = problem.pointer.split('/').skip(2).collect();
                match part[..] {
                    ["outline", ..] => {
                        self.hall.outline.clear();
                        self.hall.outline.extend(around_all(walls).into_iter().flat_map(rectangle));
                        self.notes.push(format!("outline: {}, so it is the rectangle around the walls: check it", problem.message));
                    }
                    ["pillars", ..] => {
                        self.hall.pillars.clear();
                        self.pillars = 0;
                        self.notes.push(format!("no pillars: {}", problem.message));
                    }
                    ["keep_clear", place, ..] => {
                        wrong_areas.extend(place.parse::<usize>().ok());
                        self.notes.push(format!("keep_clear: one area left out: {}", problem.message));
                    }
                    _ => {}
                }
            }
            let mut place = 0;
            self.hall.keep_clear.retain(|_| {
                place += 1;
                !wrong_areas.contains(&(place - 1))
            });
        }
    }
}

/// The rectangle around all the lines and fills of some layers.
fn around_all(layers: &[NamedLayer]) -> Option<Around> {
    let drawn = layers.iter().flat_map(|layer| &layer.shapes).filter(|shape| is_line(shape.what) || matches!(shape.what, What::Hatch | What::Fill));
    let around = drawn.filter_map(|shape| Some(Around::of(shape.points.iter().copied())?.wider(shape.wide / 2.0)));
    around.reduce(Around::with)
}

fn rectangle(around: Around) -> Vec<Point> {
    let (low, high) = (rounded_point(around.low), rounded_point(around.high));
    vec![low, Point { x: high.x, y: low.y }, high, Point { x: low.x, y: high.y }]
}

/// The rectangles around what touches: a pillar's outline, the hatch in it and the plates of its
/// profile are one. Each with whether any of it is turned. What is too large together is left out
/// and counted in `large`.
fn together(mut shapes: Vec<(Around, bool)>, large: &mut usize) -> Vec<(Around, bool)> {
    loop {
        // From left to right, each is compared with those that reach as far as it begins.
        shapes.sort_by(|(a, _), (b, _)| a.low.x.total_cmp(&b.low.x));
        let mut group: Vec<usize> = (0..shapes.len()).collect();
        let first_of = |group: &mut Vec<usize>, mut place: usize| {
            while group[place] != place {
                group[place] = group[group[place]];
                place = group[place];
            }
            place
        };
        let mut reaching: Vec<usize> = Vec::new();
        for place in 0..shapes.len() {
            let around = shapes[place].0.wider(SAME / 5.0);
            reaching.retain(|&other| shapes[other].0.high.x >= around.low.x);
            for &other in reaching.iter().filter(|&&other| shapes[other].0.meets(&around)) {
                let (a, b) = (first_of(&mut group, other), first_of(&mut group, place));
                group[a.max(b)] = a.min(b);
            }
            reaching.push(place);
        }
        let mut made: Vec<Option<(Around, bool)>> = vec![None; shapes.len()];
        for (place, &(around, turned)) in shapes.iter().enumerate() {
            let there = &mut made[first_of(&mut group, place)];
            *there = Some(there.map_or((around, turned), |(other, its)| (other.with(around), turned || its)));
        }
        let before = shapes.len();
        shapes = made.into_iter().flatten().collect();
        let all = shapes.len();
        shapes.retain(|(around, _)| around.size().x.max(around.size().y) <= THICKEST);
        *large += all - shapes.len();
        // The rectangle around some may now touch what they didn't.
        if all == before {
            return shapes;
        }
    }
}

/// The middles of the pillars of each size, the most common size first.
fn by_size(boxes: impl Iterator<Item = Around>) -> Vec<(Point, Vec<Point>)> {
    let mut sizes: BTreeMap<(i64, i64), Vec<Point>> = BTreeMap::new();
    for around in boxes {
        let size = around.size();
        sizes.entry(((size.x * 1000.0).round() as i64, (size.y * 1000.0).round() as i64)).or_default().push(around.middle());
    }
    let mut sizes: Vec<((i64, i64), Vec<Point>)> = sizes.into_iter().collect();
    sizes.sort_by_key(|(size, middles)| (std::cmp::Reverse(middles.len()), *size));
    let mut groups: Vec<((i64, i64), Vec<Point>)> = Vec::new();
    let same = (SAME * 1000.0) as i64;
    for (size, middles) in sizes {
        match groups.iter_mut().find(|(there, _)| (there.0 - size.0).abs() <= same && (there.1 - size.1).abs() <= same) {
            Some((_, there)) => there.extend(middles),
            None => groups.push((size, middles)),
        }
    }
    groups.into_iter().map(|((x, y), middles)| (Point { x: x as f64 / 1000.0, y: y as f64 / 1000.0 }, middles)).collect()
}

/// The places along an axis where pillars stand, those closer than [`SAME`] one, and for each
/// pillar which it is at.
fn lines_along(at: impl Iterator<Item = f64>) -> (Vec<f64>, Vec<usize>) {
    let at: Vec<f64> = at.collect();
    let mut order: Vec<usize> = (0..at.len()).collect();
    order.sort_by(|&a, &b| at[a].total_cmp(&at[b]));
    // The places in each line, in order: its middle one is where it is, since a few that are a hair
    // off would move the mean.
    let (mut lines, mut of): (Vec<Vec<f64>>, Vec<usize>) = (Vec::new(), vec![0; at.len()]);
    for place in order {
        match lines.last_mut() {
            Some(line) if at[place] - line[0] <= SAME => line.push(at[place]),
            _ => lines.push(vec![at[place]]),
        }
        of[place] = lines.len() - 1;
    }
    (lines.into_iter().map(|line| rounded(line[line.len() / 2])).collect(), of)
}

/// The lines from `first` on that are one distance apart, that from `first` to `second`, as many
/// as there are.
fn evenly(lines: &[f64], first: usize, second: usize) -> Vec<usize> {
    let mut found = vec![first, second];
    loop {
        let last = *found.last().expect("there are two");
        let every = (lines[last] - lines[first]) / (found.len() - 1) as f64;
        let to = lines[first] + every * found.len() as f64;
        let near = lines.partition_point(|&line| line < to - SAME);
        if near <= last || lines.get(near).is_none_or(|&line| line > to + SAME) {
            break;
        }
        found.push(near);
    }
    // Each may be a little off, but not more and more.
    let every = (lines[found[found.len() - 1]] - lines[first]) / (found.len() - 1) as f64;
    let off = found.iter().enumerate().any(|(count, &line)| (lines[first] + every * count as f64 - lines[line]).abs() > SAME);
    if off { vec![first] } else { found }
}

/// Pillars of one size as few entries: from the lowest one on the left, the grid without a gap
/// that starts there, then the same with those left over.
fn grids(size: Point, middles: Vec<Point>) -> Vec<Pillars> {
    /// How many further pillars along each axis are tried as the next one of a grid.
    const TRIED: usize = 8;
    let (columns, of_column) = lines_along(middles.iter().map(|at| at.x));
    let (rows, of_row) = lines_along(middles.iter().map(|at| at.y));
    // By row, then column, so that the first left is the lowest one on the left.
    let mut left: BTreeSet<(usize, usize)> = of_row.into_iter().zip(of_column).collect();
    let mut by_column: BTreeSet<(usize, usize)> = left.iter().map(|&(row, column)| (column, row)).collect();
    let mut found = Vec::new();
    while let Some(&(row, column)) = left.first() {
        let mut best: (usize, Vec<usize>, Vec<usize>) = (1, vec![column], vec![row]);
        let across: Vec<usize> = left.range((row, column + 1)..(row + 1, 0)).map(|&(_, column)| column).take(TRIED).collect();
        let up: Vec<usize> = by_column.range((column, row + 1)..(column + 1, 0)).map(|&(_, row)| row).take(TRIED).collect();
        let ways = |lines: &[f64], first: usize, others: Vec<usize>| -> Vec<Vec<usize>> { std::iter::once(vec![first]).chain(others.into_iter().map(|second| evenly(lines, first, second)).filter(|way| way.len() > 1)).collect() };
        let ups = ways(&rows, row, up);
        for along in ways(&columns, column, across) {
            for up in &ups {
                let (mut wide, mut most) = (along.len(), (0, 0));
                for (tall, &row) in up.iter().enumerate() {
                    wide = along[..wide].iter().take_while(|&&column| left.contains(&(row, column))).count();
                    if wide == 0 {
                        break;
                    }
                    if wide * (tall + 1) > most.0 * most.1 {
                        most = (wide, tall + 1);
                    }
                }
                // The nearest come first, and one further apart has to be clearly larger: where a
                // pillar is left out for a gate, every second one isn't a grid of its own.
                if 2 * most.0 * most.1 > 3 * best.0 {
                    best = (most.0 * most.1, along[..most.0].to_vec(), up[..most.1].to_vec());
                }
            }
        }
        let (count, along, up) = best;
        if count < A_GRID {
            left.remove(&(row, column));
            by_column.remove(&(column, row));
            found.push(Pillars { size, place: PillarPlace::At(Point { x: columns[column], y: rows[row] }), height: None });
            continue;
        }
        for &row in &up {
            for &column in &along {
                left.remove(&(row, column));
                by_column.remove(&(column, row));
            }
        }
        // Rounded so that the last one is at `to` exactly, which its count is worked out from.
        let fine = |metres: f64| (metres * 1e5).round() / 1e5 + 0.0;
        let apart = |lines: &[f64], way: &[usize]| if way.len() > 1 { fine((lines[way[way.len() - 1]] - lines[way[0]]) / (way.len() - 1) as f64) } else { 0.0 };
        let every = Point { x: apart(&columns, &along), y: apart(&rows, &up) };
        let from = Point { x: columns[column], y: rows[row] };
        let to = Point { x: fine(from.x + every.x * (along.len() - 1) as f64), y: fine(from.y + every.y * (up.len() - 1) as f64) };
        found.push(Pillars { size, place: PillarPlace::Grid { every, from, to }, height: None });
    }
    // Grids first, the largest on top.
    found.sort_by_key(|pillars| std::cmp::Reverse(pillars.counts().0 * pillars.counts().1));
    found
}
