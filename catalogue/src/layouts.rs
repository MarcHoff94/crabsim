//! Layouts (ADR 0046, spec issue 416, PR L2): what models stand in, each a file
//! `layouts/<name>.json` with its CAD drawings, whose DXF files are in `layouts/drawings/`, and
//! its hall, what the objects are checked against (PR L5).
//!
//! A layout is a file like a model's to everything that knows a file by its path: claims, the
//! change history with undo and redo, adopting, copying and deleting take `layouts/hall 3.json`
//! as they take `line.json`. This module has what only layouts need: `get_layouts` reads them
//! with the models that stand in each, and `set_layout` makes or changes one. A model names its
//! layout through the change operation `use_layout` (`edits.rs`).
//!
//! Cost: a run reads none of this. `get_layouts` reads the text of every model file to say who
//! stands in a layout, parsing only those that say `"layout"`; `set_layout` reads the layout
//! alone, so dragging a drawing never waits for the models.

use crate::checks::{Checker, OneChange, Purpose};
use crate::error::{ErrorKind, ModelProblem, OperationError, GROUP_NAMES};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::layout::{drawing_file_problem, layout_name_problem, DRAWINGS_FOLDER};
use crabsim_model::hall::{HallPart, HowFar};
use crabsim_model::{is_layout, load_layout, load_layout_what_can_be_read, Model, LAYOUTS_FOLDER};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetLayouts>(), entry::<SetLayout>()]
}

// A point seen from above, in metres but for a drawing's base point.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanPoint {
    pub x: f64,
    pub y: f64,
}

// ---------- Layouts as files ----------

/// Whether a file's text is a layout's rather than a model's.
pub(crate) fn is_layout_text(text: &str) -> bool {
    // Looked for first, so a large model isn't parsed only to say no.
    text.contains("\"layout_version\"") && serde_json::from_str(text).is_ok_and(|file: Value| is_layout(&file))
}

/// The path of the layout `name` in the models folder.
pub(crate) fn path_of(name: &str) -> String {
    format!("{LAYOUTS_FOLDER}/{name}.json")
}

/// The name of the layout at `path`, which must be where layouts are and a name one can have.
fn name_at(catalogue: &Catalogue, path: &str) -> Result<String, OperationError> {
    let key = crate::editing::key_of(catalogue, path)?;
    let name = key.strip_prefix(LAYOUTS_FOLDER).and_then(|rest| rest.strip_prefix('/')).filter(|rest| !rest.contains('/')).and_then(|file| file.strip_suffix(".json"));
    let Some(name) = name else {
        return Err(OperationError::invalid_input(format!("`{path}` isn't a layout's path: a layout is a file in `{LAYOUTS_FOLDER}/`, such as `{}`", path_of("hall 3"))));
    };
    match layout_name_problem(name) {
        Some(why) => Err(OperationError::invalid_input(why)),
        None => Ok(name.to_string()),
    }
}

/// Refuses a new layout `name` that another's file differs from only in its capitals, which are
/// one file on Windows.
fn refuse_same_name(catalogue: &Catalogue, name: &str) -> Result<(), OperationError> {
    match layout_names(catalogue).into_iter().find(|there| there != name && there.to_lowercase() == name.to_lowercase()) {
        Some(there) => Err(OperationError::new(ErrorKind::AlreadyExists, format!("there is a layout `{there}` already: names differing only in capitals are one file on Windows"))),
        None => Ok(()),
    }
}

/// The names of the files in `layouts/` with this extension, or in its `drawings/`, sorted.
fn files_in(folder: &Path, extension: &str) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        // One being copied in starts with a dot.
        .filter(|name| !name.starts_with('.') && Path::new(name).extension().is_some_and(|end| end.eq_ignore_ascii_case(extension)))
        .collect();
    files.sort();
    files
}

/// Every file in `layouts/` that may be a layout, by its name.
fn layout_names(catalogue: &Catalogue) -> Vec<String> {
    let files = files_in(&catalogue.folder().root().join(LAYOUTS_FOLDER), "json");
    files.iter().filter_map(|file| Some(file.strip_suffix(".json")?.to_string())).collect()
}

