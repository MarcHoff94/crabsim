//! A layout file, `layouts/<name>.json` (ADR 0046, spec issue 416): where a line has to fit. It
//! holds drawings, the CAD files shown under a model, and the hall, what crabsim checks a model
//! against (`hall.rs`). Models name the layout they stand in ([`LayoutUse`]), and several can
//! share one. Read by hand, every problem reported with a JSON
//! Pointer, as model files are, and saved in one canonical form. A run never reads any of it.
//!
//! Three sets of coordinates meet here. A drawing has its own, in its own unit. The layout's are
//! metres, and each [`Drawing`] says where it lies in them ([`Drawing::in_layout`]). The model's
//! are metres too, and its [`LayoutUse`] says where the layout lies in them
//! ([`LayoutUse::in_model`]). Every turn is counter-clockwise, as an object's rotation is.

use crate::{Hall, Model, Problem};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The layout file format version this crabsim reads and writes, a file's `layout_version`, which
/// also tells a layout from a model.
pub const LAYOUT_VERSION: u64 = 1;

/// The folder in a models folder that holds its layouts, each a file `<name>.json`.
pub const LAYOUTS_FOLDER: &str = "layouts";

/// The folder in [`LAYOUTS_FOLDER`] that holds the layouts' drawings.
pub const DRAWINGS_FOLDER: &str = "drawings";

/// A layout, as its file holds it: valid once `load_layout` finds no problem.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    /// The `$schema` a file names, for editors. Kept and otherwise ignored.
    pub schema: Option<String>,
    /// What the layout is of.
    pub description: Option<String>,
    /// Its drawings, the first drawn lowest.
    pub drawings: Vec<Drawing>,
    /// What models that stand in it are checked against, empty when nothing is known of it.
    pub hall: Hall,
}

/// A CAD file shown under the models that stand in the layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The DXF file's name in `layouts/drawings/`, once in a layout.
    pub file: String,
    /// The unit its coordinates are in, or `None` for the one the DXF names.
    pub unit: Option<LengthUnit>,
    /// The scale it is drawn at.
    pub scale: Scale,
    /// The point of the drawing, in its own coordinates, that lies at `position` and that it
    /// turns about. A site plan's coordinates can be thousands of kilometres from its zero.
    pub base_point: Point,
    /// Where the base point lies in the layout.
    pub position: Point,
    pub rotation_degrees: f64,
    /// How strongly it is drawn, from 0 to 1.
    pub strength: f64,
    /// The layers switched off, by the names the DXF gives them, which know no capitals.
    pub layers_off: Vec<String>,
}

impl Drawing {
    /// The drawing `file` as it is: in its own unit and place, whole and at full strength.
    pub fn new(file: impl Into<String>) -> Drawing {
        Drawing {
            file: file.into(),
            unit: None,
            scale: Scale::default(),
            base_point: Point::default(),
            position: Point::default(),
            rotation_degrees: 0.0,
            strength: 1.0,
            layers_off: Vec::new(),
        }
    }

    /// Where a point of the drawing lies in the layout. `unit` is the one the DXF names, which the
    /// drawing's own goes before; `None` when neither says one.
    pub fn in_layout(&self, point: Point, unit: Option<LengthUnit>) -> Option<Point> {
        let metres = self.unit.or(unit)?.metres() * self.scale.times();
        let own = Point { x: (point.x - self.base_point.x) * metres, y: (point.y - self.base_point.y) * metres };
        Some(own.placed(self.position, self.rotation_degrees))
    }

    /// Whether the layer `name` is switched off.
    pub fn layer_is_off(&self, name: &str) -> bool {
        self.layers_off.iter().any(|off| same_name(off, name))
    }
}

/// A point seen from above.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    /// Where this point comes to lie when its zero is put at `position` and turned there.
    fn placed(self, position: Point, rotation_degrees: f64) -> Point {
        let (sin, cos) = rotation_degrees.to_radians().sin_cos();
        Point { x: position.x + self.x * cos - self.y * sin, y: position.y + self.x * sin + self.y * cos }
    }
}

