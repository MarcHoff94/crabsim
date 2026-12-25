//! The file's sections in one pass: the header, the tables of layers, line types and text styles,
//! the blocks, kept as they are written until something inserts them, and the entities, drawn as
//! they are read.

use crate::colours::{of_index, of_number, on_dark};
use crate::curves::{arc, band, bulge_to, ellipse, full_turn, sweep, through, Spline, Tolerance};
use crate::parts::{self, Before, Contents, LayerName, Parts, What};
use crate::picture::{Drawing, LayerLook, Picture};
use crate::shapes::{Colour, LineType, Placing, Point, Shapes, Style, Target};
use crate::tags::{Encoding, Record, Records, Unread};
use crate::text::{self, Letters, TextStyle};
use crate::{hatch, Reading, METRES};
use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;
use std::rc::Rc;
use std::sync::atomic::Ordering;

/// How far a curve may be off, in metres: half a pixel at the closest the canvas goes.
const SMOOTH: f64 = 0.001;

/// How many blocks may stand in one another.
const DEEPEST: usize = 32;

/// The most memory blocks take as they are written, in pairs.
const MOST_BLOCK_PAIRS: usize = 40_000_000;

/// The most points all blocks worked out have together before no more are.
const MOST_BLOCK_POINTS: usize = 8_000_000;

/// A block as far as it is known.
enum Block {
    /// As the file writes it, not inserted by anything yet.
    Written { base: Point, entities: Vec<Record> },
    /// Being worked out: one that inserts itself is left out.
    UnderWay,
    Shapes(Rc<Shapes>),
    /// Another file's drawing, which isn't in this one.
    Elsewhere,
}

/// A polyline whose corners follow it, each a record of its own.
struct OpenPolyline {
    start: Record,
    corners: Vec<Record>,
}

/// What the file says beside its entities, and what is counted while they are read.
struct Known {
    layers: HashMap<String, usize>,
    /// Layers the entities name, in the order found, with those the table describes.
    looks: Vec<LayerLook>,
    line_types: HashMap<String, usize>,
    dashes: Vec<Vec<f64>>,
    text_styles: HashMap<String, TextStyle>,
    blocks: HashMap<String, Block>,
    letters: Letters,
    tolerance: Tolerance,
    not_drawn: BTreeMap<String, usize>,
    depth: usize,
    /// How many points the blocks worked out so far have.
    block_points: usize,
    /// Whether blocks were left out for being too large.
    too_much: bool,
    /// Whether to keep what the layers hold beside what is drawn.
    keep: bool,
}

const INSERTED_AS_IT_IS: Style = Style { layer: 0, colour: Colour::ByBlock, line_type: LineType::ByBlock, dash_scale: 1.0 };

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

