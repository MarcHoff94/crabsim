//! `read_drawing` (ADR 0046, spec issue 416, PR L10): what the layers of a layout's CAD drawing
//! hold, so that a person or agent can tell which are the walls, the pillars and the areas to keep
//! clear, and the hall in the layers they name. Nothing is changed: what was found is confirmed
//! first, then `set_layout` takes it as given.
//!
//! The drawing is read by `crabsim-dxf`, and the hall found by `hall_finder.rs`.
//!
//! Cost: a run reads none of this. The whole DXF is read at each call, 0.1 s for 100,000 lines in
//! a release build, so a front-end that draws calls it away from its drawing thread.

use crate::error::OperationError;
use crate::hall_finder::{Found, NamedLayer, Shape};
use crate::layouts::PlanPoint;
use crate::{entry, Catalogue, Effect, Entry, Operation, Source};
use crabsim_dxf::{Contents, Part, Reading, What};
use crabsim_model::layout::{drawing_path, LengthUnit, Point};
use crabsim_model::{load_layout_what_can_be_read, Drawing, Layout};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<ReadDrawing>()]
}

/// How many layers are described, and how many single pillars and areas given, unless all are
/// asked for: a site plan can have a thousand.
const LAYERS_TOLD: usize = 60;
const ENTRIES_TOLD: usize = 50;

/// How many of a layer's blocks, sizes and texts are named.
const EXAMPLES: usize = 4;

/// The most characters of a text given as an example.
const LONGEST_EXAMPLE: usize = 40;

pub struct ReadDrawing;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadDrawingInput {
    /// The layout, such as `layouts/hall 3.json`.
    pub path: String,
    /// Which of its drawings, if it has several.
    pub file: Option<String>,
    /// Layers with the walls.
    #[serde(default)]
    pub walls: Vec<String>,
    /// Layers with the pillars.
    #[serde(default)]
    pub pillars: Vec<String>,
    /// Layers with areas to keep clear.
    #[serde(default)]
    pub keep_clear: Vec<String>,
    /// Every layer and entry, however many.
    #[serde(default)]
    pub full: bool,
}

/// What a layer of the drawing holds.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LayerView {
    pub name: String,
    /// It is switched off in the drawing or in the layout.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// How many of each kind, blocks taken apart. What is `closed` can be a pillar or an area.
    pub holds: BTreeMap<String, usize>,
    /// Blocks inserted on it, the most common first, such as `HEB 300 (24)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<String>,
    /// The most common sizes of what is closed, in metres along x and y, such as `0.5 x 0.5 (24)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<String>,
    /// Some of its texts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ReadDrawingOutput {
    pub file: String,
    /// The unit it was read in, the layout's or else the DXF's own.
    pub unit: String,
    /// The corner of what is drawn with the smallest x and y, in metres in the layout, and the one
    /// with the largest.
    pub from: PlanPoint,
    pub to: PlanPoint,
    /// Its layers with something on them. Left out when layers were named to find a hall in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<LayerView>,
    /// The names of the further layers, with how much they hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_layers: Vec<String>,
    /// The hall found in the layers named, only the parts asked for, as set_layout's `hall` takes
    /// it. Nothing was changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hall: Option<Value>,
    /// How many pillars it has, those in grids one by one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pillar_count: Option<usize>,
    /// What was guessed or left out, to check before the hall is used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl Operation for ReadDrawing {
    const NAME: &'static str = "read_drawing";
    const DESCRIPTION: &'static str = "Reads a layout's CAD drawing: what each of its layers holds, or, with layers named, the hall found in them, for set_layout once the user confirmed it. It changes nothing.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = ReadDrawingInput;
    type Output = ReadDrawingOutput;

    fn run(catalogue: &Catalogue, input: ReadDrawingInput) -> Result<ReadDrawingOutput, OperationError> {
        let (_, text) = crate::model_files::read_file(catalogue, &input.path)?;
        if !crate::layouts::is_layout_text(&text) {
            return Err(OperationError::invalid_input(format!("`{}` isn't a layout: give one such as `layouts/hall 3.json`, which shows the drawing", input.path)));
        }
        let layout = load_layout_what_can_be_read(&text).0;
        let drawing = chosen(&layout, &input)?;
        let placed = Placed::read(catalogue, drawing)?;
        let full = input.full || catalogue.source() == Source::Ui;
        let mut notes = placed.notes();
        let corners = placed.corners();
        let along = |of: fn(&Point) -> f64, pick: fn(f64, f64) -> f64| corners.iter().map(of).reduce(pick).map_or(0.0, |at| (at * 1000.0).round() / 1000.0);
        let mut output = ReadDrawingOutput {
            file: drawing.file.clone(),
            unit: placed.unit.name().to_string(),
            from: PlanPoint { x: along(|at| at.x, f64::min), y: along(|at| at.y, f64::min) },
            to: PlanPoint { x: along(|at| at.x, f64::max), y: along(|at| at.y, f64::max) },
            layers: Vec::new(),
            more_layers: Vec::new(),
            hall: None,
            pillar_count: None,
            notes: Vec::new(),
        };
        if input.walls.is_empty() && input.pillars.is_empty() && input.keep_clear.is_empty() {
            (output.layers, output.more_layers) = placed.describe(full);
        } else {
            let found = placed.find(&input)?;
            output.pillar_count = (!input.pillars.is_empty()).then_some(found.pillars);
            notes.extend(found.notes);
            // Written as a layout saves it, so that it reads the same once it is one.
            let layout: Value = serde_json::from_str(&Layout { hall: found.hall, ..Layout::default() }.save()).expect("a saved layout is JSON");
            let mut hall = layout.get("hall").cloned().unwrap_or_else(|| Value::Object(Default::default()));
            for part in ["pillars", "keep_clear"].into_iter().filter(|_| !full) {
                if let Some(entries) = hall.get_mut(part).and_then(Value::as_array_mut).filter(|entries| entries.len() > ENTRIES_TOLD) {
                    notes.push(format!("{part}: only {ENTRIES_TOLD} of {} entries are given: so many are often another layer's, and `full: true` gives them all", entries.len()));
                    entries.truncate(ENTRIES_TOLD);
                }
            }
            output.hall = Some(hall);
        }
        output.notes = notes;
        Ok(output)
    }
}

