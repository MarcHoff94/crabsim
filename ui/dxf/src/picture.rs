//! What a drawing looks like, ready to draw.

use crate::colours::{on_dark, Rgb, BLACK_OR_WHITE};
use crate::parts::Parts;
use crate::shapes::{Colour, LineType, Placing, Point, Shapes, Style, Target};
use std::collections::BTreeMap;

/// A corner of a line or triangle: where it is, from [`Picture::origin`], and its colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corner {
    pub at: [f32; 2],
    pub colour: Rgb,
}

/// A rectangle around things, in the drawing's own unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl Bounds {
    const NOTHING: Bounds = Bounds { min: [f64::MAX; 2], max: [f64::MIN; 2] };

    fn include(&mut self, point: Point) {
        for (axis, at) in point.into_iter().enumerate() {
            self.min[axis] = self.min[axis].min(at);
            self.max[axis] = self.max[axis].max(at);
        }
    }

    fn holds(&self, point: Point) -> bool {
        (0..2).all(|axis| (self.min[axis]..=self.max[axis]).contains(&point[axis]))
    }

    pub fn size(&self) -> [f64; 2] {
        [self.max[0] - self.min[0], self.max[1] - self.min[1]]
    }

    fn some(self) -> Option<Bounds> {
        (self.min[0] <= self.max[0]).then_some(self)
    }
}

/// A layer that holds something to draw.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layer {
    pub name: String,
    pub colour: Rgb,
    /// Whether the drawing has it switched off or frozen.
    pub off: bool,
    /// Lines, each two corners.
    pub lines: Vec<Corner>,
    /// The corners of filled triangles.
    pub fills: Vec<Corner>,
    /// The triangles, three places in `fills` each.
    pub triangles: Vec<u32>,
}

/// A drawing as read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Picture {
    /// The unit the file names, as a layout file writes it, if crabsim knows it.
    pub unit: Option<&'static str>,
    /// What every corner is counted from, in the drawing's own unit, so that single precision is
    /// enough for one whose coordinates are far from zero.
    pub origin: [f64; 2],
    /// The rectangle around what is drawn, without what lies far off from the rest. `None` when
    /// nothing is drawn.
    pub bounds: Option<Bounds>,
    /// Whether something lies far off, outside `bounds`: a forgotten line at the zero of a site plan
    /// is common.
    pub far_off: bool,
    /// The layers with something to draw, in the file's order.
    pub layers: Vec<Layer>,
    /// What the file holds that crabsim can't draw, by its kind in words, with how many.
    pub not_drawn: BTreeMap<String, usize>,
    /// Whether there was more than can be drawn, and the rest was left out.
    pub too_much: bool,
    /// Whether the file broke off before its end.
    pub broke_off: bool,
}

impl Picture {
    /// How many lines are drawn, dashes counted one by one.
    pub fn lines(&self) -> usize {
        self.layers.iter().map(|layer| layer.lines.len() / 2).sum()
    }

    pub fn triangles(&self) -> usize {
        self.layers.iter().map(|layer| layer.triangles.len() / 3).sum()
    }
}

/// The most lines, and corners of fills, drawn of one drawing. At 28 bytes a corner that is about
/// 280 MB on the graphics card.
const MOST_LINES: usize = 3_000_000;
const MOST_FILL_CORNERS: usize = 4_000_000;

/// The most dashes one stroke is drawn in; beyond it they can't be told apart.
const MOST_DASHES: f64 = 5_000.0;

/// Coordinates beyond this are no drawing's.
const FARTHEST: f64 = 1e12;

/// A layer as the file describes it.
#[derive(Debug, Clone)]
pub(crate) struct LayerLook {
    pub(crate) name: String,
    pub(crate) colour: Rgb,
    pub(crate) off: bool,
    pub(crate) line_type: usize,
}

impl LayerLook {
    pub(crate) fn plain(name: &str) -> LayerLook {
        LayerLook { name: name.to_string(), colour: BLACK_OR_WHITE, off: false, line_type: 0 }
    }
}

/// What a layer's lines and fills come to while the file is read.
#[derive(Debug, Default)]
struct Drawn {
    lines: Vec<(Point, Point, Rgb)>,
    fills: Vec<(Point, Rgb)>,
    triangles: Vec<u32>,
}