/// The DXF files in `layouts/drawings/`.
fn drawing_files(catalogue: &Catalogue) -> Vec<String> {
    files_in(&catalogue.folder().root().join(LAYOUTS_FOLDER).join(DRAWINGS_FOLDER), "dxf")
}

/// All that is read of a model's text to say where it stands: the rest is passed over.
#[derive(Deserialize)]
struct Standing {
    layout: Option<Value>,
}

/// Every model that stands in a layout, by its path, with the layout's name as it writes it.
fn standing(catalogue: &Catalogue) -> Result<Vec<(String, String)>, OperationError> {
    let mut found = Vec::new();
    crate::model_files::each_json_file(catalogue, catalogue.folder().root().to_path_buf(), |path, text| {
        if !text.contains("\"layout\"") || !text.contains("\"format_version\"") {
            return;
        }
        // Read raw rather than loaded, which takes many times as long; a layout's own text has no
        // `layout`, and a model that isn't JSON any more names none that can be told.
        let Ok(Standing { layout: Some(layout) }) = serde_json::from_str(text) else { return };
        if let Some(name) = layout["name"].as_str() {
            found.push((path, name.to_string()));
        }
    })?;
    found.sort();
    Ok(found)
}

/// The models that stand in the layout at `path`.
fn standing_in(catalogue: &Catalogue, path: &str) -> Result<Vec<String>, OperationError> {
    let name = name_at(catalogue, path)?.to_lowercase();
    Ok(standing(catalogue)?.into_iter().filter(|(_, layout)| layout.to_lowercase() == name).map(|(model, _)| model).collect())
}

/// Those of them that have a layout rule the user agreed, which keeps the layout from agents.
pub(crate) fn agreed_standing_in(catalogue: &Catalogue, path: &str) -> Result<Vec<String>, OperationError> {
    let mut models = standing_in(catalogue, path)?;
    models.retain(|model| {
        let text = crate::model_files::read_file(catalogue, model).map(|(_, text)| text).unwrap_or_default();
        crabsim_model::load_what_can_be_read(&text).0.expectations.iter().any(|line| line.is_layout_rule())
    });
    Ok(models)
}

/// Before the layout at `path` is deleted: refused while a model stands in it.
pub(crate) fn before_delete(catalogue: &Catalogue, path: &str) -> Result<(), OperationError> {
    let models = standing_in(catalogue, path)?;
    match models.is_empty() {
        true => Ok(()),
        false => Err(OperationError::invalid_input(format!("{} in this layout: have {} stand in another or in none first, with use_layout", stand(&models), if models.len() == 1 { "it" } else { "them" }))),
    }
}

fn stand(models: &[String]) -> String {
    format!("{} stand{}", crate::edit::quoted(models), if models.len() == 1 { "s" } else { "" })
}

/// Before the layout at `from` is copied to `to`.
pub(crate) fn before_copy(catalogue: &Catalogue, to: &str) -> Result<(), OperationError> {
    let name = name_at(catalogue, to)?;
    refuse_same_name(catalogue, &name)
}

/// What is wrong with a layout's text, and what is only probably so.
pub(crate) fn look_through(catalogue: &Catalogue, text: &str) -> (Vec<ModelProblem>, Vec<ModelProblem>) {
    let given = |problems: Vec<crabsim_model::Problem>| problems.iter().map(ModelProblem::from).collect::<Vec<_>>();
    let (layout, problems) = load_layout_what_can_be_read(text);
    let warnings = if problems.is_empty() { layout.warnings(catalogue.folder().root()) } else { Vec::new() };
    (given(problems), given(warnings))
}

/// How many objects may not fit with one part of the hall before all but the worst are told
/// together, and how many of the worst are told by themselves then.
const FOLDED_FROM: usize = 10;
const WORST_TOLD: usize = 5;