/// The drawing of the layout that is meant.
fn chosen<'a>(layout: &'a Layout, input: &ReadDrawingInput) -> Result<&'a Drawing, OperationError> {
    let shown = || crate::edit::quoted(&layout.drawings.iter().map(|drawing| drawing.file.clone()).collect::<Vec<_>>());
    match (&input.file, &layout.drawings[..]) {
        (_, []) => Err(OperationError::invalid_input(format!("`{}` shows no drawing: add one with set_layout", input.path))),
        (None, [only]) => Ok(only),
        (None, _) => Err(OperationError::invalid_input(format!("`{}` shows several drawings, {}: say which as `file`", input.path, shown()))),
        (Some(file), drawings) => {
            let named = drawings.iter().find(|drawing| drawing.file.to_lowercase() == file.to_lowercase());
            named.ok_or_else(|| OperationError::not_found(format!("`{}` shows no drawing `{file}`: it shows {}", input.path, shown())))
        }
    }
}

/// A drawing as read, where it lies in the layout.
struct Placed<'a> {
    drawing: &'a Drawing,
    contents: Contents,
    unit: LengthUnit,
}

/// What a kind of part is called, and whether it can close something.
fn in_words(what: What, closed: bool) -> &'static str {
    match (what, closed) {
        (What::Line, _) => "line",
        (What::Polyline, false) => "polyline",
        (What::Polyline, true) => "closed polyline",
        (What::Circle, _) => "circle (closed)",
        (What::Arc, _) => "arc",
        (What::Curve, false) => "curve",
        (What::Curve, true) => "closed curve",
        (What::Hatch, _) => "hatch (closed)",
        (What::Fill, _) => "fill (closed)",
        (What::Mesh, _) => "mesh",
        (What::Text, _) => "text",
        (What::Dimension, _) => "dimension",
        (What::Table, _) => "table",
        (What::Leader, _) => "leader",
        (What::Block, _) => "block",
    }
}

/// The most common of what was counted, each with how often it is there.
fn common(counted: BTreeMap<String, usize>) -> Vec<String> {
    let mut counted: Vec<(String, usize)> = counted.into_iter().collect();
    counted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counted.into_iter().take(EXAMPLES).map(|(what, count)| format!("{what} ({count})")).collect()
}

fn shortened(text: &str) -> String {
    match text.char_indices().nth(LONGEST_EXAMPLE) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_string(),
    }
}