pub(crate) fn read(from: impl BufRead, reading: Reading, keep: bool) -> Result<Contents, String> {
    let why = |unread| match unread {
        Unread::Io(error) => format!("it can't be read: {error}"),
        Unread::NotDxf(why) => format!("it isn't a DXF crabsim can read: {why}"),
    };
    let mut records = Records::new(from).map_err(why)?;
    let mut known = Known {
        layers: HashMap::from([("0".to_string(), 0)]),
        looks: vec![LayerLook::plain("0")],
        line_types: HashMap::new(),
        dashes: vec![Vec::new()],
        text_styles: HashMap::new(),
        blocks: HashMap::new(),
        letters: Letters::new(),
        tolerance: Tolerance(1.0),
        not_drawn: BTreeMap::new(),
        depth: 0,
        block_points: 0,
        too_much: false,
        keep,
    };
    let mut drawing = Drawing::default();
    drawing.parts.keep = keep;
    let mut record = Record::default();
    let (mut section, mut unit, mut sections) = (String::new(), None, 0);
    let mut block: Option<(String, Block)> = None;
    let mut block_pairs = 0;
    let mut open: Option<OpenPolyline> = None;
    let mut count = 0u32;
    loop {
        match records.next(&mut record) {
            Ok(true) => {}
            Ok(false) => break,
            // What was read until then still shows, when it is the file that is broken.
            Err(Unread::NotDxf(_)) if section == "ENTITIES" => {
                records.broke_off = true;
                break;
            }
            Err(error) => return Err(why(error)),
        }
        count = count.wrapping_add(1);
        if count.is_multiple_of(1024) && reading.cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err("reading it was stopped".to_string());
        }
        match record.kind.as_str() {
            "SECTION" => {
                section = record.text(2).unwrap_or_default().trim().to_uppercase();
                sections += 1;
                if section == "HEADER" {
                    let header = Header::of(&record);
                    record.encoding = header.encoding;
                    drawing.dash_scale = header.dash_scale;
                    unit = METRES.iter().find(|(number, ..)| *number == header.unit).map(|(_, name, metres)| (*name, *metres));
                }
                let metres = reading.metres.filter(|metres| *metres > 0.0).or(unit.map(|(_, metres)| metres));
                // With no unit known, a millimetre is as good a guess as any.
                known.tolerance = Tolerance(SMOOTH / metres.unwrap_or(0.001));
                drawing.shortest_pattern = known.tolerance.0 * 4.0;
                continue;
            }
            "ENDSEC" => {
                if let Some(polyline) = open.take() {
                    known.draw_open(polyline, &mut drawing);
                }
                section.clear();
                continue;
            }
            _ => {}
        }
        match section.as_str() {
            "TABLES" => known.table_entry(&record),
            "BLOCKS" => match record.kind.as_str() {
                "BLOCK" => {
                    let elsewhere = record.integer(70).unwrap_or_default() & 4 != 0;
                    let written = Block::Written { base: record.point(10).unwrap_or_default(), entities: Vec::new() };
                    block = Some((key(&record.text(2).unwrap_or_default()), if elsewhere { Block::Elsewhere } else { written }));
                }
                "ENDBLK" => known.blocks.extend(block.take()),
                _ => {
                    if let Some((_, Block::Written { entities, .. })) = &mut block {
                        block_pairs += record.len();
                        if block_pairs > MOST_BLOCK_PAIRS {
                            return Err("its blocks are larger than crabsim can keep".to_string());
                        }
                        entities.push(record.clone());
                    }
                }
            },
            "ENTITIES" => {
                known.entity(&record, &mut open, &mut drawing);
                if drawing.is_full() {
                    break;
                }
            }
            _ => {}
        }
    }
    if sections == 0 {
        return Err("it isn't a DXF crabsim can read: it has no sections".to_string());
    }
    let broke_off = records.broke_off && !drawing.is_full();
    if let Some(polyline) = open.take() {
        known.draw_open(polyline, &mut drawing);
    }
    let parts = std::mem::take(&mut drawing.parts);
    let picture = drawing.finish();
    let picture = Picture { unit: unit.map(|(name, _)| name), not_drawn: known.not_drawn, broke_off, too_much: picture.too_much || known.too_much, ..picture };
    let layers = known.looks.into_iter().map(|look| LayerName { name: look.name, off: look.off }).collect();
    Ok(Contents { picture, layers, parts: parts.list, points: parts.points })
}

/// What of the header matters: each variable is a pair naming it with its value after it.
struct Header {
    unit: i64,
    dash_scale: f64,
    encoding: Encoding,
}

impl Header {
    fn of(record: &Record) -> Header {
        let mut header = Header { unit: 0, dash_scale: 1.0, encoding: Encoding::default() };
        for at in (0..record.len()).filter(|&at| record.code(at) == 9) {
            match record.text_at(at).trim() {
                "$INSUNITS" => header.unit = record.number_at(at + 1) as i64,
                "$LTSCALE" => header.dash_scale = Some(record.number_at(at + 1)).filter(|scale| *scale > 0.0).unwrap_or(1.0),
                "$DWGCODEPAGE" => header.encoding = Encoding::named(record.text_at(at + 1).trim()),
                _ => {}
            }
        }
        header
    }
}

