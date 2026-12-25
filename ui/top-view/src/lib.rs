//! What a view from above draws of a model, worked out with no Bevy or egui types: each object
//! where it stands, a conveyor's band along its path, where connections start and end, and the
//! arrows, rings and labels on them ([`TopView`]), with the colours in [`look`]. The window's
//! canvas draws it, and so does the catalogue's `draw_model` for agents (ADR 0046, spec issue
//! 416, L5), so both show a model alike.

pub mod look;
mod place;

pub use place::{exit_lists_of, lay_out, shapes_of, PlacedHall};

use crabsim::{ModelDescription, ObjectKind, Side};
use crabsim_model::{Model, SketchedConnection};

/// A point on the floor in metres, or on screen in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}

/// One material-flow object as the 2D view draws it: a rectangle on the floor, seen from above.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectView {
    pub id: u32,
    pub kind: ObjectKind,
    pub name: String,
    /// The instance's stream, which a model file keeps through every edit (ADR 0012), so it
    /// names the instance across renames, moves and the ids shifting when another is removed.
    pub stream: u64,
    pub centre: Point,
    /// Along the object's own x axis, before rotation.
    pub length: f64,
    pub width: f64,
    /// Counterclockwise, seen from above.
    pub rotation_degrees: f64,
    /// How high it stands, in metres, from its position.
    pub z: f64,
    /// A conveyor's path, which it is drawn along, and which places its MUs, its ends and where a
    /// click finds it. Nothing for any other object.
    pub shape: Option<Shape>,
    /// A cross conveyor's four sides, by `Side::index`: what each is for. Nothing for any other
    /// object.
    pub sides: Option<[SideUse; 4]>,
    /// An Indexing table's places (ADR 0034), drawn round it. Nothing for any other object.
    pub table: Option<TableLayout>,
}

/// An Indexing table's places as the view draws them: how many, and where it loads and unloads,
/// each counted from 0. Place 1 is at the left, the places following it clockwise, the way the
/// table turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableLayout {
    pub places: u16,
    pub load: u16,
    pub unload: u16,
}

/// What a place of an Indexing table is for, as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceRole {
    Load,
    Unload,
    /// Loaded and unloaded at the same place.
    LoadAndUnload,
    Work,
}

/// What a cross conveyor's side is for (spec issue 148): nothing, MUs coming in from `from`, or
/// MUs leaving to `to`, with the destinations the side lists, which MUs going there turn to.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum SideUse {
    #[default]
    Free,
    Entry { from: u32 },
    Exit { to: u32, destinations: Vec<String> },
}

/// A conveyor's path as the view draws it (spec issue 141): points along its centreline, in the
/// order its MUs travel, relative to its centre so they move with it, and labels for its rises,
/// helices and heights.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    pub width: f64,
    pub points: Vec<ShapePoint>,
    pub labels: Vec<(Point, String)>,
}

/// One point along a conveyor's centreline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapePoint {
    /// How far along it from where its MUs enter, in metres in 3D, as an MU's place on it is.
    pub along: f64,
    /// Relative to the conveyor's centre.
    pub at: Point,
    /// The way its MUs head there, counterclockwise from the x axis.
    pub heading_degrees: f64,
    pub z: f64,
}

impl Shape {
    /// A straight conveyor of `length` and `width`, turned by `rotation_degrees`, centred on its
    /// middle: what a conveyor is without a drawing of its path.
    pub fn straight(length: f64, width: f64, rotation_degrees: f64) -> Shape {
        let end = |x: f64, along: f64| ShapePoint { along, at: rotate(Point { x, y: 0.0 }, rotation_degrees), heading_degrees: rotation_degrees, z: 0.0 };
        Shape { width, points: vec![end(-length / 2.0, 0.0), end(length / 2.0, length)], labels: Vec::new() }
    }

    /// Its length, along it in 3D.
    pub fn length(&self) -> f64 {
        self.points.last().map_or(0.0, |point| point.along)
    }