/// A unit a drawing's coordinates can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthUnit {
    Millimetre,
    Centimetre,
    Decimetre,
    Metre,
    Kilometre,
    Inch,
    Foot,
}

impl LengthUnit {
    pub const ALL: [LengthUnit; 7] =
        [LengthUnit::Millimetre, LengthUnit::Centimetre, LengthUnit::Decimetre, LengthUnit::Metre, LengthUnit::Kilometre, LengthUnit::Inch, LengthUnit::Foot];

    /// Its name in a file.
    pub fn name(self) -> &'static str {
        match self {
            LengthUnit::Millimetre => "mm",
            LengthUnit::Centimetre => "cm",
            LengthUnit::Decimetre => "dm",
            LengthUnit::Metre => "m",
            LengthUnit::Kilometre => "km",
            LengthUnit::Inch => "in",
            LengthUnit::Foot => "ft",
        }
    }

    pub fn from_name(name: &str) -> Option<LengthUnit> {
        LengthUnit::ALL.into_iter().find(|unit| unit.name() == name)
    }

    /// How many metres one of it is.
    pub fn metres(self) -> f64 {
        match self {
            LengthUnit::Millimetre => 0.001,
            LengthUnit::Centimetre => 0.01,
            LengthUnit::Decimetre => 0.1,
            LengthUnit::Metre => 1.0,
            LengthUnit::Kilometre => 1000.0,
            LengthUnit::Inch => 0.0254,
            LengthUnit::Foot => 0.3048,
        }
    }
}

/// The scale a drawing is drawn at: `drawn` on it is `real` in the hall, written `1:100`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    pub drawn: f64,
    pub real: f64,
}

impl Default for Scale {
    fn default() -> Scale {
        Scale { drawn: 1.0, real: 1.0 }
    }
}

impl Scale {
    /// How many times larger the real thing is than the drawing: 100 for `1:100`.
    pub fn times(self) -> f64 {
        self.real / self.drawn
    }

    /// Reads `1:100`. `None` for anything else, also for a scale that comes to no size.
    pub fn parse(text: &str) -> Option<Scale> {
        let (drawn, real) = text.split_once(':')?;
        let number = |text: &str| {
            let text = text.trim();
            text.chars().all(|c| c.is_ascii_digit() || c == '.').then(|| text.parse::<f64>().ok()).flatten()
        };
        Some(Scale { drawn: number(drawn)?, real: number(real)? }).filter(|scale| scale.is_usable())
    }

    pub fn written(self) -> String {
        format!("{}:{}", self.drawn, self.real)
    }

    fn is_usable(self) -> bool {
        self.drawn > 0.0 && self.real > 0.0 && self.times().is_normal()
    }
}

/// The layout a model stands in, and where: a model file's `layout`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayoutUse {
    /// The layout's file in `layouts/`, without `.json`.
    pub name: String,
    /// Where the layout's zero lies in the model.
    pub position: Point,
    /// How far the layout is turned about its zero.
    pub rotation_degrees: f64,
}

impl LayoutUse {
    /// The layout `name`, its zero at the model's.
    pub fn new(name: impl Into<String>) -> LayoutUse {
        LayoutUse { name: name.into(), ..LayoutUse::default() }
    }

    /// Where a point of the layout lies in the model.
    pub fn in_model(&self, point: Point) -> Point {
        point.placed(self.position, self.rotation_degrees)
    }

    /// Where a point of the model lies in the layout.
    pub fn in_layout(&self, point: Point) -> Point {
        Point { x: point.x - self.position.x, y: point.y - self.position.y }.placed(Point::default(), -self.rotation_degrees)
    }
}

/// Where the layout `name` is in a models folder.
pub fn layout_path(models: &Path, name: &str) -> PathBuf {
    models.join(LAYOUTS_FOLDER).join(format!("{name}.json"))
}

/// Where a layout's drawing `file` is in a models folder.
pub fn drawing_path(models: &Path, file: &str) -> PathBuf {
    models.join(LAYOUTS_FOLDER).join(DRAWINGS_FOLDER).join(file)
}

/// Whether a file's JSON is a layout rather than a model: it says its `layout_version`.
pub fn is_layout(file: &Value) -> bool {
    file.get("layout_version").is_some()
}

