//! A hatch: an area by its boundary paths, filled whole or with a pattern of lines, whose
//! definition stands in the entity itself.

use crate::curves::{arc, bulge_to, ellipse, full_turn, sweep, Spline, Tolerance};
use crate::parts::What;
use crate::shapes::{Placing, Point, Shapes, Style};
use crate::tags::Record;
use lyon_tessellation::math::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{BuffersBuilder, FillOptions, FillTessellator, FillVertex, VertexBuffers};

/// The most lines a hatch's pattern is drawn in: more would be a grey area at any zoom.
const MOST_LINES: f64 = 20_000.0;
/// The most dashes along one line of a pattern.
const MOST_DASHES: f64 = 2_000.0;

struct Family {
    angle: f64,
    base: Point,
    offset: Point,
    dashes: Vec<f64>,
}

/// Reads the pairs one after the other, since what a pair means depends on those before it.
struct Reading<'a> {
    record: &'a Record,
    at: usize,
}

impl Reading<'_> {
    /// The number of the next pair, if it has the code `code`.
    fn take(&mut self, code: i32) -> Option<f64> {
        (self.record.code(self.at) == code).then(|| {
            self.at += 1;
            self.record.number_at(self.at - 1)
        })
    }

    fn skip_to(&mut self, code: i32) -> Option<f64> {
        while self.at < self.record.len() {
            if let Some(number) = self.take(code) {
                return Some(number);
            }
            self.at += 1;
        }
        None
    }

    fn point(&mut self, code: i32) -> Option<Point> {
        Some([self.take(code)?, self.take(code + 10)?])
    }
}

/// Draws the hatch in `record`. False when it has no area that can be read.
pub(crate) fn draw(record: &Record, style: Style, placing: Placing, tolerance: Tolerance, into: &mut Shapes) -> bool {
    let mut reading = Reading { record, at: 0 };
    let whole = record.integer(70) == Some(1);
    let Some(loops) = reading.skip_to(91) else { return false };
    let (mut areas, mut outer) = (Vec::new(), Vec::new());
    for _ in 0..loops as usize {
        let Some(flags) = reading.skip_to(92) else { break };
        let flags = flags as i64;
        let Some(points) = (if flags & 2 != 0 { polyline(&mut reading, tolerance) } else { edges(&mut reading, tolerance) }) else { continue };
        if points.len() >= 3 {
            outer.push(flags & (1 | 16) != 0);
            areas.push(points);
        }
    }
    // Style 2 leaves no islands: only what is outermost bounds it.
    if reading.skip_to(75) == Some(2.0) && outer.contains(&true) {
        let mut outer = outer.into_iter();
        areas.retain(|_| outer.next().unwrap_or(true));
    }
    if areas.is_empty() {
        return false;
    }
    if into.parts.keep {
        for area in &areas {
            into.parts.add(What::Hatch, style.layer, area.iter().chain(area.first()).map(|&point| placing.of(point)), 0.0, None);
        }
    }
    if whole {
        areas.iter_mut().flatten().for_each(|point| *point = placing.of(*point));
        fill(&areas, style, into);
        return true;
    }
    let families = families(&mut reading);
    let from = into.points.len();
    let before = into.strokes.len();
    if families.is_empty() || !families.iter().all(|family| lines(family, &areas, style, into)) {
        // Too close together to be told apart, or not said: its edge at least.
        into.points.truncate(from);
        into.strokes.truncate(before);
        for area in &areas {
            into.stroke(style, area.iter().chain(area.first()).copied());
        }
    }
    into.points[from..].iter_mut().for_each(|point| *point = placing.of(*point));
    true
}

fn polyline(reading: &mut Reading, tolerance: Tolerance) -> Option<Vec<Point>> {
    reading.take(72)?;
    let closed = reading.take(73);
    let count = reading.take(93)? as usize;
    let (mut points, mut bulge) = (Vec::new(), 0.0);
    let mut first = 0.0;
    for index in 0..count {
        let to = reading.point(10)?;
        bulge_to(&mut points, to, bulge, tolerance);
        bulge = reading.take(42).unwrap_or_default();
        if index == 0 {
            first = bulge;
        }
    }
    // Its last arc leads back to its start. One of a single arc and no more was closed before.
    if closed != Some(0.0) && (bulge != 0.0 && count > 1 || first != 0.0 && count == 1) {
        let start = *points.first()?;
        bulge_to(&mut points, start, bulge, tolerance);
    }
    Some(points)
}