/// The picture while the file is read.
pub(crate) struct Drawing {
    pub(crate) layers: Vec<LayerLook>,
    drawn: Vec<Drawn>,
    /// The dashes and gaps of each line type, gaps below 0. Those of a plain line are none.
    pub(crate) line_types: Vec<Vec<f64>>,
    pub(crate) dash_scale: f64,
    /// The shortest pattern of dashes that can be told from a line, in the drawing's unit.
    pub(crate) shortest_pattern: f64,
    line_count: usize,
    corner_count: usize,
    full: bool,
    pub(crate) parts: Parts,
}

impl Default for Drawing {
    fn default() -> Drawing {
        Drawing { layers: Vec::new(), drawn: Vec::new(), line_types: Vec::new(), dash_scale: 1.0, shortest_pattern: 0.0, line_count: 0, corner_count: 0, full: false, parts: Parts::default() }
    }
}

impl Drawing {
    fn line(&mut self, layer: usize, from: Point, to: Point, colour: Rgb) {
        if self.line_count >= MOST_LINES {
            self.full = true;
        } else if [from, to].iter().flatten().all(|at| at.abs() < FARTHEST) {
            self.line_count += 1;
            self.drawn[layer].lines.push((from, to, colour));
        }
    }

    /// Draws a stroke's points in dashes, which go on round its corners.
    fn dashed(&mut self, layer: usize, points: &[Point], dashes: &[f64], scale: f64, colour: Rgb) {
        let pattern: f64 = dashes.iter().map(|dash| dash.abs()).sum::<f64>() * scale;
        let (mut dash, mut left) = (0, 0.0);
        let length = |dash: usize| if dashes[dash] == 0.0 { pattern * 0.02 } else { dashes[dash].abs() * scale };
        left += length(0);
        for pair in points.windows(2) {
            let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
            let whole = (bx - ax).hypot(by - ay);
            let at = |along: f64| [ax + (bx - ax) * along / whole, ay + (by - ay) * along / whole];
            let mut along = 0.0;
            while along < whole && !self.full {
                let end = (along + left).min(whole);
                if dashes[dash] >= 0.0 {
                    self.line(layer, at(along), at(end), colour);
                }
                left -= end - along;
                along = end;
                if left <= pattern * 1e-9 {
                    dash = (dash + 1) % dashes.len();
                    left = length(dash);
                }
            }
        }
    }

    fn look(&self, style: Style) -> (Rgb, usize) {
        let layer = &self.layers[style.layer];
        let colour = match style.colour {
            Colour::ByLayer => layer.colour,
            Colour::OfLayer(layer) => self.layers[layer].colour,
            Colour::ByBlock => BLACK_OR_WHITE,
            Colour::Own(colour) => colour,
        };
        let line_type = match style.line_type {
            LineType::ByLayer => layer.line_type,
            LineType::OfLayer(layer) => self.layers[layer].line_type,
            LineType::ByBlock => 0,
            LineType::Own(line_type) => line_type,
        };
        (colour, line_type)
    }

    /// The picture of everything taken, with its corners counted from the middle of it.
    pub(crate) fn finish(self) -> Picture {
        let points = || self.drawn.iter().flat_map(|layer| layer.lines.iter().flat_map(|&(from, to, _)| [from, to]).chain(layer.fills.iter().map(|&(at, _)| at)));
        let count = 2 * self.line_count + self.corner_count;
        let bounds = main_part(points, count);
        let far_off = bounds.is_some_and(|bounds| points().any(|point| !bounds.holds(point)));
        let origin = bounds.map_or([0.0; 2], |bounds| std::array::from_fn(|axis| (bounds.min[axis] + bounds.max[axis]) / 2.0));
        let corner = |at: Point, colour: Rgb| Corner { at: [(at[0] - origin[0]) as f32, (at[1] - origin[1]) as f32], colour };
        let layers = self
            .layers
            .into_iter()
            .zip(self.drawn)
            .filter(|(_, drawn)| !drawn.lines.is_empty() || !drawn.triangles.is_empty())
            .map(|(look, drawn)| Layer {
                name: look.name,
                colour: on_dark(look.colour),
                off: look.off,
                lines: drawn.lines.into_iter().flat_map(|(from, to, colour)| [corner(from, colour), corner(to, colour)]).collect(),
                fills: drawn.fills.into_iter().map(|(at, colour)| corner(at, colour)).collect(),
                triangles: drawn.triangles,
            })
            .collect();
        Picture { origin, bounds, far_off, layers, too_much: self.full, ..Picture::default() }
    }