/// The plane an entity lies in, seen from above: CAD programs keep a flat entity's points in its
/// own plane, whose direction it names. Mirrored blocks and arcs come upside down this way.
pub(crate) fn plane(record: &Record) -> Placing {
    let normal: [f64; 3] = [record.number(210).unwrap_or(0.0), record.number(220).unwrap_or(0.0), record.number(230).unwrap_or(1.0)];
    let length = normal.iter().map(|n| n * n).sum::<f64>().sqrt();
    if length < 1e-9 {
        return Placing::AS_IT_IS;
    }
    let [nx, ny, nz] = normal.map(|n| n / length);
    if nx == 0.0 && ny == 0.0 && nz > 0.0 {
        return Placing::AS_IT_IS;
    }
    // AutoCAD's way of choosing the plane's x axis from its direction alone.
    let x = if nx.abs() < 1.0 / 64.0 && ny.abs() < 1.0 / 64.0 { [nz, 0.0, -nx] } else { [-ny, nx, 0.0] };
    let long = x.iter().map(|x| x * x).sum::<f64>().sqrt();
    let [ax, ay, az] = x.map(|x| x / long);
    let y = [ny * az - nz * ay, nz * ax - nx * az];
    let high = record.number(38).or(record.number(30)).unwrap_or_default();
    Placing { a: ax, b: ay, c: y[0], d: y[1], e: nx * high, f: ny * high }
}

impl Known {
    fn layer(&mut self, name: &str) -> usize {
        if let Some(&layer) = self.layers.get(name) {
            return layer;
        }
        let known = key(name);
        if let Some(&layer) = self.layers.get(&known) {
            return layer;
        }
        self.looks.push(LayerLook::plain(name.trim()));
        self.layers.insert(known, self.looks.len() - 1);
        self.looks.len() - 1
    }

    fn line_type(&mut self, name: &str) -> LineType {
        match key(name).as_str() {
            "" | "bylayer" => LineType::ByLayer,
            "byblock" => LineType::ByBlock,
            // One that isn't in the table, such as `CONTINUOUS`, is a plain line.
            name => LineType::Own(self.line_types.get(name).copied().unwrap_or(0)),
        }
    }

    fn table_entry(&mut self, record: &Record) {
        let name = record.text(2).unwrap_or_default();
        match record.kind.as_str() {
            "LAYER" => {
                let layer = self.layer(&name);
                let index = record.integer(62).unwrap_or(7);
                let line_type = match self.line_type(&record.text(6).unwrap_or_default()) {
                    LineType::Own(line_type) => line_type,
                    _ => 0,
                };
                self.looks[layer] = LayerLook {
                    name: name.trim().to_string(),
                    colour: on_dark(record.integer(420).map_or_else(|| of_index(index.abs()), of_number)),
                    // Switched off by a colour below 0, frozen by a flag.
                    off: index < 0 || record.integer(70).unwrap_or_default() & 1 != 0,
                    line_type,
                };
            }
            "LTYPE" => {
                let dashes: Vec<f64> = record.numbers(49).collect();
                self.dashes.push(if dashes.iter().any(|dash| *dash < 0.0) { dashes } else { Vec::new() });
                self.line_types.insert(key(&name), self.dashes.len() - 1);
            }
            "STYLE" => {
                let width = record.number(41).filter(|width| *width > 0.0).unwrap_or(1.0);
                self.text_styles.insert(key(&name), TextStyle { width });
            }
            _ => {}
        }
    }