fn edges(reading: &mut Reading, tolerance: Tolerance) -> Option<Vec<Point>> {
    let count = reading.take(93)? as usize;
    let mut points = Vec::new();
    for _ in 0..count {
        match reading.take(72)? as i64 {
            1 => points.extend([reading.point(10)?, reading.point(11)?]),
            2 => {
                let centre = reading.point(10)?;
                let (radius, from, to) = (reading.take(40)?, reading.take(50)?, reading.take(51)?);
                let counter_clockwise = reading.take(73) != Some(0.0);
                let turn = sweep(from, to);
                // A clockwise arc's angles are counted clockwise too.
                let sign = if counter_clockwise { 1.0 } else { -1.0 };
                points.extend(arc(centre, radius, from.to_radians() * sign, turn * sign, tolerance));
            }
            3 => {
                let (centre, major) = (reading.point(10)?, reading.point(11)?);
                let (ratio, from, to) = (reading.take(40)?, reading.take(50)?.to_radians(), reading.take(51)?.to_radians());
                let sign = if reading.take(73) != Some(0.0) { 1.0 } else { -1.0 };
                let minor = [-major[1] * ratio, major[0] * ratio];
                points.extend(ellipse(centre, major, minor, from * sign, full_turn(from, to) * sign, tolerance));
            }
            4 => {
                let degree = reading.take(94)? as usize;
                let weighted = reading.take(73) == Some(1.0);
                reading.take(74);
                let (knots, controls) = (reading.take(95)? as usize, reading.take(96)? as usize);
                let mut spline = Spline { degree, knots: Vec::new(), control: Vec::new(), weights: Vec::new() };
                for _ in 0..knots {
                    spline.knots.push(reading.take(40)?);
                }
                for _ in 0..controls {
                    spline.control.push(reading.point(10)?);
                    // Some programs write the weight although it says that there are none.
                    if let Some(weight) = reading.take(42) && weighted {
                        spline.weights.push(weight);
                    }
                }
                points.extend(spline.points(tolerance).unwrap_or(spline.control));
                // The points it was fitted through, which not every version writes. The same code
                // counts the objects a path was made from, after the last edge.
                if reading.record.code(reading.at) == 97 && reading.record.code(reading.at + 1) == 11 {
                    let fits = reading.take(97)? as usize;
                    for _ in 0..fits {
                        reading.point(11)?;
                    }
                    reading.point(12);
                    reading.point(13);
                } else if reading.record.code(reading.at) == 97 && reading.record.code(reading.at + 1) == 72 {
                    reading.at += 1;
                }
            }
            _ => return None,
        }
    }
    Some(points)
}

fn families(reading: &mut Reading) -> Vec<Family> {
    let count = reading.skip_to(78).unwrap_or_default() as usize;
    let mut families = Vec::new();
    for _ in 0..count {
        let family = (|| {
            let angle = reading.take(53)?.to_radians();
            let base = [reading.take(43)?, reading.take(44)?];
            let offset = [reading.take(45)?, reading.take(46)?];
            let count = reading.take(79)? as usize;
            let mut dashes = Vec::new();
            for _ in 0..count {
                dashes.push(reading.take(49)?);
            }
            Some(Family { angle, base, offset, dashes })
        })();
        let Some(family) = family else { break };
        families.push(family);
    }
    families
}