/// What of a model without problems doesn't fit with its layout, for validate_model. A hall that
/// is wrong, or stands in the wrong place, puts nearly every object outside it, so for everyone
/// but the window, which marks each object, those of one part of the hall are folded.
pub(crate) fn warnings_of(catalogue: &Catalogue, model: &Model) -> Vec<ModelProblem> {
    let models = catalogue.folder().root();
    let mut warnings: Vec<ModelProblem> = model.layout_warnings(models).iter().map(ModelProblem::from).collect();
    if warnings.len() <= FOLDED_FROM || catalogue.source() == crate::Source::Ui {
        return warnings;
    }
    let (Some(stands), Ok(Some(layout))) = (&model.layout, model.layout_in(models)) else { return warnings };
    // The same misfits the warnings are about, in the same order.
    let misfits = model.misfits(stands, &layout.hall);
    if misfits.len() != warnings.len() {
        return warnings;
    }
    let placed = model.instances.iter().filter(|instance| instance.position.is_some()).count();
    let part = |at: usize| match misfits[at].part {
        HallPart::Walls => 0,
        HallPart::Pillar { .. } => 1,
        HallPart::Area(area) => 2 + area,
    };
    let how_far = |at: usize| match misfits[at].by {
        HowFar::Into(metres) => metres,
        HowFar::Across(area) => area.sqrt(),
        HowFar::Near(metres) => -metres,
    };
    let mut parts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for at in 0..misfits.len() {
        parts.entry(part(at)).or_default().push(at);
    }
    let mut folded: HashSet<usize> = HashSet::new();
    for (part, mut among) in parts.into_iter().filter(|(_, among)| among.len() > FOLDED_FROM) {
        let all = among.len();
        among.sort_by(|&a, &b| how_far(b).total_cmp(&how_far(a)));
        let mut rest = among.split_off(WORST_TOLD);
        rest.sort_unstable();
        let what = match part {
            0 => "the walls".to_string(),
            1 => "the pillars".to_string(),
            area => format!("`{}`", layout.hall.keep_clear[area - 2].name),
        };
        let why = match all * 3 > placed {
            true => ". So many are rarely all misplaced: first check the hall with get_layouts and where the layout lies in the model with use_layout, and look with draw_model",
            false => ". Move the worst, then validate again",
        };
        let first = rest[0];
        warnings[first].message = format!("{} more objects don't fit with {what} of `{}`{why}", rest.len(), stands.name);
        warnings[first].count = Some(rest.len());
        warnings[first].names = rest.iter().take(GROUP_NAMES).filter_map(|&at| warnings[at].name.clone()).collect();
        folded.extend(&rest[1..]);
    }
    let mut place = 0;
    warnings.retain(|_| {
        place += 1;
        !folded.contains(&(place - 1))
    });
    warnings
}

/// Refuses `name` for a model to stand in unless there is a layout of that name in the models
/// folder `models`: a mistyped one would only be a warning later.
pub(crate) fn refuse_missing(models: &Path, name: &str) -> Result<(), String> {
    if let Some(why) = layout_name_problem(name) {
        return Err(why);
    }
    if std::fs::read_to_string(crabsim_model::layout::layout_path(models, name)).is_ok_and(|text| is_layout_text(&text)) {
        return Ok(());
    }
    let names: Vec<String> = files_in(&models.join(LAYOUTS_FOLDER), "json").iter().filter_map(|file| Some(file.strip_suffix(".json")?.to_string())).collect();
    let there = if names.is_empty() { "there are none: make one with set_layout".to_string() } else { format!("there are {}", crate::edit::quoted(&names)) };
    Err(format!("there is no layout `{name}`: {there}"))
}

// --- get_layouts ---