    /// How `record` asks to be drawn.
    fn style(&mut self, record: &Record) -> Style {
        let (mut layer, mut colour, mut line_type, mut dash_scale) = (None, None, LineType::ByLayer, 1.0);
        let mut own = None;
        for at in 0..record.len() {
            match record.code(at) {
                8 if layer.is_none() => layer = Some(self.layer(&record.text_at(at))),
                6 => line_type = self.line_type(&record.text_at(at)),
                48 => dash_scale = Some(record.number_at(at)).filter(|scale| *scale > 0.0).unwrap_or(1.0),
                62 if colour.is_none() => colour = Some(record.number_at(at) as i64),
                420 if own.is_none() => own = Some(record.number_at(at) as i64),
                // What follows is the entity's own, whose codes may mean something else, once its
                // common part is over.
                100 if layer.is_some() && !record.text_at(at).trim().eq_ignore_ascii_case("AcDbEntity") => break,
                _ => {}
            }
        }
        let colour = match (own, colour) {
            (Some(own), _) => Colour::Own(on_dark(of_number(own))),
            (None, None | Some(256..)) => Colour::ByLayer,
            (None, Some(0)) => Colour::ByBlock,
            (None, Some(index)) => Colour::Own(on_dark(of_index(index.abs()))),
        };
        Style { layer: layer.unwrap_or(0), colour, line_type, dash_scale }
    }

    /// Nothing drawn yet.
    fn shapes(&self) -> Shapes {
        Shapes { parts: Parts { keep: self.keep, ..Parts::default() }, ..Shapes::default() }
    }

    fn cant_draw(&mut self, what: &str) {
        // A file can name its kinds as it likes.
        if self.not_drawn.len() < 100 || self.not_drawn.contains_key(what) {
            *self.not_drawn.entry(what.to_string()).or_default() += 1;
        }
    }

    /// Gives the drawing what it needs of the tables for what is drawn next.
    fn hand_over(&self, target: &mut Drawing) {
        for look in &self.looks[target.layers.len()..] {
            target.layers.push(look.clone());
        }
        if target.line_types.len() < self.dashes.len() {
            target.line_types.clone_from(&self.dashes);
        }
    }

    fn draw_open(&mut self, polyline: OpenPolyline, drawing: &mut Drawing) {
        let mut shapes = self.shapes();
        self.polyline(&polyline, &mut shapes);
        self.hand_over(drawing);
        drawing.take(&shapes, Placing::AS_IT_IS, INSERTED_AS_IT_IS);
    }

    /// Draws an entity of the model space. `open` is the polyline whose corners are being read.
    fn entity(&mut self, record: &Record, open: &mut Option<OpenPolyline>, drawing: &mut Drawing) {
        if let Some(polyline) = open {
            if record.kind == "VERTEX" {
                polyline.corners.push(record.clone());
                return;
            }
            if let Some(polyline) = open.take() {
                self.draw_open(polyline, drawing);
            }
        }
        // What is on a sheet of paper isn't in the hall.
        if record.integer(67) == Some(1) || record.integer(60) == Some(1) {
            return;
        }
        match record.kind.as_str() {
            "POLYLINE" => *open = Some(OpenPolyline { start: record.clone(), corners: Vec::new() }),
            "INSERT" => {
                let style = self.style(record);
                // Worked out first: what is in it can name layers no table has.
                if let Some(name) = record.text(2)
                    && matches!(self.blocks.get(&key(&name)), Some(Block::Written { .. }))
                {
                    self.block(&name);
                }
                self.hand_over(drawing);
                self.insert(record, style, drawing);
            }
            _ => {
                let mut shapes = self.shapes();
                self.simple(record, &mut shapes);
                if !shapes.is_empty() {
                    self.hand_over(drawing);
                    drawing.take(&shapes, Placing::AS_IT_IS, INSERTED_AS_IT_IS);
                }
            }
        }
    }