impl Placed<'_> {
    fn read<'a>(catalogue: &Catalogue, drawing: &'a Drawing) -> Result<Placed<'a>, OperationError> {
        let cant = |why: String| OperationError::invalid_input(format!("the drawing `{}` can't be read: {why}", drawing.file));
        let file = std::fs::File::open(drawing_path(catalogue.folder().root(), &drawing.file)).map_err(|error| cant(error.to_string()))?;
        let metres = drawing.unit.map(|unit| unit.metres() * drawing.scale.times());
        let contents = crabsim_dxf::read_contents(std::io::BufReader::with_capacity(1 << 16, file), Reading { metres, cancel: None }).map_err(cant)?;
        let Some(bounds) = contents.picture.bounds else { return Err(cant("it holds nothing crabsim can draw".to_string())) };
        let Some(unit) = drawing.unit.or(contents.picture.unit.and_then(LengthUnit::from_name)) else {
            let [wide, deep] = bounds.size().map(|size| if size < 100.0 { (size * 10.0).round() / 10.0 } else { size.round() });
            return Err(OperationError::invalid_input(format!(
                "the drawing `{}` names no unit, so nothing in it has a size: it is {wide} by {deep} of its units. Give its `unit` with set_layout, so that this comes to the hall's size",
                drawing.file
            )));
        };
        Ok(Placed { drawing, contents, unit })
    }

    fn at(&self, [x, y]: [f64; 2]) -> Point {
        self.drawing.in_layout(Point { x, y }, Some(self.unit)).expect("the unit is known")
    }

    /// The corners of the rectangle around what is drawn, in the layout.
    fn corners(&self) -> Vec<Point> {
        let around = self.contents.picture.bounds.iter();
        around.flat_map(|bounds| [bounds.min, [bounds.max[0], bounds.min[1]], bounds.max, [bounds.min[0], bounds.max[1]]]).map(|corner| self.at(corner)).collect()
    }

    /// What to know about the drawing itself.
    fn notes(&self) -> Vec<String> {
        let picture = &self.contents.picture;
        let mut notes = Vec::new();
        if picture.broke_off {
            notes.push("the file breaks off before its end, and what was read until then is told".to_string());
        }
        if picture.too_much {
            notes.push("the drawing holds more than crabsim draws, and the rest was left out".to_string());
        }
        if picture.far_off {
            notes.push("something lies far off from the rest and was left out".to_string());
        }
        if !picture.not_drawn.is_empty() {
            let kinds: Vec<String> = picture.not_drawn.iter().take(EXAMPLES).map(|(kind, count)| format!("{kind} ({count})")).collect();
            notes.push(format!("crabsim can't read all of it: {}", kinds.join(", ")));
        }
        notes
    }

    /// Whether a part lies where the drawing is, not far off.
    fn is_near(&self, part: &Part) -> bool {
        let picture = &self.contents.picture;
        let Some(bounds) = picture.bounds.filter(|_| picture.far_off) else { return true };
        self.contents.points_of(part).iter().all(|point| (0..2).all(|axis| (bounds.min[axis]..=bounds.max[axis]).contains(&point[axis])))
    }

    fn shape(&self, part: &Part) -> Shape {
        Shape {
            what: part.what,
            points: self.contents.points_of(part).iter().map(|&point| self.at(point)).collect(),
            wide: part.wide * self.unit.metres() * self.drawing.scale.times(),
            text: part.text.as_deref().map(str::to_string),
        }
    }

    /// The layers with something on them, and the names of those beyond what is told.
    fn describe(&self, full: bool) -> (Vec<LayerView>, Vec<String>) {
        let mut by_layer: Vec<Vec<&Part>> = vec![Vec::new(); self.contents.layers.len()];
        for part in self.contents.parts.iter().filter(|part| self.is_near(part)) {
            by_layer[part.layer].push(part);
        }
        let mut with_something = self.contents.layers.iter().zip(by_layer).filter(|(_, parts)| !parts.is_empty());
        let told = with_something.by_ref().take(if full { usize::MAX } else { LAYERS_TOLD });
        let layers = told
            .map(|(layer, parts)| {
                let (mut holds, mut blocks, mut sizes, mut texts) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new(), Vec::new());
                for part in parts {
                    let shape = self.shape(part);
                    let size = shape.closed_size();
                    *holds.entry(in_words(part.what, size.is_some()).to_string()).or_default() += 1;
                    if let Some(size) = size {
                        let round = |metres: f64| (metres * 100.0).round() / 100.0;
                        *sizes.entry(format!("{} x {}", round(size.x), round(size.y))).or_default() += 1;
                    }
                    match (part.what, shape.text) {
                        (What::Block, Some(name)) => *blocks.entry(shortened(&name)).or_default() += 1,
                        (What::Text, Some(text)) if texts.len() < EXAMPLES && !text.is_empty() => {
                            let text = shortened(&text);
                            if !texts.contains(&text) {
                                texts.push(text);
                            }
                        }
                        _ => {}
                    }
                }
                LayerView { name: layer.name.clone(), off: layer.off || self.drawing.layer_is_off(&layer.name), holds, blocks: common(blocks), sizes: common(sizes), texts }
            })
            .collect();
        (layers, with_something.map(|(layer, parts)| format!("{} ({})", layer.name, parts.len())).collect())
    }

    /// The layers called `names`, each with what is on it.
    fn named(&self, names: &[String]) -> Result<Vec<NamedLayer>, OperationError> {
        let mut layers = Vec::new();
        for name in names {
            let Some(index) = self.contents.layers.iter().position(|layer| layer.name.trim().to_lowercase() == name.trim().to_lowercase()) else {
                return Err(OperationError::not_found(format!("the drawing `{}` has no layer `{name}`: read_drawing without layers gives those it has", self.drawing.file)));
            };
            let shapes = self.contents.parts.iter().filter(|part| part.layer == index && self.is_near(part)).map(|part| self.shape(part)).collect();
            layers.push(NamedLayer { name: self.contents.layers[index].name.clone(), shapes });
        }
        Ok(layers)
    }

    fn find(&self, input: &ReadDrawingInput) -> Result<Found, OperationError> {
        let (walls, pillars, keep_clear) = (self.named(&input.walls)?, self.named(&input.pillars)?, self.named(&input.keep_clear)?);
        let mut found = Found::default();
        if !walls.is_empty() {
            found.find_walls(&walls);
        }
        if !pillars.is_empty() {
            found.find_pillars(&pillars);
        }
        if !keep_clear.is_empty() {
            found.find_keep_clear(&keep_clear);
        }
        found.check(&walls);
        Ok(found)
    }
}