    /// Where a place `along` it is, relative to its centre, and the way MUs head there, between
    /// the two points around it. Clamped to its ends.
    pub fn at(&self, along: f64) -> (Point, f64) {
        let Some(first) = self.points.first() else { return (Point::default(), 0.0) };
        let after = self.points.partition_point(|point| point.along < along);
        if after == 0 {
            return (first.at, first.heading_degrees);
        }
        let Some(&next) = self.points.get(after) else {
            let last = self.points[self.points.len() - 1];
            return (last.at, last.heading_degrees);
        };
        let previous = self.points[after - 1];
        let share = if next.along > previous.along { (along - previous.along) / (next.along - previous.along) } else { 0.0 };
        let at = Point { x: previous.at.x + (next.at.x - previous.at.x) * share, y: previous.at.y + (next.at.y - previous.at.y) * share };
        // Between two points the heading turns evenly, the short way round.
        let turn = (next.heading_degrees - previous.heading_degrees + 540.0).rem_euclid(360.0) - 180.0;
        (at, previous.heading_degrees + turn * share)
    }

    /// The band it covers, `half` metres to each side of its centreline, going round: along its
    /// left side, then back along its right, relative to its centre.
    pub fn band(&self, half: f64) -> Vec<Point> {
        let side = |point: &ShapePoint, sign: f64| {
            let (sin, cos) = point.heading_degrees.to_radians().sin_cos();
            Point { x: point.at.x - sin * half * sign, y: point.at.y + cos * half * sign }
        };
        let mut band: Vec<Point> = self.points.iter().map(|point| side(point, 1.0)).collect();
        band.extend(self.points.iter().rev().map(|point| side(point, -1.0)));
        band
    }
}

/// A connection drawn from the edge of one object to the edge of its successor, or from and to
/// the middle of a cross conveyor's side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Connection {
    pub from: u32,
    pub to: u32,
    pub start: Point,
    pub end: Point,
    /// The side of `from` it leaves by, where `from` is a cross conveyor.
    pub from_side: Option<Side>,
    /// The side of `to` it comes in by, where `to` is a cross conveyor.
    pub to_side: Option<Side>,
}

/// About how long a dash of a placeholder's outline is, and the gap after it, in metres.
const DASH: f64 = 0.2;

/// Space between objects placed by the fallback, for objects the model hasn't placed.
const FALLBACK_SPACING: f64 = 3.0;

/// A model's objects and connections as seen from above.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TopView {
    /// Every object, its id its place in the list.
    pub objects: Vec<ObjectView>,
    pub connections: Vec<Connection>,
}

impl TopView {
    /// The view of `model`. An object the model hasn't named is called by its type and id, and one
    /// it hasn't placed stands in a row below the origin.
    pub fn new(model: &ModelDescription) -> TopView {
        let objects: Vec<ObjectView> = (0..model.object_count())
            .map(|id| {
                let kind = model.kind(id);
                let size = model.dimensions(id);
                let centre = match model.position(id) {
                    Some(position) => Point { x: position.x, y: position.y },
                    None => Point { x: id as f64 * FALLBACK_SPACING, y: -FALLBACK_SPACING },
                };
                ObjectView {
                    id,
                    kind,
                    name: model.name(id).map_or_else(|| format!("{kind:?} {id}"), str::to_owned),
                    stream: model.stream(id),
                    centre,
                    length: size.length,
                    width: size.width,
                    rotation_degrees: size.rotation_degrees,
                    z: model.position(id).map_or(0.0, |position| position.z),
                    shape: (kind == ObjectKind::Conveyor).then(|| Shape::straight(size.length, size.width, size.rotation_degrees)),
                    sides: (kind == ObjectKind::CrossConveyor).then(Default::default),
                    table: model.indexing(id).map(|indexing| TableLayout { places: indexing.times.len() as u16, load: indexing.load, unload: indexing.unload }),
                }
            })
            .collect();
        let connections = (0..model.object_count()).flat_map(|from| model.successors(from).iter().map(move |&to| (from, to))).map(|(from, to)| {
            let (from_side, to_side) = model.connection_sides(from, to);
            (from, to, from_side, to_side)
        });
        let connections: Vec<_> = connections.collect();
        let mut view = TopView { objects, connections: Vec::new() };
        view.connect(connections);
        view
    }