    /// The shapes of the block `name`, worked out the first time. `None` when there is nothing to
    /// draw of it.
    fn block(&mut self, name: &str) -> Option<Rc<Shapes>> {
        let name = key(name);
        match self.blocks.get_mut(&name) {
            Some(Block::Shapes(shapes)) => return Some(shapes.clone()).filter(|shapes| !shapes.is_empty()),
            Some(Block::Elsewhere) => {
                self.cant_draw("drawing in another file (an external reference)");
                return None;
            }
            None | Some(Block::UnderWay) => return None,
            Some(Block::Written { .. }) if self.depth >= DEEPEST => return None,
            Some(Block::Written { .. }) if self.block_points > MOST_BLOCK_POINTS => {
                self.too_much = true;
                return None;
            }
            Some(Block::Written { .. }) => {}
        }
        let Some(Block::Written { base, entities }) = self.blocks.insert(name.clone(), Block::UnderWay) else { return None };
        self.depth += 1;
        let mut shapes = self.shapes();
        let mut open: Option<OpenPolyline> = None;
        for record in entities {
            if let Some(polyline) = &mut open {
                if record.kind == "VERTEX" {
                    polyline.corners.push(record);
                    continue;
                }
                if let Some(polyline) = open.take() {
                    self.polyline(&polyline, &mut shapes);
                }
            }
            if record.integer(60) == Some(1) || shapes.is_full() {
                continue;
            }
            match record.kind.as_str() {
                "POLYLINE" => open = Some(OpenPolyline { start: record, corners: Vec::new() }),
                "INSERT" => {
                    let style = self.style(&record);
                    self.insert(&record, style, &mut shapes);
                }
                _ => self.simple(&record, &mut shapes),
            }
        }
        if let Some(polyline) = open.take() {
            self.polyline(&polyline, &mut shapes);
        }
        self.depth -= 1;
        self.block_points += shapes.size();
        self.too_much |= shapes.is_full();
        shapes.place(Placing { e: -base[0], f: -base[1], ..Placing::AS_IT_IS });
        let shapes = Rc::new(shapes);
        self.blocks.insert(name, Block::Shapes(shapes.clone()));
        Some(shapes).filter(|shapes| !shapes.is_empty())
    }

    fn insert(&mut self, record: &Record, style: Style, target: &mut dyn Target) {
        let Some(shapes) = record.text(2).and_then(|name| self.block(&name)) else { return };
        // Blocks in one another were all begun before the innermost was worked out, so what they
        // come to is looked at again here.
        if self.depth > 0 && self.block_points > 2 * MOST_BLOCK_POINTS {
            self.too_much = true;
            return;
        }
        let Some(at) = record.point(10) else { return };
        let stretch = |code| record.number(code).filter(|scale| *scale != 0.0).unwrap_or(1.0);
        let turn = record.number(50).unwrap_or_default().to_radians();
        let own = Placing::at(at, turn, [stretch(41), stretch(42)]);
        let grid = Placing::at([0.0, 0.0], turn, [1.0, 1.0]);
        let times = |code| record.integer(code).unwrap_or(1).clamp(1, 10_000);
        let (columns, rows) = (times(70), times(71));
        let (across, up) = (record.number(44).unwrap_or_default(), record.number(45).unwrap_or_default());
        let plane = plane(record);
        let name: Option<Rc<str>> = if self.keep { record.text(2).map(|name| name.trim().into()) } else { None };
        for row in 0..rows {
            for column in 0..columns {
                if target.is_full() {
                    return;
                }
                let [x, y] = grid.of([column as f64 * across, row as f64 * up]);
                let placing = plane.after(Placing { e: own.e + x, f: own.f + y, ..own });
                target.take(&shapes, placing, style);
                target.parts().add(What::Block, style.layer, [placing.of([0.0; 2])], 0.0, name.clone());
            }
        }
    }

    /// Draws an entity that is one record and no block, and keeps what it is for who asked.
    fn simple(&mut self, record: &Record, into: &mut Shapes) {
        let before = Before::of(into);
        self.draw(record, into);
        if self.keep {
            let layer = self.style(record).layer;
            parts::keep(record, layer, before, self.tolerance, into);
        }
    }