/// Draws one family of parallel lines within `areas`. False when there would be too many.
fn lines(family: &Family, areas: &[Vec<Point>], style: Style, into: &mut Shapes) -> bool {
    let (sin, cos) = family.angle.sin_cos();
    // Along the lines and across them, from the family's base.
    let turned = |[x, y]: Point| {
        let (x, y) = (x - family.base[0], y - family.base[1]);
        [x * cos + y * sin, y * cos - x * sin]
    };
    let back = |[u, v]: Point| [family.base[0] + u * cos - v * sin, family.base[1] + u * sin + v * cos];
    let shift = family.offset[0] * cos + family.offset[1] * sin;
    let apart = family.offset[1] * cos - family.offset[0] * sin;
    if apart.abs() < 1e-12 {
        return false;
    }
    let mut crossings: Vec<(i64, f64)> = Vec::new();
    let areas: Vec<Vec<Point>> = areas.iter().map(|area| area.iter().map(|&point| turned(point)).collect()).collect();
    let across = areas.iter().flatten().map(|[_, v]| v / apart);
    let (low, high) = across.fold((f64::MAX, f64::MIN), |(low, high), v| (low.min(v), high.max(v)));
    if high - low > MOST_LINES {
        return false;
    }
    for area in &areas {
        for (index, &[au, av]) in area.iter().enumerate() {
            let [bu, bv] = area[(index + 1) % area.len()];
            let (a, b) = (av / apart, bv / apart);
            let (low, high) = (a.min(b), a.max(b));
            // Each line crosses an edge from its lower end up to but without its upper one, so
            // that a corner counts once.
            let mut line = low.ceil();
            while line < high {
                crossings.push((line as i64, au + (bu - au) * (line - a) / (b - a)));
                line += 1.0;
            }
        }
    }
    crossings.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let length: f64 = family.dashes.iter().map(|dash| dash.abs()).sum();
    for (line, pair) in crossings.chunk_by(|a, b| a.0 == b.0).flat_map(|line| line.as_chunks::<2>().0.iter().map(|pair| (line[0].0, pair))) {
        let (from, to) = (pair[0].1, pair[1].1);
        let v = line as f64 * apart;
        if length <= 0.0 || (to - from) / length * family.dashes.len() as f64 > MOST_DASHES {
            into.stroke(style, [back([from, v]), back([to, v])]);
            continue;
        }
        // Its dashes are counted from where its base came to lie.
        let start = line as f64 * shift;
        let mut at = start + ((from - start) / length).floor() * length;
        while at < to {
            for &dash in &family.dashes {
                // A dash of no length is a dot.
                let end = at + if dash == 0.0 { length * 0.02 } else { dash.abs() };
                if dash >= 0.0 && end > from && at < to {
                    into.stroke(style, [back([at.max(from), v]), back([end.min(to), v])]);
                }
                at += dash.abs();
            }
        }
    }
    true
}

/// Fills `areas`, an area within another being left out and one within that filled again.
pub(crate) fn fill(areas: &[Vec<Point>], style: Style, into: &mut Shapes) {
    let Some(&[x0, y0]) = areas.iter().flatten().next() else { return };
    // Around its own first corner and at a size of its own: triangles are worked out in single
    // precision.
    let size = areas.iter().flatten().fold(0.0f64, |size, [x, y]| size.max((x - x0).abs()).max((y - y0).abs()));
    if size <= 0.0 || !size.is_finite() {
        return;
    }
    let scale = 1000.0 / size;
    let mut path = Path::builder();
    for area in areas {
        let mut corners = area.iter().map(|[x, y]| point(((x - x0) * scale) as f32, ((y - y0) * scale) as f32));
        let Some(first) = corners.next() else { continue };
        path.begin(first);
        corners.for_each(|corner| {
            path.line_to(corner);
        });
        path.end(true);
    }
    let mut buffers: VertexBuffers<Point, u32> = VertexBuffers::new();
    let made = FillTessellator::new().tessellate_path(
        &path.build(),
        &FillOptions::even_odd(),
        &mut BuffersBuilder::new(&mut buffers, |vertex: FillVertex| {
            let at = vertex.position();
            [x0 + f64::from(at.x) / scale, y0 + f64::from(at.y) / scale]
        }),
    );
    if made.is_ok() {
        into.fill(style, buffers.vertices, buffers.indices);
    }
}