pub struct GetLayouts;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetLayoutsInput {
    /// One layout, such as `layouts/hall 3.json`. Left out, every one.
    pub path: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct LayoutView {
    /// What `use_layout` and a model's `layout` call it.
    pub name: String,
    /// Its file, which the other operations take.
    pub path: String,
    /// SHA-256 of the file, for `expected_hash` when changing it.
    pub file_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its drawings, the first drawn lowest, each as set_layout takes it, what is at its default
    /// left out.
    pub drawings: Vec<Value>,
    /// Its hall as set_layout takes it, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hall: Option<Value>,
    /// The models that stand in it, which a change to it is a change for too.
    pub used_by: Vec<String>,
    /// Every problem in the file. set_layout works on one without.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<ModelProblem>,
    /// What is probably a mistake, such as a drawing whose DXF file isn't there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ModelProblem>,
    /// It was changed outside crabsim, or crabsim never saved it: adopt_model before changing it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed_outside: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct GetLayoutsOutput {
    pub layouts: Vec<LayoutView>,
    /// The DXF files in `layouts/drawings/`, which any layout can show.
    pub files: Vec<String>,
}

impl Operation for GetLayouts {
    const NAME: &'static str = "get_layouts";
    const DESCRIPTION: &'static str = "Reads the layouts: what models stand in, each a file `layouts/<name>.json`, which no run reads, with CAD drawings shown under the model and the hall validate_model checks its objects against. Gives each one with the models that stand in it, and the DXF files there are to show. claim_model, copy_model, delete_model, undo_model, get_history and adopt_model take a layout's path as they take a model's.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetLayoutsInput;
    type Output = GetLayoutsOutput;

    fn run(catalogue: &Catalogue, input: GetLayoutsInput) -> Result<GetLayoutsOutput, OperationError> {
        let names = match &input.path {
            Some(path) => vec![name_at(catalogue, path)?],
            None => layout_names(catalogue),
        };
        let standing = standing(catalogue)?;
        let mut layouts = Vec::new();
        for name in names {
            let path = path_of(&name);
            let text = match crate::model_files::read_file(catalogue, &path) {
                Ok((_, text)) => text,
                Err(error) if input.path.is_some() => return Err(error),
                // Gone since it was listed, or a link that leads out of the folder.
                Err(_) => continue,
            };
            // A model file in a folder of that name stays one, but a layout someone broke by hand
            // is told by what it still says, as list_models tells a model.
            if !is_layout_text(&text) && !(serde_json::from_str::<Value>(&text).is_err() && text.contains("\"layout_version\"")) {
                match input.path {
                    Some(_) => return Err(OperationError::invalid_input(format!("`{path}` isn't a layout: it has no `layout_version`"))),
                    None => continue,
                }
            }
            let changed_outside = crate::editing::changed_outside(catalogue, &path, &text)?;
            crate::editing::note_read(catalogue, &path, &text);
            let (problems, warnings) = look_through(catalogue, &text);
            let layout = load_layout_what_can_be_read(&text).0;
            let mut saved: Value = serde_json::from_str(&layout.save()).expect("a saved layout is JSON");
            let drawings = saved["drawings"].as_array_mut().map(std::mem::take).unwrap_or_default();
            let hall = saved.as_object_mut().and_then(|saved| saved.remove("hall"));
            let used_by = standing.iter().filter(|(_, layout)| layout.to_lowercase() == name.to_lowercase()).map(|(model, _)| model.clone()).collect();
            layouts.push(LayoutView { file_hash: crate::edit::hash(&text), description: layout.description, drawings, hall, used_by, problems, warnings, changed_outside, name, path });
        }
        Ok(GetLayoutsOutput { layouts, files: drawing_files(catalogue) })
    }
}

// --- set_layout ---

pub struct SetLayout;

/// A drawing to add, or one to change by its `file`, what is left out staying.
#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingInput {
    /// The DXF file's name in `layouts/drawings/`, such as `hall 3.dxf`.
    pub file: String,
    /// Copy it there first from this file: an agent's in its drafts folder, the user's anywhere.
    #[serde(skip_serializing)]
    pub from: Option<String>,
    /// With `from`, replace another file of that name, for every layout showing it.
    #[serde(default, skip_serializing)]
    pub replace: bool,
    /// mm, cm, dm, m, km, in or ft, only where the DXF names none or a wrong one. `""` goes back
    /// to the DXF's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Such as `1:100`, 1:1 by default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<String>,
    /// The drawing's point, in its own coordinates and unit, that lies at `position` and that it
    /// turns about: for a site plan far from its zero, its lower left corner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_point: Option<PlanPoint>,
    /// Metres in the layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<PlanPoint>,
    /// Counter-clockwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation_degrees: Option<f64>,
    /// How strongly it is drawn, such as `40%`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strength: Option<String>,
    /// Every layer switched off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers_off: Option<Vec<String>>,
}