    fn draw(&mut self, record: &Record, into: &mut Shapes) {
        let tolerance = self.tolerance;
        match record.kind.as_str() {
            "LINE" => {
                if let (Some(from), Some(to)) = (record.point(10), record.point(11)) {
                    let style = self.style(record);
                    into.stroke(style, [from, to]);
                }
            }
            "LWPOLYLINE" => {
                let style = self.style(record);
                let mut corners: Vec<Corner> = Vec::new();
                let width = record.number(43).unwrap_or_default();
                for at in 0..record.len() {
                    let number = record.number_at(at);
                    match (record.code(at), corners.last_mut()) {
                        (10, _) => corners.push(Corner { at: [number, 0.0], bulge: 0.0, widths: [width; 2] }),
                        (20, Some(corner)) => corner.at[1] = number,
                        (40, Some(corner)) => corner.widths[0] = number,
                        (41, Some(corner)) => corner.widths[1] = number,
                        (42, Some(corner)) => corner.bulge = number,
                        _ => {}
                    }
                }
                let closed = record.integer(70).unwrap_or_default() & 1 != 0;
                way(&corners, closed, style, plane(record), tolerance, into);
            }
            "CIRCLE" | "ARC" => {
                let (Some(centre), Some(radius)) = (record.point(10), record.number(40)) else { return };
                let (from, turn) = match record.kind.as_str() {
                    "CIRCLE" => (0.0, std::f64::consts::TAU),
                    _ => {
                        let (from, to) = (record.number(50).unwrap_or_default(), record.number(51).unwrap_or(360.0));
                        (from.to_radians(), sweep(from, to))
                    }
                };
                let (style, plane) = (self.style(record), plane(record));
                into.stroke(style, arc(centre, radius, from, turn, tolerance).map(|point| plane.of(point)));
            }
            "ELLIPSE" => {
                let (Some(centre), Some([x, y]), Some(ratio)) = (record.point(10), record.point(11), record.number(40)) else { return };
                let (from, to) = (record.number(41).unwrap_or_default(), record.number(42).unwrap_or(std::f64::consts::TAU));
                let up = if record.number(230).unwrap_or(1.0) < 0.0 { -1.0 } else { 1.0 };
                let style = self.style(record);
                into.stroke(style, ellipse(centre, [x, y], [-y * ratio * up, x * ratio * up], from, full_turn(from, to), tolerance));
            }
            "SPLINE" => {
                let spline = Spline {
                    degree: record.integer(71).unwrap_or(3).clamp(0, 100) as usize,
                    knots: record.numbers(40).collect(),
                    control: record.points(10),
                    weights: record.numbers(41).collect(),
                };
                let closed = record.integer(70).unwrap_or_default() & 1 != 0;
                let points = spline.points(tolerance).unwrap_or_else(|| {
                    let fitted = record.points(11);
                    if fitted.len() > 1 { through(&fitted, closed) } else { spline.control }
                });
                let style = self.style(record);
                into.stroke(style, points);
            }
            "SOLID" | "TRACE" => {
                let corners = [10, 11, 12, 13].map(|code| record.point(code));
                let [Some(a), Some(b), Some(c), d] = corners else { return };
                let (style, plane) = (self.style(record), plane(record));
                // Its last two corners come the other way round.
                into.fill(style, [a, b, c, d.unwrap_or(c)].map(|point| plane.of(point)), [0, 1, 2, 1, 3, 2]);
            }
            "3DFACE" => {
                let corners = [10, 11, 12, 13].map(|code| record.point(code));
                let [Some(a), Some(b), Some(c), d] = corners else { return };
                let hidden = record.integer(70).unwrap_or_default();
                let style = self.style(record);
                let round = [a, b, c, d.unwrap_or(c)];
                for edge in (0..4).filter(|edge| hidden & (1 << edge) == 0) {
                    let (from, to) = (round[edge], round[(edge + 1) % 4]);
                    if from != to {
                        into.stroke(style, [from, to]);
                    }
                }
            }
            "HATCH" => {
                let (style, plane) = (self.style(record), plane(record));
                if !hatch::draw(record, style, plane, tolerance, into) {
                    self.cant_draw("hatch without a readable edge");
                }
            }
            // An attribute's value stands beside its insert, where it isn't said to be invisible.
            "TEXT" | "ATTRIB" => {
                if record.kind == "ATTRIB" && record.integer(70).unwrap_or_default() & 1 != 0 {
                    return;
                }
                let (style, text_style) = (self.style(record), self.text_style(record));
                text::line(record, text_style, style, plane(record), &mut self.letters, into);
            }
            "MTEXT" => {
                let (style, text_style) = (self.style(record), self.text_style(record));
                let flipped = if record.number(230).unwrap_or(1.0) < 0.0 { plane(record) } else { Placing::AS_IT_IS };
                text::paragraph(record, text_style, style, flipped, &mut self.letters, into);
            }
            // Their looks are kept in a block of their own.
            "DIMENSION" | "ACAD_TABLE" | "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION" => {
                let shapes = record.text(2).and_then(|name| self.block(&name));
                let Some(shapes) = shapes else {
                    self.cant_draw(if record.kind == "ACAD_TABLE" { "table without its picture" } else { "dimension without its picture" });
                    return;
                };
                let style = self.style(record);
                // A dimension's block is in place already, a table's is put where it stands.
                let at = if record.kind == "ACAD_TABLE" { record.point(10).unwrap_or_default() } else { [0.0; 2] };
                into.take(&shapes, Placing { e: at[0], f: at[1], ..Placing::AS_IT_IS }, style);
            }
            "LEADER" => {
                let style = self.style(record);
                into.stroke(style, record.points(10));
            }
            // Nothing to see: a window of a sheet of paper, an attribute's name, and what ends a
            // list of attributes or corners.
            "VIEWPORT" | "ATTDEF" | "SEQEND" | "VERTEX" => {}
            // Where a dimension was measured from: helpers, which no print shows either.
            "POINT" if record.text(8).is_some_and(|layer| layer.trim().eq_ignore_ascii_case("Defpoints")) => {}
            kind => {
                let words = in_words(kind);
                self.cant_draw(&words);
            }
        }
    }