/// What keeps `name` from being a layout's, whose file is called so.
pub fn layout_name_problem(name: &str) -> Option<String> {
    file_name_problem(name, "a layout's name", "hall 3")
}

/// What keeps `file` from being a drawing's name in `layouts/drawings/`.
pub fn drawing_file_problem(file: &str) -> Option<String> {
    file_name_problem(file, "a drawing's file", "hall 3.dxf").or_else(|| {
        let is_dxf = Path::new(file).extension().is_some_and(|end| end.eq_ignore_ascii_case("dxf"));
        (!is_dxf).then(|| format!("`{file}` is no DXF file: crabsim shows drawings such as \"hall 3.dxf\""))
    })
}

/// What keeps a name from being one file's, in one folder, on every system.
fn file_name_problem(name: &str, what: &str, example: &str) -> Option<String> {
    if name.is_empty() {
        return Some(format!("{what} can't be empty: name it such as \"{example}\""));
    }
    if name.contains(['/', '\\']) {
        return Some(format!("{what} is a file's name without its folder, such as \"{example}\""));
    }
    if let Some(found) = name.chars().find(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return Some(format!("{what} can't hold {found:?}, which Windows allows in no file's name"));
    }
    if name.trim() != name || name.ends_with('.') {
        return Some(format!("{what} can't start or end with a space or end with a full stop"));
    }
    None
}

/// Whether two names of files or layers are one: neither Windows nor a DXF tells capitals apart.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Reads a layout file and returns the layout, or every problem in it at once, each with a JSON
/// Pointer into the file. Never panics.
pub fn load_layout(text: &str) -> Result<Layout, Vec<Problem>> {
    let (layout, problems) = load_layout_what_can_be_read(text);
    if problems.is_empty() { Ok(layout) } else { Err(problems) }
}

/// Reads as much of a layout file as can be read, along with every problem in it, as
/// `load_layout` reports them.
pub fn load_layout_what_can_be_read(text: &str) -> (Layout, Vec<Problem>) {
    let (layout, mut problems, broken) = crate::read::read_layout(text);
    problems.extend(layout.problems(&broken));
    problems.sort_by_key(|problem| crate::order(&problem.pointer));
    (layout, problems)
}

impl Layout {
    /// Every problem in a layout built in code, as `load_layout` would report it saved.
    pub fn check(&self) -> Vec<Problem> {
        self.problems(&crate::read::Broken::default())
    }

    /// The layout in its one canonical form, as a file saves it.
    pub fn save(&self) -> String {
        crate::write::write_layout(self)
    }

    fn problems(&self, broken: &crate::read::Broken) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut problem = |pointer: String, name: &str, message: String| problems.push(Problem { pointer, name: Some(name.to_owned()).filter(|name| !name.is_empty()), message });
        for (index, drawing) in self.drawings.iter().enumerate() {
            let pointer = format!("/drawings/{index}");
            let file = &drawing.file;
            if !broken.drawing_files.contains(&index) {
                if let Some(message) = drawing_file_problem(file) {
                    problem(format!("{pointer}/file"), file, message);
                } else if let Some(first) = self.drawings[..index].iter().position(|other| same_name(&other.file, file)) {
                    problem(format!("{pointer}/file"), file, format!("drawing {first} is this file already: a layout shows a file once"));
                }
            }
            if !drawing.scale.is_usable() {
                problem(format!("{pointer}/scale"), file, format!("a scale has two numbers above 0, such as \"1:100\", not \"{}\"", drawing.scale.written()));
            }
            if !(0.0..=1.0).contains(&drawing.strength) {
                problem(format!("{pointer}/strength"), file, format!("a drawing's strength is from 0% to 100%, not {}", crate::types::share_written(drawing.strength)));
            }
            for (place, layer) in drawing.layers_off.iter().enumerate() {
                // One that couldn't be read is said already.
                if broken.layers.contains(&(index, place)) {
                    continue;
                }
                if layer.is_empty() {
                    problem(format!("{pointer}/layers_off/{place}"), file, "a layer's name can't be empty".into());
                } else if drawing.layers_off[..place].iter().any(|other| same_name(other, layer)) {
                    problem(format!("{pointer}/layers_off/{place}"), file, format!("the layer `{layer}` is listed twice"));
                }
            }
        }
        self.hall.problems(broken, &mut problem);
        problems
    }

    /// What is probably a mistake in the layout's place in the models folder `models`: a drawing
    /// whose file isn't there, or pillars outside the hall.
    pub fn warnings(&self, models: &Path) -> Vec<Problem> {
        let missing = |drawing: &&Drawing| !drawing_path(models, &drawing.file).is_file();
        let there = |drawing: &Drawing| {
            let files = files_ending(&models.join(LAYOUTS_FOLDER).join(DRAWINGS_FOLDER), "dxf");
            crate::suggest::did_you_mean(&drawing.file, files.iter().map(String::as_str))
        };
        let drawings = self.drawings.iter().enumerate().filter(|(_, drawing)| missing(drawing));
        drawings
            .map(|(index, drawing)| Problem {
                pointer: format!("/drawings/{index}/file"),
                name: Some(drawing.file.clone()),
                message: format!("there is no `{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}/{}`, so the drawing doesn't show{}", drawing.file, there(drawing)),
            })
            .chain(self.hall.warnings())
            .collect()
    }
}