// What the schema says of `hall`. The input holds it as given, so that the layout's own reader
// words what is wrong with it, with a pointer.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
#[allow(dead_code)]
struct HallInput {
    /// The inside of the walls, corner by corner: `[[0, 0], [72, 0], [72, 48], [0, 48]]`.
    outline: Option<Vec<Vec<f64>>>,
    wall_height: Option<f64>,
    /// `{"size": [0.6, 0.6], "at": [12, 6]}` for one, or a grid,
    /// `{"size": [0.6, 0.6], "every": [12, 12], "from": [0, 0], "to": [72, 48]}`, with `height` if
    /// not up to the roof. No size known: ask, or write in `description` what is assumed.
    pillars: Option<Vec<Map<String, Value>>>,
    /// `{"name": "Aisle", "area": [[0, 20], [72, 20], [72, 24], [0, 24]]}`, `up_to` a height if not
    /// all the way.
    keep_clear: Option<Vec<Map<String, Value>>>,
    /// How far objects keep from walls and pillars.
    clearance: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLayoutInput {
    /// Such as `layouts/hall 3.json`.
    pub path: String,
    /// `""` removes it.
    pub description: Option<String>,
    #[serde(default)]
    pub drawings: Vec<DrawingInput>,
    /// Files it no longer shows. They stay in `layouts/drawings/`.
    #[serde(default)]
    pub remove_drawings: Vec<String>,
    /// What objects are checked against, each part optional, in metres and `[x, y]` from the
    /// layout's zero. A part given replaces that part; `[]` or 0 removes it.
    #[serde(default)]
    #[schemars(with = "Option<HallInput>")]
    pub hall: Option<Map<String, Value>>,
    pub expected_hash: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SetLayoutOutput {
    pub path: String,
    /// SHA-256 of the file as saved, for the next `expected_hash`.
    pub file_hash: String,
    /// It is new.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub created: bool,
    /// What is probably a mistake, such as a drawing whose DXF file isn't there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ModelProblem>,
    /// Why undo can't take this back, if the change history couldn't be written: it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_be_undone: Option<String>,
}

impl Operation for SetLayout {
    const NAME: &'static str = "set_layout";
    const DESCRIPTION: &'static str = "Makes a layout, or changes one for every model that stands in it: its description, its CAD drawings and its hall. Needs your claim on its path (claim_model), also for a new one. Once a model in it has an agreed layout rule, only the user changes it.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SetLayoutInput;
    type Output = SetLayoutOutput;

    fn run(catalogue: &Catalogue, input: SetLayoutInput) -> Result<SetLayoutOutput, OperationError> {
        let name = name_at(catalogue, &input.path)?;
        let path = path_of(&name);
        // Copied beside their place before the edit state is held, since a DXF can be large and
        // everyone who changes anything waits for that.
        let mut coming = Vec::new();
        for (place, drawing) in input.drawings.iter().enumerate() {
            if let Some(why) = drawing_file_problem(&drawing.file) {
                return Err(OperationError::invalid_input(format!("drawings/{place}: {why}")));
            }
            if let Some(from) = &drawing.from {
                coming.push(Coming::copy(catalogue, from, drawing).map_err(|mut error| {
                    error.message = format!("drawings/{place} ({}): {}", drawing.file, error.message);
                    error
                })?);
            }
        }
        let file = catalogue.folder().model_file(&path)?;
        let mut editing = crate::editing::before_change(catalogue, &path, input.expected_hash.as_deref())?;
        let before = std::fs::read_to_string(&file).ok();
        let text = match &before {
            Some(before) => match load_layout(before) {
                Ok(layout) => layout.save(),
                Err(problems) => return Err(OperationError::invalid_model(&format!("the layout `{path}`"), &problems)),
            },
            None => {
                refuse_same_name(catalogue, &name)?;
                crabsim_model::Layout::default().save()
            }
        };
        let edited = changed(catalogue, &text, &input, &coming)?;
        for coming in &coming {
            coming.check()?;
            coming.keep_agreed(catalogue)?;
        }
        Checker { catalogue, path: &path, purpose: Purpose::Layout, for_user: false }.agreed(before.as_deref(), Some(&edited), &OneChange)?;
        let mut files = editing.files(catalogue);
        for coming in &coming {
            files.place(&coming.key, &coming.copy)?;
        }
        files.write(&path, &edited)?;
        files.keep();
        for draft in coming.iter().filter_map(|coming| coming.draft.as_ref()) {
            let _ = std::fs::remove_file(draft);
        }
        editing.record(&edited);
        let cant_be_undone = match &before {
            Some(before) => {
                let words = words(&input);
                let change = crate::history::Change { before: crate::history::Before::Text(before), after: &edited, kind: crate::history::Kind::Change, wording: crate::edit::shortened(&words.join("; "), words.len()) };
                crate::history::keep(catalogue, &editing, &path, change)
            }
            // A new file starts with no history, whatever was at its path before.
            None => {
                crate::history::forget(catalogue, &path);
                None
            }
        };
        let (_, warnings) = look_through(catalogue, &edited);
        Ok(SetLayoutOutput { file_hash: crate::edit::hash(&edited), created: before.is_none(), warnings, path, cant_be_undone })
    }
}

/// The layout `text` as `input` changes it, in canonical form, or why it can't be.
fn changed(catalogue: &Catalogue, text: &str, input: &SetLayoutInput, coming: &[Coming]) -> Result<String, OperationError> {
    let mut layout: Value = serde_json::from_str(text).expect("a saved layout is JSON");
    let fields = layout.as_object_mut().expect("a layout is an object");
    match input.description.as_deref() {
        Some("") => drop(fields.remove("description")),
        Some(description) => drop(fields.insert("description".into(), json!(description))),
        None => {}
    }
    let mut drawings = fields.remove("drawings").and_then(|drawings| drawings.as_array().cloned()).unwrap_or_default();
    let at = |drawings: &[Value], file: &str| drawings.iter().position(|drawing| drawing["file"].as_str().is_some_and(|there| there.to_lowercase() == file.to_lowercase()));
    for file in &input.remove_drawings {
        let Some(place) = at(&drawings, file) else {
            let shown: Vec<String> = drawings.iter().filter_map(|drawing| Some(drawing["file"].as_str()?.to_string())).collect();
            let shown = if shown.is_empty() { "it shows none".to_string() } else { format!("it shows {}", crate::edit::quoted(&shown)) };
            return Err(OperationError::not_found(format!("the layout shows no drawing `{file}`: {shown}. Nothing was changed")));
        };
        drawings.remove(place);
    }
    for (place, given) in input.drawings.iter().enumerate() {
        let index = match at(&drawings, &given.file) {
            Some(index) => index,
            None => {
                let there = drawing_files(catalogue);
                if !coming.iter().any(|coming| coming.file == given.file) && !there.contains(&given.file) {
                    let there = if there.is_empty() { "none".to_string() } else { crate::edit::quoted(&there) };
                    return Err(OperationError::not_found(format!(
                        "drawings/{place}: there is no `{}` in `{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}/`, which holds {there}: put it there, or give `from`. Nothing was changed",
                        given.file
                    )));
                }
                drawings.push(json!({ "file": given.file }));
                drawings.len() - 1
            }
        };
        let Value::Object(given) = serde_json::to_value(given).expect("a drawing serialises") else { unreachable!("a drawing is an object") };
        let drawing: &mut Map<String, Value> = drawings[index].as_object_mut().expect("a drawing is an object");
        // The file is written as the layout has it, whatever capitals it was named with.
        for (field, value) in given.into_iter().filter(|(field, _)| field != "file") {
            if field == "unit" && value == "" {
                drawing.remove("unit");
            } else {
                drawing.insert(field, value);
            }
        }
    }
    fields.insert("drawings".into(), Value::Array(drawings));
    if let Some(given) = &input.hall {
        let hall = fields.entry("hall").or_insert_with(|| json!({})).as_object_mut().expect("a saved hall is an object");
        for (part, value) in given.iter().filter(|(_, value)| !value.is_null()) {
            if removes(value) {
                hall.remove(part);
            } else {
                hall.insert(part.clone(), value.clone());
            }
        }
    }
    load_layout(&layout.to_string()).map(|layout| layout.save()).map_err(|problems| {
        let mut error = OperationError::invalid_model("the layout these changes would make", &problems);
        error.message += ". Nothing was changed";
        error
    })
}

/// Whether a part of the hall given so is to be removed.
fn removes(value: &Value) -> bool {
    value.as_array().is_some_and(Vec::is_empty) || value.as_f64() == Some(0.0)
}

/// What a call of `set_layout` changes, a line for each, as the change history and the chat word
/// it. `None` for an input that isn't one.
pub fn word_layout_call(input: &Value) -> Option<Vec<String>> {
    serde_json::from_value(input.clone()).ok().map(|input| words(&input))
}

fn words(input: &SetLayoutInput) -> Vec<String> {
    let mut words = Vec::new();
    match input.description.as_deref() {
        Some("") => words.push("remove the layout's description".to_string()),
        Some(description) => words.push(format!("describe the layout as {description}")),
        None => {}
    }
    words.extend(input.remove_drawings.iter().map(|file| format!("remove the drawing {file}")));
    words.extend(input.drawings.iter().map(|drawing| {
        let mut said = String::new();
        let mut say = |field: &str, value: Option<String>| {
            if let Some(value) = value {
                said += &format!(" {field}={value}");
            }
        };
        let at = |point: PlanPoint| format!("{},{}", point.x, point.y);
        say("from", drawing.from.clone());
        say("unit", drawing.unit.clone());
        say("scale", drawing.scale.clone());
        say("base_point", drawing.base_point.map(at));
        say("position", drawing.position.map(at));
        say("rotation_degrees", drawing.rotation_degrees.map(|degrees| degrees.to_string()));
        say("strength", drawing.strength.clone());
        say("layers_off", drawing.layers_off.as_ref().map(|layers| if layers.is_empty() { "none".to_string() } else { layers.join(", ") }));
        format!("set the drawing {}{said}", drawing.file)
    }));
    for (part, value) in input.hall.iter().flatten().filter(|(_, value)| !value.is_null()) {
        let part = if part == "keep_clear" { "areas kept clear".to_string() } else { part.replace('_', " ") };
        words.push(match removes(value) {
            true => format!("remove the hall's {part}"),
            false => format!("set the hall's {part} to {}", said(value)),
        });
    }
    if words.is_empty() {
        words.push("make the layout".to_string());
    }
    words
}

/// A part of the hall in a line: a point as `12,6`, an outline as `0,0 72,0 72,48`, pillars and
/// areas as their fields.
fn said(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            let between = match items.first() {
                Some(Value::Object(_)) => ", and ",
                Some(Value::Array(_)) => " ",
                _ => ",",
            };
            items.iter().map(said).collect::<Vec<_>>().join(between)
        }
        Value::Object(fields) => fields.iter().map(|(field, value)| format!("{field}={}", said(value))).collect::<Vec<_>>().join(" "),
        value => value.to_string(),
    }
}