    fn text_style(&self, record: &Record) -> TextStyle {
        record.text(7).and_then(|name| self.text_styles.get(&key(&name)).copied()).unwrap_or_default()
    }

    /// Draws a polyline of the older kind, or a mesh, which is written as one.
    fn polyline(&mut self, polyline: &OpenPolyline, into: &mut Shapes) {
        let start = &polyline.start;
        let flags = start.integer(70).unwrap_or_default();
        let style = self.style(start);
        let of = |corner: &Record| corner.integer(70).unwrap_or_default();
        if flags & (64 | 16) != 0 {
            into.parts.add(What::Mesh, style.layer, polyline.corners.iter().filter_map(|corner| corner.point(10)), 0.0, None);
        }
        if flags & 64 != 0 {
            // Faces by the numbers of their corners, an edge below 0 being hidden.
            let points: Vec<Point> = polyline.corners.iter().filter(|corner| of(corner) & 64 != 0).filter_map(|corner| corner.point(10)).collect();
            for face in polyline.corners.iter().filter(|corner| of(corner) & 192 == 128) {
                let round: Vec<i64> = [71, 72, 73, 74].into_iter().filter_map(|code| face.integer(code)).filter(|corner| *corner != 0).collect();
                for (index, &from) in round.iter().enumerate() {
                    let to = round[(index + 1) % round.len()];
                    let point = |corner: i64| points.get(corner.unsigned_abs() as usize - 1).copied();
                    if let (true, Some(from), Some(to)) = (from > 0, point(from), point(to)) {
                        into.stroke(style, [from, to]);
                    }
                }
            }
            return;
        }
        if flags & 16 != 0 {
            // A net of rows and columns, its corners row by row.
            let points: Vec<Point> = polyline.corners.iter().filter_map(|corner| corner.point(10)).collect();
            let count = |code| start.integer(code).unwrap_or_default().clamp(0, 10_000) as usize;
            let (rows, columns) = (count(71), count(72));
            if rows * columns == 0 || rows * columns > points.len() {
                self.cant_draw("mesh without all its corners");
                return;
            }
            let ring = |points: Vec<Point>, closed: bool| {
                let first = points.first().copied().filter(|_| closed);
                points.into_iter().chain(first).collect::<Vec<_>>()
            };
            for row in 0..rows {
                into.stroke(style, ring(points[row * columns..][..columns].to_vec(), flags & 32 != 0));
            }
            for column in 0..columns {
                into.stroke(style, ring((0..rows).map(|row| points[row * columns + column]).collect(), flags & 1 != 0));
            }
            return;
        }
        let widths = [start.number(40).unwrap_or_default(), start.number(41).unwrap_or_default()];
        let corners: Vec<Corner> = polyline
            .corners
            .iter()
            // The points a spline was drawn from aren't on it.
            .filter(|corner| of(corner) & 16 == 0)
            .filter_map(|corner| {
                let own = [corner.number(40).unwrap_or(widths[0]), corner.number(41).unwrap_or(widths[1])];
                Some(Corner { at: corner.point(10)?, bulge: corner.number(42).unwrap_or_default(), widths: own })
            })
            .collect();
        // One in space has no plane of its own.
        let plane = if flags & 8 != 0 { Placing::AS_IT_IS } else { plane(start) };
        way(&corners, flags & 1 != 0, style, plane, self.tolerance, into);
    }
}