    /// Room for what the layers known by now draw.
    fn make_room(&mut self) {
        if self.drawn.len() < self.layers.len() {
            self.drawn.resize_with(self.layers.len(), Drawn::default);
        }
    }
}

/// The rectangle around `points`, of which there are `count`, unless a few lie so far from the
/// others that these would be a speck in it: then the one around the others.
fn main_part<I: Iterator<Item = Point>>(points: impl Fn() -> I, count: usize) -> Option<Bounds> {
    /// How many times larger than its main part a drawing must be for the rest to be left out.
    const A_SPECK: f64 = 20.0;
    let mut all = Bounds::NOTHING;
    points().for_each(|point| all.include(point));
    let all = all.some()?;
    // A sample tells where most of it is.
    let sample: Vec<Point> = points().step_by((count / 10_000).max(1)).collect();
    let near = Bounds {
        min: std::array::from_fn(|axis| spread(&sample, axis).0),
        max: std::array::from_fn(|axis| spread(&sample, axis).1),
    };
    let size = |bounds: Bounds| bounds.size()[0].max(bounds.size()[1]);
    if size(near) <= 0.0 || size(all) < size(near) * A_SPECK {
        return Some(all);
    }
    let mut main = Bounds::NOTHING;
    points().filter(|&point| near.holds(point)).for_each(|point| main.include(point));
    main.some()
}

/// Where nearly all of the sample lies along an axis, with as much room again on either side.
fn spread(sample: &[Point], axis: usize) -> (f64, f64) {
    let mut along: Vec<f64> = sample.iter().map(|point| point[axis]).collect();
    along.sort_by(f64::total_cmp);
    let (low, high) = (along[along.len() / 50], along[(along.len() - 1) - along.len() / 50]);
    (low - (high - low), high + (high - low))
}

impl Target for Drawing {
    fn take(&mut self, shapes: &Shapes, placing: Placing, insert: Style) {
        self.make_room();
        self.parts.take(&shapes.parts, placing, insert);
        let mut placed = Vec::new();
        for stroke in &shapes.strokes {
            if self.full {
                return;
            }
            let style = stroke.style.within(insert);
            let (colour, line_type) = self.look(style);
            placed.clear();
            placed.extend(shapes.points[stroke.from..stroke.to].iter().map(|&point| placing.of(point)));
            let dashes = std::mem::take(&mut self.line_types[line_type]);
            let scale = self.dash_scale * style.dash_scale;
            let pattern = dashes.iter().map(|dash| dash.abs()).sum::<f64>() * scale;
            let length: f64 = placed.windows(2).map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1])).sum();
            if pattern > self.shortest_pattern && length > pattern && length / pattern * (dashes.len() as f64) < MOST_DASHES {
                self.dashed(style.layer, &placed, &dashes, scale, colour);
            } else {
                for pair in placed.windows(2) {
                    self.line(style.layer, pair[0], pair[1], colour);
                }
            }
            self.line_types[line_type] = dashes;
        }
        for fill in &shapes.fills {
            let style = fill.style.within(insert);
            let points = &shapes.fill_points[fill.from..fill.to];
            if self.corner_count + points.len() > MOST_FILL_CORNERS {
                self.full = true;
                return;
            }
            let (colour, _) = self.look(style);
            let drawn = &mut self.drawn[style.layer];
            let first = drawn.fills.len() as u32;
            let before = drawn.fills.len();
            drawn.fills.extend(points.iter().map(|&point| (placing.of(point), colour)));
            if drawn.fills[before..].iter().any(|(at, _)| !at.iter().all(|at| at.abs() < FARTHEST)) {
                drawn.fills.truncate(before);
                continue;
            }
            drawn.triangles.extend(shapes.indices[fill.first_index..fill.last_index].iter().map(|index| first + index));
            self.corner_count += points.len();
        }
        self.full |= self.parts.are_full();
    }

    fn parts(&mut self) -> &mut Parts {
        &mut self.parts
    }

    fn is_full(&self) -> bool {
        self.full
    }
}