    /// The view of a model file as far as it can be read, whatever its problems: every instance,
    /// conveyors along their paths, cross conveyors with where their sides lead, and every
    /// connection whose two ends exist. What has no place is laid out ([`lay_out`]).
    pub fn of(model: &Model) -> TopView {
        let mut sketch = model.sketch();
        lay_out(&mut sketch.description);
        let mut view = TopView::new(&sketch.description);
        view.set_connections(&sketch.connections);
        view.set_shapes(shapes_of(model));
        view.set_exit_lists(exit_lists_of(model));
        view
    }

    /// Draws these connections in place of those there, as a model with problems has them: of
    /// several between the same objects, which lie on one line, the first.
    pub fn set_connections(&mut self, connections: &[SketchedConnection]) {
        for object in &mut self.objects {
            object.sides = object.sides.as_ref().map(|_| Default::default());
        }
        let count = self.objects.len() as u32;
        let mut seen = std::collections::HashSet::new();
        let drawn = connections.iter().filter(|found| found.from < count && found.to < count && found.from != found.to && seen.insert((found.from, found.to)));
        let drawn: Vec<_> = drawn.map(|found| (found.from, found.to, found.from_side, found.to_side)).collect();
        self.connect(drawn);
    }

    /// Takes these as the connections, from, to and the sides they leave and come in by, noting
    /// on each cross conveyor what its sides are for.
    fn connect(&mut self, connections: Vec<(u32, u32, Option<Side>, Option<Side>)>) {
        for &(from, to, from_side, to_side) in &connections {
            if let Some(side) = from_side {
                self.objects[from as usize].set_side(side, SideUse::Exit { to, destinations: Vec::new() });
            }
            if let Some(side) = to_side {
                self.objects[to as usize].set_side(side, SideUse::Entry { from });
            }
        }
        self.connections =
            connections.into_iter().map(|(from, to, from_side, to_side)| Connection { from, to, start: Point::default(), end: Point::default(), from_side, to_side }).collect();
        place_connections(&self.objects, &mut self.connections);
    }

    /// Draws each conveyor named along its path, as the model file lays it, rather than straight
    /// along its rotation, and its connections from and to its ends.
    pub fn set_shapes(&mut self, shapes: Vec<(u32, Shape)>) {
        for (id, shape) in shapes {
            if let Some(object) = self.objects.get_mut(id as usize).filter(|object| object.kind == ObjectKind::Conveyor) {
                object.shape = Some(shape);
            }
        }
        place_connections(&self.objects, &mut self.connections);
    }

    /// Labels each cross conveyor's exit sides with the destinations they list, as the model file
    /// names them: for each cross conveyor by id, each side's names.
    pub fn set_exit_lists(&mut self, lists: Vec<(u32, Vec<(Side, Vec<String>)>)>) {
        for (id, sides) in lists {
            let Some(uses) = self.objects.get_mut(id as usize).and_then(|object| object.sides.as_mut()) else { continue };
            for (side, names) in sides {
                if let SideUse::Exit { destinations, .. } = &mut uses[side.index()] {
                    *destinations = names;
                }
            }
        }
    }

    /// The smallest rectangle on the floor holding every object whole.
    pub fn bounds(&self) -> Rect {
        let mut bounds = Rect { min: Point { x: f64::MAX, y: f64::MAX }, max: Point { x: f64::MIN, y: f64::MIN } };
        for corner in self.objects.iter().flat_map(ObjectView::corners) {
            bounds.min.x = bounds.min.x.min(corner.x);
            bounds.min.y = bounds.min.y.min(corner.y);
            bounds.max.x = bounds.max.x.max(corner.x);
            bounds.max.y = bounds.max.y.max(corner.y);
        }
        if self.objects.is_empty() {
            bounds = Rect { min: Point::default(), max: Point::default() };
        }
        bounds
    }

