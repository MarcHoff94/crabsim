//! What a drawing's entities come to: strokes and filled triangles, each still with the layer,
//! colour and line type it asks for, since inside a block those can be the block's to say. A
//! block's shapes are worked out once and put wherever it is inserted.

use crate::colours::Rgb;
use crate::parts::Parts;

pub(crate) type Point = [f64; 2];

/// A move, turn and stretch in the plane: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Placing {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
    pub(crate) e: f64,
    pub(crate) f: f64,
}

impl Placing {
    pub(crate) const AS_IT_IS: Placing = Placing { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    /// How many times longer things become, both ways taken together.
    pub(crate) fn times(self) -> f64 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    pub(crate) fn of(self, [x, y]: Point) -> Point {
        [self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f]
    }

    /// First `inner`, then this one.
    pub(crate) fn after(self, inner: Placing) -> Placing {
        let [a, b] = [self.a * inner.a + self.c * inner.b, self.b * inner.a + self.d * inner.b];
        let [c, d] = [self.a * inner.c + self.c * inner.d, self.b * inner.c + self.d * inner.d];
        let [e, f] = self.of([inner.e, inner.f]);
        Placing { a, b, c, d, e, f }
    }

    /// Turned by `radians`, stretched before by `x` and `y`, its zero coming to lie at `at`.
    pub(crate) fn at(at: Point, radians: f64, [x, y]: [f64; 2]) -> Placing {
        let (sin, cos) = radians.sin_cos();
        Placing { a: cos * x, b: sin * x, c: -sin * y, d: cos * y, e: at[0], f: at[1] }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Colour {
    /// The layer's.
    ByLayer,
    /// That of the insert the block stands in.
    ByBlock,
    /// That of a layer which needn't be the entity's own: its insert's.
    OfLayer(usize),
    Own(Rgb),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LineType {
    ByLayer,
    ByBlock,
    OfLayer(usize),
    /// By its place among the file's line types.
    Own(usize),
}

/// How an entity asks to be drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Style {
    /// By its place among the layers. The first is `0`, which in a block stands for the insert's.
    pub(crate) layer: usize,
    pub(crate) colour: Colour,
    pub(crate) line_type: LineType,
    /// How much longer than the line type says its dashes are.
    pub(crate) dash_scale: f64,
}

impl Style {
    /// This style of something in a block, where the block's insert has the style `insert`.
    pub(crate) fn within(self, insert: Style) -> Style {
        Style {
            layer: if self.layer == 0 { insert.layer } else { self.layer },
            colour: match (self.colour, insert.colour) {
                (Colour::ByBlock, Colour::ByLayer) | (Colour::OfLayer(0), _) => Colour::OfLayer(insert.layer),
                (Colour::ByBlock, colour) => colour,
                (colour, _) => colour,
            },
            line_type: match (self.line_type, insert.line_type) {
                (LineType::ByBlock, LineType::ByLayer) | (LineType::OfLayer(0), _) => LineType::OfLayer(insert.layer),
                (LineType::ByBlock, line_type) => line_type,
                (line_type, _) => line_type,
            },
            dash_scale: self.dash_scale,
        }
    }
}

/// A run of lines from point to point.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stroke {
    pub(crate) style: Style,
    pub(crate) from: usize,
    pub(crate) to: usize,
}

/// Filled triangles.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fill {
    pub(crate) style: Style,
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) first_index: usize,
    pub(crate) last_index: usize,
}

/// Strokes and fills, their points kept together.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shapes {
    pub(crate) strokes: Vec<Stroke>,
    pub(crate) points: Vec<Point>,
    pub(crate) fills: Vec<Fill>,
    pub(crate) fill_points: Vec<Point>,
    /// The triangles' corners, each counted from its fill's first point.
    pub(crate) indices: Vec<u32>,
    /// What they are, for who asked for it.
    pub(crate) parts: Parts,
}

impl Shapes {
    pub(crate) fn is_empty(&self) -> bool {
        self.strokes.is_empty() && self.fills.is_empty() && self.parts.list.is_empty()
    }

    pub(crate) fn size(&self) -> usize {
        self.points.len() + self.fill_points.len() + self.indices.len()
    }

    pub(crate) fn stroke(&mut self, style: Style, points: impl IntoIterator<Item = Point>) {
        let from = self.points.len();
        self.points.extend(points);
        self.strokes.push(Stroke { style, from, to: self.points.len() });
    }

    pub(crate) fn fill(&mut self, style: Style, points: impl IntoIterator<Item = Point>, indices: impl IntoIterator<Item = u32>) {
        let (from, first_index) = (self.fill_points.len(), self.indices.len());
        self.fill_points.extend(points);
        self.indices.extend(indices);
        self.fills.push(Fill { style, from, to: self.fill_points.len(), first_index, last_index: self.indices.len() });
    }

    /// Moves every point by `placing`.
    pub(crate) fn place(&mut self, placing: Placing) {
        self.points.iter_mut().chain(&mut self.fill_points).chain(&mut self.parts.points).for_each(|point| *point = placing.of(*point));
    }
}

/// Where shapes go: into a block's, or into the picture.
pub(crate) trait Target {
    /// Takes `shapes`, placed by `placing`, as part of something drawn in the style `insert`.
    fn take(&mut self, shapes: &Shapes, placing: Placing, insert: Style);

    /// The parts kept.
    fn parts(&mut self) -> &mut Parts;

    /// Whether it takes no more.
    fn is_full(&self) -> bool;
}

/// The most points a block's shapes have: blocks in blocks in blocks can come to any number.
const FULL_BLOCK: usize = 4_000_000;

impl Target for Shapes {
    fn take(&mut self, shapes: &Shapes, placing: Placing, insert: Style) {
        for stroke in &shapes.strokes {
            self.stroke(stroke.style.within(insert), shapes.points[stroke.from..stroke.to].iter().map(|&point| placing.of(point)));
        }
        for fill in &shapes.fills {
            let points = shapes.fill_points[fill.from..fill.to].iter().map(|&point| placing.of(point));
            self.fill(fill.style.within(insert), points, shapes.indices[fill.first_index..fill.last_index].iter().copied());
        }
        self.parts.take(&shapes.parts, placing, insert);
    }

    fn parts(&mut self) -> &mut Parts {
        &mut self.parts
    }

    fn is_full(&self) -> bool {
        self.size() > FULL_BLOCK || self.parts.are_full()
    }
}
