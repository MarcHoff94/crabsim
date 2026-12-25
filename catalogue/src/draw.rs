//! `draw_model` (ADR 0046, spec issue 416, PR L5): a model seen from above as a PNG, as the
//! window's canvas draws it, in the hall of its layout, so an agent can look at an arrangement
//! before it shows it to the user. What is where comes from `crabsim-top-view`, which the canvas
//! draws from too; `paint.rs` puts it into pixels.
//!
//! The image comes in the output's `image`, in Base64. A front-end takes it out ([`take_image`])
//! and hands it on its own way: `crabsim-mcp` as an image in the answer, the CLI as a file.
//!
//! Cost: a run draws nothing. An image of a model of thousands of objects takes tens of
//! milliseconds, and the DXF files of its layout are read only when asked for.

use crate::error::OperationError;
use crate::layouts::PlanPoint;
use crate::paint::{name_colour, Painter, TEXT};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use base64::Engine;
use crabsim::ObjectKind;
use crabsim_model::layout::{drawing_path, LengthUnit, Point as LayoutPoint};
use crabsim_model::{Drawing, Hall, LayoutUse, Model};
use crabsim_top_view::{distance, look, PlaceRole, Point, Rect, TopView};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<DrawModel>()]
}

/// The edge of an object, which the canvas leaves out: without it, objects that touch or overlap
/// are one shape in a still image.
const EDGE: look::Colour = [0.60, 0.64, 0.70, 0.9];