    /// The arrows drawn on each cross conveyor: at each entry side one pointing in, and at each
    /// exit side one pointing out, from and to the side's middle, inside its footprint.
    pub fn side_arrows(&self) -> Vec<(Point, Point)> {
        let mut arrows = Vec::new();
        for object in &self.objects {
            let Some(sides) = &object.sides else { continue };
            let reach = 0.3 * object.length.min(object.width);
            for side in Side::ALL {
                let edge = object.side_middle(side);
                let inside = object.local_to_world(scaled(side_local(side, object.length, object.width), 1.0 - 2.0 * reach / object.across(side)));
                match sides[side.index()] {
                    SideUse::Entry { .. } => arrows.push((edge, inside)),
                    SideUse::Exit { .. } => arrows.push((inside, edge)),
                    SideUse::Free => {}
                }
            }
        }
        arrows
    }

    /// Each Indexing table's ring: its centre and radius, on the floor.
    pub fn table_rings(&self) -> Vec<(Point, f64)> {
        self.objects.iter().filter(|object| object.table.is_some()).map(|object| (object.centre, object.table_radius())).collect()
    }

    /// Each place of every Indexing table: where it is, how big it is drawn and what it is for.
    pub fn table_places(&self) -> Vec<(Point, f64, PlaceRole)> {
        let mut places = Vec::new();
        for object in &self.objects {
            let Some(table) = object.table else { continue };
            let size = object.place_radius(table.places);
            for place in 0..table.places {
                let role = match (place == table.load, place == table.unload) {
                    (true, true) => PlaceRole::LoadAndUnload,
                    (true, false) => PlaceRole::Load,
                    (false, true) => PlaceRole::Unload,
                    (false, false) => PlaceRole::Work,
                };
                places.push((object.place_spot(place, table.places), size, role));
            }
        }
        places
    }

    /// The grid drawn on each Table and List, which says what it is (ADR 0044): its outline, with two
    /// lines across and two down inside.
    pub fn grids(&self) -> Vec<(Point, Point)> {
        let mut lines = Vec::new();
        for object in self.objects.iter().filter(|object| object.kind == ObjectKind::Table) {
            for at in 0..=3 {
                let share = f64::from(at) / 3.0 - 0.5;
                let line = |from: (f64, f64), to: (f64, f64)| (object.local_to_world(Point { x: from.0, y: from.1 }), object.local_to_world(Point { x: to.0, y: to.1 }));
                let (x, y) = (object.length / 2.0, object.width / 2.0);
                lines.push(line((-x, share * object.width), (x, share * object.width)));
                lines.push(line((share * object.length, -y), (share * object.length, y)));
            }
        }
        lines
    }

    /// The straight ways across each cross conveyor: from each entry side's middle to the
    /// opposite side's, where that side is an exit, the way MUs no exit lists go.
    pub fn straight_ways(&self) -> Vec<(Point, Point)> {
        let mut ways = Vec::new();
        for object in &self.objects {
            let Some(sides) = &object.sides else { continue };
            for side in Side::ALL {
                if matches!(sides[side.index()], SideUse::Entry { .. }) && matches!(sides[side.opposite().index()], SideUse::Exit { .. }) {
                    ways.push((object.side_middle(side), object.side_middle(side.opposite())));
                }
            }
        }
        ways
    }

    /// Each cross conveyor's exit sides that list destinations, labelled with them just outside
    /// the side, such as "Mill, Rework".
    pub fn exit_labels(&self) -> Vec<(Point, String)> {
        let mut labels = Vec::new();
        for object in &self.objects {
            let Some(sides) = &object.sides else { continue };
            for side in Side::ALL {
                if let SideUse::Exit { destinations, .. } = &sides[side.index()]
                    && !destinations.is_empty()
                {
                    let (sin, cos) = (object.rotation_degrees + side_heading(side)).to_radians().sin_cos();
                    let edge = object.side_middle(side);
                    labels.push((Point { x: edge.x + cos * EXIT_LABEL_GAP, y: edge.y + sin * EXIT_LABEL_GAP }, destinations.join(", ")));
                }
            }
        }
        labels
    }