/// A polyline's corner, with how the way to the next one goes.
struct Corner {
    at: Point,
    bulge: f64,
    /// How wide it is at its start and end.
    widths: [f64; 2],
}

/// Draws the way along `corners`: a line, or a band where it has a width.
fn way(corners: &[Corner], closed: bool, style: Style, plane: Placing, tolerance: Tolerance, into: &mut Shapes) {
    let Some(first) = corners.first() else { return };
    let mut points = vec![first.at];
    let mut halves: Vec<[f64; 2]> = Vec::new();
    let next = corners[1..].iter().chain(closed.then_some(first));
    for (corner, to) in corners.iter().zip(next) {
        let before = points.len();
        bulge_to(&mut points, to.at, corner.bulge, tolerance);
        let pieces = points.len() - before;
        let half = |piece: usize| (corner.widths[0] + (corner.widths[1] - corner.widths[0]) * piece as f64 / pieces as f64) / 2.0;
        halves.extend((0..pieces).map(|piece| [half(piece), half(piece + 1)]));
    }
    if halves.iter().flatten().any(|half| *half > 0.0) {
        let (corners, indices) = band(&points, &halves, closed);
        into.fill(style, corners.into_iter().map(|point| plane.of(point)), indices);
    }
    // The middle line of a band too, which keeps it in sight from afar.
    points.iter_mut().for_each(|point| *point = plane.of(*point));
    if into.parts.keep {
        parts::keep_way(&points, 2.0 * halves.iter().flatten().fold(0.0, |most, half| half.max(most)), style, into);
    }
    into.stroke(style, points);
}

/// What a kind of entity crabsim can't draw is called.
fn in_words(kind: &str) -> String {
    match kind {
        "3DSOLID" | "BODY" | "REGION" | "MESH" | "SURFACE" | "EXTRUDEDSURFACE" | "LOFTEDSURFACE" | "REVOLVEDSURFACE" | "SWEPTSURFACE" | "PLANESURFACE" | "NURBSURFACE" => "3D body or surface".to_string(),
        "ACAD_PROXY_ENTITY" => "object only its own CAD program can draw (a proxy)".to_string(),
        "IMAGE" | "OLE2FRAME" | "OLEFRAME" | "PDFUNDERLAY" | "DWFUNDERLAY" | "DGNUNDERLAY" => "picture or document put in".to_string(),
        "MULTILEADER" | "MLEADER" => "multileader".to_string(),
        "MLINE" => "multiline".to_string(),
        "XLINE" | "RAY" => "construction line without an end".to_string(),
        "WIPEOUT" => "wipeout".to_string(),
        "POINT" => "point".to_string(),
        "TOLERANCE" => "tolerance frame".to_string(),
        "SHAPE" => "shape from a font".to_string(),
        "HELIX" => "helix".to_string(),
        "LIGHT" => "light".to_string(),
        other => other.to_string(),
    }
}