pub struct DrawModel;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawModelInput {
    /// A model, such as `line.json`, or a layout, such as `layouts/hall 3.json`, for its hall
    /// alone.
    pub path: String,
    /// Only the area around these objects, by name. Left out, everything.
    #[serde(default)]
    pub around: Vec<String>,
    /// Also the layout's CAD drawings, lowest.
    #[serde(default)]
    pub drawings: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct DrawModelOutput {
    /// The image's size in pixels.
    pub width: u32,
    pub height: u32,
    pub pixels_per_metre: f64,
    /// The corner of the area shown with the smallest x and y, in metres, and the one with the
    /// largest.
    pub from: PlanPoint,
    pub to: PlanPoint,
    /// How many of the model's objects reach into it.
    pub objects: usize,
    /// Objects without a position in the file, which stand where crabsim puts them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub without_position: usize,
    /// Those that don't fit in the hall, outlined in red. validate_model says why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_place: Vec<String>,
    /// Names left out for want of room: look closer with `around`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub names_left_out: usize,
    /// What couldn't be drawn, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The PNG in Base64, which a front-end takes out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// The most names `out_of_place` lists.
const LISTED: usize = 20;

/// Takes the image, a PNG in Base64, out of the output of an operation that gives one
/// ([`crate::OperationInfo::gives_image`]).
pub fn take_image(output: &mut Value) -> Option<String> {
    match output.as_object_mut()?.remove("image") {
        Some(Value::String(image)) => Some(image),
        _ => None,
    }
}

/// The bytes of an image as [`take_image`] gives it.
pub fn image_bytes(image: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(image).unwrap_or_default()
}

impl Operation for DrawModel {
    const NAME: &'static str = "draw_model";
    const DESCRIPTION: &'static str = "Gives a picture of a model from above, as crabsim's canvas draws it, in its layout's hall, with a ruler in metres: pillars are orange, and what doesn't fit is outlined in red. Look at it after moving objects and before you show the user an arrangement.";
    const EFFECT: Effect = Effect::ReadOnly;
    const GIVES_IMAGE: bool = true;
    type Input = DrawModelInput;
    type Output = DrawModelOutput;

    fn run(catalogue: &Catalogue, input: DrawModelInput) -> Result<DrawModelOutput, OperationError> {
        let (_, text) = crate::model_files::read_file(catalogue, &input.path)?;
        crate::editing::note_read(catalogue, &input.path, &text);
        if crate::layouts::is_layout_text(&text) {
            if !input.around.is_empty() {
                return Err(OperationError::invalid_input("`around` names objects, and a layout has none: give the model's path"));
            }
            let layout = crabsim_model::load_layout_what_can_be_read(&text).0;
            let scene = Scene { view: TopView::default(), names: Vec::new(), dashed: Vec::new(), misfits: HashSet::new(), hall: layout.hall, drawings: layout.drawings, stands: LayoutUse::default(), notes: Vec::new() };
            return scene.draw(catalogue, input);
        }
        let (model, problems) = crate::libraries::load_what_can_be_read(catalogue, Some(&input.path), &text);
        let without_position = model.instances.iter().filter(|instance| instance.position.is_none()).count();
        let scene = Scene::of(catalogue, &model, problems.len());
        Ok(DrawModelOutput { without_position, ..scene.draw(catalogue, input)? })
    }
}

/// What is to be drawn, in the model's coordinates but for the hall and the drawings.
struct Scene {
    view: TopView,
    /// The objects' names, by id, empty for one that has none.
    names: Vec<String>,
    /// The objects whose class can't be worked out, drawn dashed.
    dashed: Vec<u32>,
    /// Those that don't fit in the hall.
    misfits: HashSet<u32>,
    hall: Hall,
    drawings: Vec<Drawing>,
    /// Where the layout stands in the model.
    stands: LayoutUse,
    notes: Vec<String>,
}

impl Scene {
    fn of(catalogue: &Catalogue, model: &Model, problems: usize) -> Scene {
        let mut notes = Vec::new();
        let layout = model.layout_in(catalogue.folder().root()).unwrap_or_else(|warning| {
            notes.push(warning.message);
            None
        });
        let layout = layout.unwrap_or_default();
        let stands = model.layout.clone().unwrap_or_default();
        let misfits = match problems {
            0 => model.misfits(&stands, &layout.hall).iter().map(|misfit| misfit.instance as u32).collect(),
            _ => {
                notes.push(format!("the model has {problems} problem{}, so it is drawn as far as it can be read, and what doesn't fit in the hall isn't marked", if problems == 1 { "" } else { "s" }));
                HashSet::new()
            }
        };
        let dashed = model.instances.iter().enumerate().filter(|(_, instance)| model.no_kind(&instance.class).is_some()).map(|(index, _)| index as u32).collect();
        let names = model.instances.iter().map(|instance| instance.name.clone()).collect();
        Scene { view: TopView::of(model), names, dashed, misfits, hall: layout.hall, drawings: layout.drawings, stands, notes }
    }

    /// A place in the layout, in the model.
    fn placed(&self, point: LayoutPoint) -> Point {
        let at = self.stands.in_model(point);
        Point { x: at.x, y: at.y }
    }

    /// The hall's pillars, each as its four corners.
    fn pillars(&self) -> Vec<[Point; 4]> {
        let corners = |size: LayoutPoint, at: LayoutPoint| {
            let (x, y) = (size.x / 2.0, size.y / 2.0);
            [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(x, y)| self.placed(LayoutPoint { x: at.x + x, y: at.y + y }))
        };
        self.hall.pillars.iter().flat_map(|pillars| pillars.middles().map(|at| corners(pillars.size, at)).collect::<Vec<_>>()).collect()
    }

    fn draw(mut self, catalogue: &Catalogue, input: DrawModelInput) -> Result<DrawModelOutput, OperationError> {
        let around = self.named(&input)?;
        let read = if input.drawings { self.read_drawings(catalogue) } else { Vec::new() };
        let pillars = self.pillars();
        let outline: Vec<Point> = self.hall.outline.iter().map(|&corner| self.placed(corner)).collect();
        let areas: Vec<(String, Vec<Point>)> = self.hall.keep_clear.iter().map(|area| (area.name.clone(), area.area.iter().map(|&corner| self.placed(corner)).collect())).collect();

        let mut extent = Extent::default();
        if around.is_empty() {
            self.view.objects.iter().for_each(|object| extent.include(object.corners()));
            extent.include(outline.iter().copied());
            extent.include(pillars.iter().flatten().copied());
            extent.include(areas.iter().flat_map(|(_, corners)| corners.iter().copied()));
            extent.include(read.iter().flat_map(|drawing| drawing.corners));
        } else {
            around.iter().for_each(|&id| extent.include(self.view.objects[id as usize].corners()));
        }
        let Some(area) = extent.with_margin(if around.is_empty() { 0.02 } else { 0.3 }) else {
            return Err(OperationError::invalid_input(match self.drawings.is_empty() {
                true => format!("there is nothing to draw in `{}`", input.path),
                false => format!("there is nothing to draw in `{}` but its CAD drawings: ask for them with `drawings: true`", input.path),
            }));
        };

        let mut painter = Painter::new(area);
        for drawing in &read {
            drawing.paint(&mut painter);
        }
        painter.ruler_lines();
        for (_, corners) in &areas {
            painter.fill(corners.iter().copied(), look::KEEP_CLEAR);
            painter.outline(corners.iter().copied(), look::KEEP_CLEAR_EDGE, 1.5);
        }
        let shown: Vec<u32> = self.view.objects.iter().filter(|object| meet(&object.corners(), &area)).map(|object| object.id).collect();
        self.paint_objects(&mut painter, &shown);
        painter.outline(outline, look::WALLS, 3.0);
        for corners in pillars.iter().filter(|corners| meet(&corners[..], &area)) {
            painter.fill(*corners, look::PILLAR);
        }
        for &id in shown.iter().filter(|id| self.misfits.contains(id)) {
            painter.outline(self.view.objects[id as usize].corners(), look::MISFIT, 2.0);
        }
        painter.ruler();
        let names_left_out = self.write_names(&mut painter, &shown, &around, &areas, &area);

        let mut out_of_place: Vec<u32> = shown.iter().copied().filter(|id| self.misfits.contains(id)).collect();
        if out_of_place.len() > LISTED {
            self.notes.push(format!("{} of these objects don't fit in the hall: `out_of_place` lists the first {LISTED}", out_of_place.len()));
            out_of_place.truncate(LISTED);
        }
        let (width, height) = painter.size();
        let hundredths = |value: f64| (value * 100.0).round() / 100.0;
        let corner = |point: Point| PlanPoint { x: hundredths(point.x), y: hundredths(point.y) };
        Ok(DrawModelOutput {
            width,
            height,
            pixels_per_metre: hundredths(painter.pixels_per_metre()),
            from: corner(area.min),
            to: corner(area.max),
            objects: shown.len(),
            without_position: 0,
            out_of_place: out_of_place.into_iter().map(|id| self.names[id as usize].clone()).collect(),
            names_left_out,
            notes: self.notes,
            image: Some(base64::engine::general_purpose::STANDARD.encode(painter.png())),
        })
    }

    /// The objects `around` names.
    fn named(&self, input: &DrawModelInput) -> Result<Vec<u32>, OperationError> {
        let find = |name: &String| {
            let place = self.names.iter().position(|there| there == name);
            place.map(|place| place as u32).ok_or_else(|| OperationError::not_found(format!("`{}` has no instance called `{name}`", input.path)))
        };
        input.around.iter().map(find).collect()
    }

    /// The objects with what the canvas draws on them, and the connections, in its order.
    fn paint_objects(&self, painter: &mut Painter, shown: &[u32]) {
        let objects = || shown.iter().map(|&id| &self.view.objects[id as usize]);
        let [r, g, b] = look::NO_STATE;
        for object in objects().filter(|object| !self.dashed.contains(&object.id)) {
            painter.fill(object.corners(), [r, g, b, 1.0]);
        }
        for object in objects().filter(|object| !self.dashed.contains(&object.id)) {
            painter.outline(object.corners(), EDGE, 1.0);
        }
        for object in objects().filter(|object| self.dashed.contains(&object.id)) {
            painter.lines(object.dashed_outline(), look::PLACEHOLDER, 1.5);
        }
        for (start, end) in self.view.belt_directions() {
            painter.arrow(start, end, 0.3, look::BELT_DIRECTION, 2.0);
        }
        // Each cross conveyor stands out from the conveyors it meets.
        for object in objects().filter(|object| object.sides.is_some()) {
            painter.outline(object.corners(), look::BELT_DIRECTION, 2.0);
        }
        for (centre, radius) in self.view.table_rings() {
            painter.circle(centre, radius, look::BELT_DIRECTION, 2.0);
        }
        for (spot, radius, role) in self.view.table_places() {
            painter.circle(spot, radius, look::STRAIGHT_WAY, 2.0);
            if role != PlaceRole::Work {
                painter.circle(spot, radius * 0.8, look::BELT_DIRECTION, 2.0);
            }
        }
        painter.lines(self.view.straight_ways(), look::STRAIGHT_WAY, 2.0);
        for (start, end) in self.view.side_arrows() {
            painter.arrow(start, end, distance(start, end) * 0.6, look::BELT_DIRECTION, 2.0);
        }
        for connection in &self.view.connections {
            painter.arrow(connection.start, connection.end, 0.4, look::CONNECTION, 2.0);
        }
    }

    /// Names in the order they matter, and how many had no room: the objects asked for, those
    /// out of place, the areas kept clear, then every other but the conveyors', which the canvas
    /// leaves out too.
    fn write_names(&self, painter: &mut Painter, shown: &[u32], around: &[u32], areas: &[(String, Vec<Point>)], area: &Rect) -> usize {
        let mut left_out = 0;
        let mut write = |painter: &mut Painter, id: u32, colour: look::Colour| {
            let object = &self.view.objects[id as usize];
            // Below the object as on the canvas, or else above it or on what shows of it.
            let half = object.half_extent();
            let above = 2.0 * object.centre.y - object.lowest();
            let shows = |centre: f64, half: f64, low: f64, high: f64| ((centre - half).max(low) + (centre + half).min(high)) / 2.0;
            let shows = Point { x: shows(object.centre.x, half.x, area.min.x, area.max.x), y: shows(object.centre.y, half.y, area.min.y, area.max.y) };
            let places = [(Point { x: object.centre.x, y: object.lowest() }, 0.8), (Point { x: object.centre.x, y: above }, -0.8), (shows, 0.0)];
            let name = &self.names[id as usize];
            if !name.is_empty() && !painter.write(name, &places, TEXT, colour) {
                left_out += 1;
            }
        };
        let mut done: HashSet<u32> = HashSet::new();
        for &id in around.iter().filter(|&&id| done.insert(id)) {
            write(painter, id, if self.misfits.contains(&id) { look::MISFIT } else { name_colour() });
        }
        for &id in shown.iter().filter(|&&id| self.misfits.contains(&id) && done.insert(id)) {
            write(painter, id, look::MISFIT);
        }
        for (name, corners) in areas {
            let [r, g, b, _] = look::KEEP_CLEAR_EDGE;
            let sum = corners.iter().fold(Point::default(), |sum, corner| Point { x: sum.x + corner.x, y: sum.y + corner.y });
            let count = corners.len().max(1) as f64;
            painter.write(name, &[(Point { x: sum.x / count, y: sum.y / count }, 0.0)], TEXT, [r, g, b, 1.0]);
        }
        for &id in shown.iter().filter(|id| !done.contains(id)) {
            if !matches!(self.view.objects[id as usize].kind, ObjectKind::Conveyor | ObjectKind::CrossConveyor) {
                write(painter, id, name_colour());
            }
        }
        // What the canvas writes smaller, and close by the conveyors' names too, where there is
        // room left.
        for (at, text) in self.view.path_labels() {
            painter.write(text, &[(at, 0.0)], TEXT * 0.85, [0.78, 0.78, 0.55, 1.0]);
        }
        for (at, text) in self.view.exit_labels() {
            painter.write(&text, &[(at, 0.0)], TEXT * 0.85, [0.59, 0.78, 0.90, 1.0]);
        }
        let conveyors = shown.iter().filter(|_| !around.is_empty()).map(|&id| &self.view.objects[id as usize]).filter(|object| object.shape.is_some() && !done.contains(&object.id));
        for object in conveyors {
            // Beside its direction's arrow, on its band.
            let middle = object.shape.as_ref().map(|shape| shape.at(shape.length() / 2.0).0).unwrap_or_default();
            let at = Point { x: object.centre.x + middle.x, y: object.centre.y + middle.y };
            painter.write(&self.names[object.id as usize], &[(at, 1.0), (at, -1.0)], TEXT * 0.85, name_colour());
        }
        left_out
    }

    /// The layout's drawings that can be read, noting why another can't.
    fn read_drawings(&mut self, catalogue: &Catalogue) -> Vec<ReadDrawing> {
        let mut read = Vec::new();
        if self.drawings.is_empty() {
            self.notes.push("there are no CAD drawings in its layout".to_string());
        }
        for drawing in std::mem::take(&mut self.drawings) {
            match ReadDrawing::read(catalogue, &drawing, &self.stands) {
                Ok(drawing) => read.push(drawing),
                Err(why) => self.notes.push(format!("the drawing `{}` isn't shown: {why}", drawing.file)),
            }
        }
        read
    }
}

/// A drawing as read, with where it lies in the model.
struct ReadDrawing {
    picture: crabsim_dxf::Picture,
    layers: Vec<bool>,
    strength: f32,
    /// Where its origin lies, and where one of its units along x and along y goes from there.
    origin: Point,
    along: (Point, Point),
    /// The corners of the rectangle around it.
    corners: [Point; 4],
}

impl ReadDrawing {
    fn read(catalogue: &Catalogue, drawing: &Drawing, stands: &LayoutUse) -> Result<ReadDrawing, String> {
        let file = std::fs::File::open(drawing_path(catalogue.folder().root(), &drawing.file)).map_err(|error| format!("its file can't be read: {error}"))?;
        let metres = drawing.unit.map(|unit| unit.metres() * drawing.scale.times());
        let picture = crabsim_dxf::read(std::io::BufReader::with_capacity(1 << 16, file), crabsim_dxf::Reading { metres, cancel: None })?;
        let unit = picture.unit.and_then(LengthUnit::from_name);
        let bounds = picture.bounds.ok_or("it holds nothing crabsim can draw")?;
        let place = |x: f64, y: f64| {
            let at = drawing.in_layout(LayoutPoint { x, y }, unit).ok_or("it says no unit: give its `unit` with set_layout")?;
            let at = stands.in_model(at);
            Ok::<Point, String>(Point { x: at.x, y: at.y })
        };
        let [x, y] = picture.origin;
        let origin = place(x, y)?;
        let from_origin = |to: Point| Point { x: to.x - origin.x, y: to.y - origin.y };
        let along = (from_origin(place(x + 1.0, y)?), from_origin(place(x, y + 1.0)?));
        let (low, high) = (bounds.min, bounds.max);
        let corners = [place(low[0], low[1])?, place(high[0], low[1])?, place(high[0], high[1])?, place(low[0], high[1])?];
        // A DXF doesn't tell a layer's name by its capitals.
        let off: HashSet<String> = drawing.layers_off.iter().map(|layer| layer.to_lowercase()).collect();
        let layers = picture.layers.iter().map(|layer| !off.contains(&layer.name.to_lowercase())).collect();
        Ok(ReadDrawing { picture, layers, strength: drawing.strength as f32, origin, along, corners })
    }

    /// Fills below lines, each at the drawing's strength.
    fn paint(&self, painter: &mut Painter) {
        let at = |corner: &crabsim_dxf::Corner| {
            let [x, y] = corner.at.map(f64::from);
            Point { x: self.origin.x + self.along.0.x * x + self.along.1.x * y, y: self.origin.y + self.along.0.y * x + self.along.1.y * y }
        };
        let colour = |[r, g, b]: crabsim_dxf::Rgb| [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, self.strength];
        let layers = || self.picture.layers.iter().zip(&self.layers).filter(|(_, shows)| **shows).map(|(layer, _)| layer);
        for layer in layers() {
            for alike in layer.triangles.as_chunks::<3>().0.chunk_by(|a, b| layer.fills[a[0] as usize].colour == layer.fills[b[0] as usize].colour) {
                painter.triangles(alike.iter().map(|triangle| triangle.map(|corner| at(&layer.fills[corner as usize]))), colour(layer.fills[alike[0][0] as usize].colour));
            }
        }
        for layer in layers() {
            for alike in layer.lines.as_chunks::<2>().0.chunk_by(|a, b| a[0].colour == b[0].colour) {
                painter.lines(alike.iter().map(|[start, end]| (at(start), at(end))), colour(alike[0][0].colour), 1.0);
            }
        }
    }
}

/// The rectangle around what it was given, if anything.
#[derive(Default)]
struct Extent(Option<Rect>);

impl Extent {
    fn include(&mut self, points: impl IntoIterator<Item = Point>) {
        for point in points {
            let around = self.0.get_or_insert(Rect { min: point, max: point });
            around.min = Point { x: around.min.x.min(point.x), y: around.min.y.min(point.y) };
            around.max = Point { x: around.max.x.max(point.x), y: around.max.y.max(point.y) };
        }
    }

    /// It with room around, `share` of its longer side and a metre at least.
    fn with_margin(self, share: f64) -> Option<Rect> {
        let Rect { min, max } = self.0?;
        let margin = ((max.x - min.x).max(max.y - min.y) * share).max(1.0);
        Some(Rect { min: Point { x: min.x - margin, y: min.y - margin }, max: Point { x: max.x + margin, y: max.y + margin } })
    }
}

/// Whether the rectangle around these corners reaches into `area`.
fn meet(corners: &[Point], area: &Rect) -> bool {
    let along = |of: fn(&Point) -> f64| corners.iter().map(of).fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)));
    let ((left, right), (bottom, top)) = (along(|corner| corner.x), along(|corner| corner.y));
    left <= area.max.x && right >= area.min.x && bottom <= area.max.y && top >= area.min.y
}