    /// Which way each conveyor goes, as arrows along it: one about every 4 m, each across the
    /// middle of its stretch, the way its MUs travel.
    pub fn belt_directions(&self) -> Vec<(Point, Point)> {
        let mut arrows = Vec::new();
        for belt in self.objects.iter() {
            let Some(shape) = &belt.shape else { continue };
            let length = shape.length();
            let count = (length / 4.0).round().max(1.0);
            let stretch = length / count;
            let half = (stretch * 0.3).min(0.6);
            let world = |along: f64| {
                let at = shape.at(along).0;
                Point { x: belt.centre.x + at.x, y: belt.centre.y + at.y }
            };
            for piece in 0..count as usize {
                let middle = (piece as f64 + 0.5) * stretch;
                arrows.push((world(middle - half), world(middle + half)));
            }
        }
        arrows
    }

    /// The labels drawn along each conveyor, on the floor: its rises, its helices' turns and
    /// rises, and its ends' heights where they aren't 0.
    pub fn path_labels(&self) -> Vec<(Point, &str)> {
        self.objects
            .iter()
            .filter_map(|object| Some((object, object.shape.as_ref()?)))
            .flat_map(|(object, shape)| shape.labels.iter().map(move |(at, text)| (Point { x: object.centre.x + at.x, y: object.centre.y + at.y }, text.as_str())))
            .collect()
    }
}

impl ObjectView {
    pub fn corners(&self) -> Vec<Point> {
        self.outline(0.0)
    }

