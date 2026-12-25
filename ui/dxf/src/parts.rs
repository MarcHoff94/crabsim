//! What a drawing's layers hold, part by part: each line, closed outline, hatch, text and block
//! as the file has it, where the picture has only what they come to. A hall's pillars, walls and
//! areas are found in them (ADR 0046, spec issue 416, L10). Kept only for who asks
//! ([`crate::read_contents`]), so that reading a drawing to show it costs what it did.

use crate::curves::{circle, Tolerance};
use crate::picture::Picture;
use crate::read::plane;
use crate::shapes::{Placing, Point, Shapes, Style};
use crate::tags::Record;
use std::rc::Rc;

/// How much room the parts of one drawing take at most, blocks taken apart, in points of 16 bytes:
/// about 3,000,000 lines.
const MOST: usize = 18_000_000;

/// The most characters kept of one text.
const MOST_CHARACTERS: usize = 200;

/// What a part of a drawing is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum What {
    Line,
    /// Lines and arcs from corner to corner.
    Polyline,
    Circle,
    Arc,
    /// An ellipse or a spline.
    Curve,
    /// One of a hatch's boundaries.
    Hatch,
    /// A filled corner to corner shape.
    Fill,
    /// A face or a net of them in space, of which only the edges are drawn.
    Mesh,
    /// By its middle.
    Text,
    Dimension,
    Table,
    Leader,
    /// Where a block is inserted, on its insert's layer. What it draws comes as parts of its own,
    /// on the layers these are on.
    Block,
}

/// One part of a drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// By its place in [`Contents::layers`].
    pub layer: usize,
    pub what: What,
    /// Its points' places in [`Contents::points`]: see [`Contents::points_of`].
    from: usize,
    to: usize,
    /// How wide the line itself is drawn, 0 for a plain one.
    pub wide: f64,
    /// What a text says, its lines a space apart, or a block's name.
    pub text: Option<Rc<str>>,
}

/// A layer of the file, whether anything is on it or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerName {
    pub name: String,
    /// Whether the drawing has it switched off or frozen.
    pub off: bool,
}

/// A drawing with what its layers hold.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Contents {
    pub picture: Picture,
    pub layers: Vec<LayerName>,
    pub parts: Vec<Part>,
    /// The points of all parts, in the drawing's own coordinates and unit.
    pub points: Vec<[f64; 2]>,
}

impl Contents {
    /// Where a part lies: from point to point, the last being the first again when it is closed.
    /// A curve's points are about a millimetre off at most, those of a very large one more.
    pub fn points_of(&self, part: &Part) -> &[[f64; 2]] {
        &self.points[part.from..part.to]
    }
}

/// The parts of a block or of the drawing, while the file is read.
#[derive(Debug, Clone, Default)]
pub(crate) struct Parts {
    /// Whether they are kept at all.
    pub(crate) keep: bool,
    pub(crate) list: Vec<Part>,
    pub(crate) points: Vec<Point>,
}

impl Parts {
    pub(crate) fn add(&mut self, what: What, layer: usize, points: impl IntoIterator<Item = Point>, wide: f64, text: Option<Rc<str>>) {
        if self.keep {
            let from = self.points.len();
            self.points.extend(points);
            self.list.push(Part { layer, what, from, to: self.points.len(), wide, text });
        }
    }

    /// Whether there is no room for more. A block's parts are counted apart from what it draws, so
    /// that no block is cut short for them that the picture shows whole.
    pub(crate) fn are_full(&self) -> bool {
        self.points.len() + self.list.len() * (size_of::<Part>() / size_of::<Point>()) > MOST
    }

    /// Takes a block's parts, placed by `placing`, its insert having the style `insert`.
    pub(crate) fn take(&mut self, parts: &Parts, placing: Placing, insert: Style) {
        if !self.keep || self.are_full() {
            return;
        }
        for part in &parts.list {
            let points = parts.points[part.from..part.to].iter().map(|&point| placing.of(point));
            // As its shapes do: the first layer stands for the insert's.
            let layer = if part.layer == 0 { insert.layer } else { part.layer };
            self.add(part.what, layer, points, part.wide * placing.times(), part.text.clone());
        }
    }
}

/// How many strokes, fills and parts there were before an entity was drawn.
#[derive(Clone, Copy)]
pub(crate) struct Before {
    strokes: usize,
    fills: usize,
    parts: usize,
}

impl Before {
    pub(crate) fn of(shapes: &Shapes) -> Before {
        Before { strokes: shapes.strokes.len(), fills: shapes.fills.len(), parts: shapes.parts.list.len() }
    }
}

/// Keeps what `record` on `layer` is, by what was drawn of it since `before`.
pub(crate) fn keep(record: &Record, layer: usize, before: Before, tolerance: Tolerance, into: &mut Shapes) {
    let (strokes, fills) = (&into.strokes[before.strokes..], &into.fills[before.fills..]);
    if strokes.is_empty() && fills.is_empty() {
        return;
    }
    let drawn = strokes.last().map(|stroke| into.points[stroke.from..stroke.to].to_vec()).unwrap_or_default();
    let filled = || fills.iter().flat_map(|fill| &into.fill_points[fill.from..fill.to]);
    let (what, points, text) = match record.kind.as_str() {
        "LINE" => (What::Line, drawn, None),
        "ARC" => (What::Arc, drawn, None),
        // Its own points, so that what is round is as wide as it says.
        "CIRCLE" => {
            let (Some(centre), Some(radius)) = (record.point(10), record.number(40)) else { return };
            let plane = plane(record);
            (What::Circle, circle(centre, radius, tolerance).map(|point| plane.of(point)).collect(), None)
        }
        "ELLIPSE" | "SPLINE" => (What::Curve, drawn, None),
        "SOLID" | "TRACE" => {
            let corners: Vec<Point> = filled().copied().collect();
            let [a, b, c, d] = corners[..] else { return };
            (What::Fill, vec![a, b, d, c, a], None)
        }
        "3DFACE" => (What::Mesh, strokes.iter().flat_map(|stroke| into.points[stroke.from..stroke.to].iter().copied()).collect(), None),
        "TEXT" | "ATTRIB" | "MTEXT" => {
            let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
            for point in filled() {
                for axis in 0..2 {
                    low[axis] = low[axis].min(point[axis]);
                    high[axis] = high[axis].max(point[axis]);
                }
            }
            let says = crate::text::says(record).chars().take(MOST_CHARACTERS).collect::<String>();
            (What::Text, vec![[(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0]], Some(says.into()))
        }
        "LEADER" => (What::Leader, drawn, None),
        // One thing, whatever the block that shows it holds.
        "DIMENSION" | "ACAD_TABLE" | "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION" => {
            into.parts.points.truncate(into.parts.list.get(before.parts).map_or(into.parts.points.len(), |part| part.from));
            into.parts.list.truncate(before.parts);
            let at = record.point(10).unwrap_or_default();
            (if record.kind == "ACAD_TABLE" { What::Table } else { What::Dimension }, vec![at], None)
        }
        // Polylines and hatches are kept where they are drawn.
        _ => return,
    };
    into.parts.add(what, layer, points, 0.0, text);
}

/// Keeps a polyline: the line along its middle, and how wide it is.
pub(crate) fn keep_way(points: &[Point], wide: f64, style: Style, into: &mut Shapes) {
    into.parts.add(What::Polyline, style.layer, points.iter().copied(), wide, None);
}