/// A DXF file on its way into `layouts/drawings/`: copied beside its place under a name of its
/// own, removed again unless it is placed.
struct Coming {
    file: String,
    /// Its place, in the models folder.
    key: String,
    replace: bool,
    copy: PathBuf,
    target: PathBuf,
    /// The draft it came from, removed once it is placed.
    draft: Option<PathBuf>,
}

impl Coming {
    fn copy(catalogue: &Catalogue, from: &str, drawing: &DrawingInput) -> Result<Coming, OperationError> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let draft = catalogue.drafts_agent().map(|agent| catalogue.folder().draft_file(&agent, from)).transpose()?;
        let source = draft.clone().unwrap_or_else(|| PathBuf::from(from));
        let unread = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::NotFound => OperationError::not_found(format!("there is no file `{from}`")),
            _ => OperationError::run_error(format!("`{from}` can't be read: {error}")),
        };
        let mut start = Vec::new();
        std::fs::File::open(&source).and_then(|file| file.take(256).read_to_end(&mut start)).map_err(unread)?;
        refuse_other_formats(from, &start)?;
        let name = |file: &str| format!("{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}/{file}");
        let key = name(&drawing.file);
        let target = catalogue.folder().subfolder(&key)?;
        let copy = catalogue.folder().subfolder(&name(&format!(".{}.{}-{}.partial", drawing.file, std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))))?;
        let coming = Coming { file: drawing.file.clone(), key, replace: drawing.replace, copy, target, draft };
        let copied = std::fs::create_dir_all(coming.copy.parent().expect("it is in a folder")).and_then(|()| std::fs::copy(&source, &coming.copy));
        copied.map_err(|error| OperationError::run_error(format!("`{from}` can't be copied: {error}")))?;
        Ok(coming)
    }

    /// Refused if another file of its name is there and it isn't to replace it.
    fn check(&self) -> Result<(), OperationError> {
        if self.replace || !self.target.exists() || same_content(&self.copy, &self.target) {
            return Ok(());
        }
        Err(OperationError::new(
            ErrorKind::AlreadyExists,
            format!("there is another `{}` in `{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}/`: give `replace: true` to put this one in its place for every layout showing it, or another `file` name. Nothing was changed", self.file),
        ))
    }

    /// Refused to an agent if it would replace a drawing of a layout that is kept from agents, as
    /// `layout_rules::guard_layout` says, whichever layout the call is about.
    fn keep_agreed(&self, catalogue: &Catalogue) -> Result<(), OperationError> {
        if catalogue.source().is_user() || !self.target.exists() || same_content(&self.copy, &self.target) {
            return Ok(());
        }
        for other in layout_names(catalogue).iter().map(|name| path_of(name)) {
            let Ok((_, text)) = crate::model_files::read_file(catalogue, &other) else { continue };
            if load_layout_what_can_be_read(&text).0.drawings.iter().any(|drawing| drawing.file.to_lowercase() == self.file.to_lowercase()) {
                crate::layout_rules::guard_layout(catalogue, &other, Some(&text), None).map_err(|mut error| {
                    error.message = format!("this would replace `{}`, which the layout `{other}` shows: {}", self.file, error.message);
                    error
                })?;
            }
        }
        Ok(())
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        // Gone already once placed.
        let _ = std::fs::remove_file(&self.copy);
    }
}