    /// The footprint's outline, grown by `margin` metres on every side, going round: a
    /// conveyor's band along its path, or anything else's rectangle.
    pub fn outline(&self, margin: f64) -> Vec<Point> {
        if let Some(shape) = &self.shape {
            return shape.band(shape.width / 2.0 + margin).into_iter().map(|at| Point { x: self.centre.x + at.x, y: self.centre.y + at.y }).collect();
        }
        let (half_length, half_width) = (self.length / 2.0 + margin, self.width / 2.0 + margin);
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(sx, sy)| self.local_to_world(Point { x: sx * half_length, y: sy * half_width }))
            .to_vec()
    }

    /// How far down its footprint reaches on the floor, for its name drawn beneath it.
    pub fn lowest(&self) -> f64 {
        self.corners().iter().map(|corner| corner.y).fold(f64::MAX, f64::min)
    }

    /// Its footprint's outline as dashes, each a start and an end, a side beginning and ending with
    /// one so its corners show.
    pub fn dashed_outline(&self) -> Vec<(Point, Point)> {
        let corners = self.outline(0.0);
        let mut dashes = Vec::new();
        for (at, &from) in corners.iter().enumerate() {
            let to = corners[(at + 1) % corners.len()];
            // An odd number of pieces, every other one drawn.
            let pieces = ((distance(from, to) / DASH) as usize).clamp(3, 101) | 1;
            let along = |piece: usize| {
                let share = piece as f64 / pieces as f64;
                Point { x: from.x + (to.x - from.x) * share, y: from.y + (to.y - from.y) * share }
            };
            dashes.extend((0..pieces).step_by(2).map(|piece| (along(piece), along(piece + 1))));
        }
        dashes
    }

    /// Half how wide and how tall its footprint is on the floor, as turned.
    pub fn half_extent(&self) -> Point {
        let (sin, cos) = self.rotation_degrees.to_radians().sin_cos();
        Point { x: (cos.abs() * self.length + sin.abs() * self.width) / 2.0, y: (sin.abs() * self.length + cos.abs() * self.width) / 2.0 }
    }

    /// The corner of its footprint that lies furthest up and to the left on the floor.
    pub fn top_left(&self) -> Point {
        let corners = self.corners();
        corners.into_iter().max_by(|a, b| (a.y - a.x).total_cmp(&(b.y - b.x))).unwrap_or(self.centre)
    }

    /// Where its MUs enter and leave a conveyor, on the floor, with the way they head there.
    pub fn ends(&self) -> Option<((Point, f64), (Point, f64))> {
        let shape = self.shape.as_ref()?;
        let (first, last) = (shape.points.first()?, shape.points.last()?);
        let world = |point: &ShapePoint| (Point { x: self.centre.x + point.at.x, y: self.centre.y + point.at.y }, point.heading_degrees);
        Some((world(first), world(last)))
    }

    /// How long and wide each place is when it holds `count` MUs, as `mu_spots` lays them out.
    pub fn mu_cell(&self, count: usize) -> (f64, f64) {
        let columns = (count as f64).sqrt().ceil().max(1.0) as usize;
        let rows = count.div_ceil(columns).max(1);
        (self.length / columns as f64, self.width / rows as f64)
    }

    /// Where `count` MUs sit in the footprint: spread over a grid, in the order held, starting
    /// at the top left. One sits in the middle.
    pub fn mu_spots(&self, count: usize) -> Vec<Point> {
        let columns = (count as f64).sqrt().ceil().max(1.0) as usize;
        let rows = count.div_ceil(columns).max(1);
        let (step_x, step_y) = (self.length / columns as f64, self.width / rows as f64);
        (0..count)
            .map(|index| {
                let (column, row) = (index % columns, index / columns);
                self.local_to_world(Point {
                    x: (column as f64 + 0.5) * step_x - self.length / 2.0,
                    y: self.width / 2.0 - (row as f64 + 0.5) * step_y,
                })
            })
            .collect()
    }

    pub fn holds(&self, floor: Point) -> bool {
        if let Some(shape) = &self.shape {
            let local = Point { x: floor.x - self.centre.x, y: floor.y - self.centre.y };
            // Its band ends square at its start and end, as drawn, rather than round, so a click
            // on the object it meets there, such as a cross conveyor, finds that object.
            let last = shape.points.len().saturating_sub(2);
            return shape.points.windows(2).enumerate().any(|(index, pair)| {
                let (start, end) = (pair[0].at, pair[1].at);
                let (dx, dy) = (end.x - start.x, end.y - start.y);
                let along = (local.x - start.x) * dx + (local.y - start.y) * dy;
                let beyond = (index == 0 && along < 0.0) || (index == last && along > dx * dx + dy * dy);
                !beyond && distance_to_segment(local, start, end) <= shape.width / 2.0
            });
        }
        let local = rotate(Point { x: floor.x - self.centre.x, y: floor.y - self.centre.y }, -self.rotation_degrees);
        local.x.abs() <= self.length / 2.0 && local.y.abs() <= self.width / 2.0
    }

    /// Where a connection leaves the object: a conveyor's end, otherwise where a line towards
    /// `target` crosses its outline.
    pub fn leaving_towards(&self, target: Point) -> Point {
        if let Some((_, (end, _))) = self.ends() {
            return end;
        }
        self.edge_towards(target)
    }

    /// Where a connection arrives at the object: a conveyor's start, otherwise where a line from
    /// `source` crosses its outline.
    pub fn entering_from(&self, source: Point) -> Point {
        if let Some(((start, _), _)) = self.ends() {
            return start;
        }
        self.edge_towards(source)
    }

    /// Where a line from the centre towards `target` crosses the object's outline.
    fn edge_towards(&self, target: Point) -> Point {
        let along = Point { x: target.x - self.centre.x, y: target.y - self.centre.y };
        let local = rotate(along, -self.rotation_degrees);
        let reach = |half: f64, d: f64| if d == 0.0 { f64::INFINITY } else { half / d.abs() };
        let scale = reach(self.length / 2.0, local.x).min(reach(self.width / 2.0, local.y));
        if !scale.is_finite() {
            return self.centre;
        }
        Point { x: self.centre.x + along.x * scale, y: self.centre.y + along.y * scale }
    }

    /// An Indexing table's radius: the circle within its footprint.
    pub fn table_radius(&self) -> f64 {
        self.length.min(self.width) / 2.0
    }

    /// Where an Indexing table's place is, of `places`: on a circle inside its ring, place 1 at
    /// the left and the others following clockwise, turned with the table.
    pub fn place_spot(&self, place: u16, places: u16) -> Point {
        let radius = self.table_radius() - self.place_radius(places);
        let angle = (180.0 - f64::from(place) * 360.0 / f64::from(places.max(1))).to_radians();
        self.local_to_world(Point { x: radius * angle.cos(), y: radius * angle.sin() })
    }

    /// How big a place is drawn: as large as fits between its neighbours and inside the ring.
    pub fn place_radius(&self, places: u16) -> f64 {
        let outer = self.table_radius();
        let apart = std::f64::consts::PI / f64::from(places.max(2));
        (outer * apart.sin() / (1.0 + apart.sin())).min(outer / 3.0)
    }

    pub fn local_to_world(&self, local: Point) -> Point {
        let turned = rotate(local, self.rotation_degrees);
        Point { x: self.centre.x + turned.x, y: self.centre.y + turned.y }
    }

    /// The middle of a cross conveyor's side, on the floor.
    pub fn side_middle(&self, side: Side) -> Point {
        self.local_to_world(side_local(side, self.length, self.width))
    }

    /// How far it is across from `side` to the opposite side.
    fn across(&self, side: Side) -> f64 {
        if side.along_length() { self.length } else { self.width }
    }

    fn set_side(&mut self, side: Side, used: SideUse) {
        if let Some(sides) = self.sides.as_mut() {
            sides[side.index()] = used;
        }
    }
}