/// The files of a folder with this extension, sorted. None when it can't be listed.
fn files_ending(folder: &Path, extension: &str) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<String> = entries
        .filter(|entry| Path::new(&entry.file_name()).extension().is_some_and(|end| end.eq_ignore_ascii_case(extension)))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    files
}

impl Model {
    /// What can be wrong with the model's `layout` on its own; whether there is such a layout is
    /// for [`Model::layout_warnings`].
    pub(crate) fn layout_problems(&self) -> Vec<Problem> {
        let message = self.layout.as_ref().and_then(|layout| layout_name_problem(&layout.name));
        message.map(|message| Problem { pointer: "/layout/name".into(), name: None, message }).into_iter().collect()
    }

    /// The layout the model stands in, read from the models folder `models`: `None` when it names
    /// none, and a warning when there is none by its name or it can't be used. The model runs
    /// without it, since a run never reads a layout.
    pub fn layout_in(&self, models: &Path) -> Result<Option<Layout>, Problem> {
        let Some(LayoutUse { name, .. }) = &self.layout else { return Ok(None) };
        let file = format!("{LAYOUTS_FOLDER}/{name}.json");
        let path = layout_path(models, name);
        let layout = if !path.is_file() {
            let names = files_ending(&models.join(LAYOUTS_FOLDER), "json");
            let guess = crate::suggest::did_you_mean(name, names.iter().filter_map(|file| Path::new(file).file_stem()?.to_str()));
            Err(format!("there is no layout `{name}`, a file `{file}` in the models folder, so the model stands in none{guess}"))
        } else {
            match std::fs::read_to_string(&path) {
                Err(error) => Err(format!("`{file}` can't be read, so the model stands in no layout: {error}")),
                Ok(text) => load_layout(&text).map_err(|problems| {
                    let more = if problems.len() > 1 { format!(", and {} more", problems.len() - 1) } else { String::new() };
                    format!("the layout `{name}` has problems, so the model stands in none until they are mended: {}{more}", problems[0])
                }),
            }
        };
        layout.map(Some).map_err(|message| Problem { pointer: "/layout/name".into(), name: None, message })
    }

    /// What is probably a mistake in how the model stands in its layout, looked up in the models
    /// folder `models`: the layout can't be used ([`Model::layout_in`]), or objects don't fit in
    /// its hall ([`Model::misfits`]). For a model without problems. These aren't among
    /// [`Model::warnings`], which knows no folder.
    pub fn layout_warnings(&self, models: &Path) -> Vec<Problem> {
        let Some(stands) = &self.layout else { return Vec::new() };
        match self.layout_in(models) {
            Err(warning) => vec![warning],
            Ok(layout) => {
                let hall = layout.unwrap_or_default().hall;
                self.misfits(stands, &hall).iter().map(|misfit| self.misfit_warning(misfit, stands, &hall)).collect()
            }
        }
    }
}