/// Refuses what isn't a DXF by how it starts: crabsim would show nothing of it.
fn refuse_other_formats(from: &str, start: &[u8]) -> Result<(), OperationError> {
    if start.starts_with(b"AC10") {
        return Err(OperationError::invalid_input(format!("`{from}` is a DWG file, which crabsim can't read: save it as DXF in the CAD program")));
    }
    let text = start.strip_prefix(b"\xef\xbb\xbf").unwrap_or(start).trim_ascii_start();
    // A DXF begins with a group code, `0` or a comment's `999`, or says that it is a binary one.
    if text.first().is_some_and(u8::is_ascii_digit) || start.starts_with(b"AutoCAD Binary DXF") {
        return Ok(());
    }
    Err(OperationError::invalid_input(format!("`{from}` isn't a DXF file by what it holds")))
}

fn same_content(a: &Path, b: &Path) -> bool {
    let compared = || -> std::io::Result<bool> {
        let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
        let length = a.metadata()?.len();
        if length != b.metadata()?.len() {
            return Ok(false);
        }
        let (mut from_a, mut from_b) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
        let mut left = length;
        while left > 0 {
            let part = left.min(from_a.len() as u64) as usize;
            a.read_exact(&mut from_a[..part])?;
            b.read_exact(&mut from_b[..part])?;
            if from_a[..part] != from_b[..part] {
                return Ok(false);
            }
            left -= part as u64;
        }
        Ok(true)
    };
    compared().unwrap_or(false)
}