/// How far `point` is from the segment from `start` to `end`.
pub fn distance_to_segment(point: Point, start: Point, end: Point) -> f64 {
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    let length_squared = dx * dx + dy * dy;
    let along = if length_squared == 0.0 { 0.0 } else { (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_squared).clamp(0.0, 1.0) };
    let (x, y) = (start.x + along * dx, start.y + along * dy);
    ((point.x - x).powi(2) + (point.y - y).powi(2)).sqrt()
}

/// Where each connection starts and ends: at a cross conveyor's side's middle, at a conveyor's
/// end, or where the line between the two objects crosses an outline.
fn place_connections(objects: &[ObjectView], connections: &mut [Connection]) {
    for connection in connections {
        let (from, to) = (&objects[connection.from as usize], &objects[connection.to as usize]);
        let leaves = connection.from_side.map(|side| from.side_middle(side));
        let arrives = connection.to_side.map(|side| to.side_middle(side));
        connection.start = leaves.unwrap_or_else(|| from.leaving_towards(arrives.unwrap_or(to.centre)));
        connection.end = arrives.unwrap_or_else(|| to.entering_from(leaves.unwrap_or(from.centre)));
    }
}

/// How far outside its side a cross conveyor's exit is labelled, in metres.
const EXIT_LABEL_GAP: f64 = 0.35;

/// The middle of a side of a footprint `length` long and `width` wide, in its own frame.
pub fn side_local(side: Side, length: f64, width: f64) -> Point {
    match side {
        Side::Front => Point { x: length / 2.0, y: 0.0 },
        Side::Back => Point { x: -length / 2.0, y: 0.0 },
        Side::Left => Point { x: 0.0, y: width / 2.0 },
        Side::Right => Point { x: 0.0, y: -width / 2.0 },
    }
}

/// The way out through a side, counterclockwise from the object's own x axis.
pub fn side_heading(side: Side) -> f64 {
    match side {
        Side::Front => 0.0,
        Side::Left => 90.0,
        Side::Back => 180.0,
        Side::Right => 270.0,
    }
}

fn scaled(point: Point, by: f64) -> Point {
    Point { x: point.x * by, y: point.y * by }
}

pub fn distance(a: Point, b: Point) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn rotate(point: Point, degrees: f64) -> Point {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Point { x: point.x * cos - point.y * sin, y: point.x * sin + point.y * cos }
}
