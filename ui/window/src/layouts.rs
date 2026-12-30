//! The Layout panel (ADR 0046, spec issue 416, L3): the folder's layouts, which one is shown, under
//! the open model or alone, its drawings as they are set, and adding one. What the user sets shows
//! at once and is saved when the gesture ends, through the catalogue's operations; files are read
//! away from the drawing thread (`read`, `drawing_files`). Plain Rust with no egui or Bevy types.

use crate::drawing_files::{At, Contents, DrawingFiles, Ready, Standing};
use crate::finding::{self, Finding, Question, Shows};
use crate::hall::{self, Held, Item, NewPillars};
use crate::view::{Point, Rect};
use crabsim_catalogue::Catalogue;
use crabsim_model::layout::{drawing_file_problem, layout_name_problem, LengthUnit, Point as PlanPoint, Scale, DRAWINGS_FOLDER};
use crabsim_model::{load_layout, Drawing, Hall, Layout, LayoutUse, Stamp, TreeFolder, LAYOUTS_FOLDER};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often the list is read again while it shows: a model may come to stand in a layout.
const READ_AGAIN: Duration = Duration::from_secs(10);

/// How often the layouts shown are looked at for changes, such as an agent's.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// A layout as the panel lists it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub name: String,
    pub description: Option<String>,
    /// The models that stand in it, by their paths.
    pub used_by: Vec<String>,
    pub drawings: usize,
    /// What is wrong with its file, and what is probably a mistake.
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
    pub changed_outside: bool,
}

/// The folder's layouts, and the DXF files in `layouts/drawings/`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listed {
    pub rows: Vec<Row>,
    pub files: Vec<String>,
}

/// What is to be read away from the drawing thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    List,
    /// The layout of this name, as its file has it.
    One(String),
    /// What a drawing's layers hold, or the hall in those ticked.
    Drawing(Question),
}

/// What was read.
pub enum Answered {
    List(Result<Listed, String>),
    One(String, Result<Layout, String>),
    Drawing(Question, finding::Read),
}

/// Reads what `next` asks for.
pub fn read(catalogue: &Catalogue, next: &Next) -> Answered {
    match next {
        Next::List => Answered::List(catalogue.call("get_layouts", json!({})).map(|read| listed(&read)).map_err(|error| error.to_string())),
        // Its file alone: `get_layouts` also reads every model, for which of them stand in it.
        Next::One(name) => {
            let folder = catalogue.folder();
            let read = folder.model_file(&path_of(name)).map_err(|error| error.to_string()).and_then(|file| {
                let text = folder.tree().read_text(&folder.name_of(&file)).map_err(|error| match error.kind() {
                    std::io::ErrorKind::NotFound => format!("There is no layout `{name}` in this project."),
                    _ => format!("The layout `{name}` can't be read: {error}."),
                })?;
                load_layout(&text).map_err(|problems| {
                    let first = problems.first().map(|problem| format!("{}: {}", problem.pointer, problem.message)).unwrap_or_default();
                    format!("The layout `{name}` can't be used. {first}")
                })
            });
            Answered::One(name.clone(), read)
        }
        Next::Drawing(question) => Answered::Drawing(question.clone(), finding::read(catalogue, question)),
    }
}

fn listed(read: &Value) -> Listed {
    let words = |value: &Value| value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    let messages = |value: &Value| value.as_array().into_iter().flatten().filter_map(|problem| problem["message"].as_str()).map(str::to_string).collect::<Vec<_>>();
    let row = |layout: &Value| Row {
        name: layout["name"].as_str().unwrap_or_default().to_string(),
        description: layout["description"].as_str().map(str::to_string),
        used_by: words(&layout["used_by"]),
        drawings: layout["drawings"].as_array().map_or(0, Vec::len),
        problems: messages(&layout["problems"]),
        warnings: messages(&layout["warnings"]),
        changed_outside: layout["changed_outside"].as_bool().unwrap_or_default(),
    };
    Listed { rows: read["layouts"].as_array().into_iter().flatten().map(row).collect(), files: words(&read["files"]) }
}

/// Where the layout `name` is in a project, as operations name it.
pub fn path_of(name: &str) -> String {
    format!("{LAYOUTS_FOLDER}/{name}.json")
}

/// Where the drawing `file` is in the project `root`.
fn drawing_at(root: &TreeFolder, file: &str) -> At {
    At { folder: root.clone(), file: format!("{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}/{file}") }
}

/// Names of layouts, files and layers are one whatever their capitals.
fn same(one: &str, other: &str) -> bool {
    one == other || one.to_lowercase() == other.to_lowercase()
}

/// A change to a layout, as the catalogue is asked for it.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutChange {
    pub operation: &'static str,
    pub input: Value,
    /// The layout it changes, or makes.
    pub layout: String,
    /// What it does, for a question or an error, such as "Removing hall.dxf".
    pub what: String,
    /// The DXF it copies into the folder, read there already.
    copies: Option<(PathBuf, String)>,
    /// The open model stands in it from then on.
    pub connects: bool,
}

impl LayoutChange {
    fn new(operation: &'static str, layout: &str, input: Value, what: String) -> LayoutChange {
        LayoutChange { operation, input, layout: layout.to_string(), what, copies: None, connects: false }
    }

    /// Whether it adds a drawing, whose dialog says what came of it.
    pub fn adds(&self) -> bool {
        self.copies.is_some()
    }
}

/// A layout as its file has it, and as the window shows it.
struct Loaded {
    read: Result<(), String>,
    /// With what the user is setting right now.
    shown: Layout,
    /// As it is once every change asked for is saved.
    asked: Layout,
    stamp: Option<Stamp>,
    /// Changes asked for that aren't saved or refused yet.
    unsaved: usize,
    /// How many changes were asked for, so that a file read before the last isn't taken in.
    edits: u64,
}

/// Where a drawing's origin lies on the canvas, how far it is turned, and how many metres one of
/// its units is there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub at: Point,
    pub turn_degrees: f64,
    pub metres: f64,
}

/// A drawing as the canvas shows it.
pub struct OnCanvas {
    pub layout: String,
    pub file: PathBuf,
    pub ready: Arc<Ready>,
    pub place: Placement,
    pub strength: f32,
    /// Which of its layers show, by their places.
    pub layers: Vec<bool>,
    /// Whether it shows now, or its layout waits behind another shown alone.
    pub shows: bool,
}

/// What is dragged on the canvas while it is being placed.
#[derive(Debug, Clone, PartialEq)]
pub enum Moving {
    /// A drawing in its layout, by its file.
    Drawing(String),
    /// The layout under the open model.
    Layout,
    /// The hall's pillars and areas, whichever is pressed.
    Hall,
}

/// What the canvas is to show whole.
#[derive(Debug, Clone, PartialEq)]
pub enum Whole {
    /// A drawing, by its file, once it is read.
    Drawing(String),
    Hall,
}

/// The DXF being added.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A file on this PC, copied into the folder.
    File(PathBuf),
    /// One in `layouts/drawings/` already.
    There(String),
}

impl Source {
    /// Its name in `layouts/drawings/`.
    pub fn name(&self) -> String {
        match self {
            Source::File(path) => path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            Source::There(name) => name.clone(),
        }
    }
}

/// The dialog adding a drawing.
#[derive(Debug, Clone, Default)]
pub struct Adding {
    /// The layout it goes into, or none for a new one.
    pub into: Option<String>,
    pub typed: String,
    pub source: Option<Source>,
    /// The unit and scale the user gives where the file names none.
    pub unit: Option<LengthUnit>,
    pub scale: String,
    /// The user gave unit and scale and wants it added.
    pub confirmed: bool,
    /// Replace the file of the same name.
    pub replace: bool,
    pub refused: Option<String>,
    saving: bool,
}

/// Where adding a drawing stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The file is to be chosen.
    Choose,
    Reading(Duration),
    /// Another file of its name is there.
    SameName,
    /// It names no unit.
    Unit,
    /// Nothing is left to ask.
    Add,
    Saving,
}

/// Asking for a layout's name: a new one's, or a copy's of another.
#[derive(Debug, Clone, PartialEq)]
pub struct Naming {
    pub copy_of: Option<String>,
    pub typed: String,
}

/// The Layout panel's state.
#[derive(Default)]
pub struct Layouts {
    /// The project's files.
    root: Option<TreeFolder>,
    listed: Option<Result<Listed, String>>,
    list_read: Option<Instant>,
    list_asked: bool,
    loaded: HashMap<String, Loaded>,
    /// The layouts being read, each with how many edits it had when it was asked for.
    asked: HashMap<String, (u64, Option<Stamp>)>,
    looked: Option<Instant>,
    /// Where the open model stands, as its file has it.
    model: Option<LayoutUse>,
    /// Where it is being put, until that is saved.
    model_moved: Option<LayoutUse>,
    /// The layout shown alone on the canvas.
    alone: Option<String>,
    pub files: DrawingFiles,
    moving: Option<Moving>,
    pub adding: Option<Adding>,
    pub naming: Option<Naming>,
    /// The layout to delete, once the user confirms it.
    pub deleting: Option<String>,
    /// What the canvas is to show whole, by its layout.
    show_whole: Option<(String, Whole)>,
    /// The entry of the hall whose values the panel shows.
    chosen: Option<Item>,
    /// The entry being dragged on the canvas.
    held: Option<Held>,
    /// The pillars being added.
    pub new_pillars: Option<NewPillars>,
    /// The outline's size as far as it is typed, while the hall has none.
    pub new_outline: [f64; 2],
    /// The name of the chosen area as it is being typed.
    pub area_typed: Option<String>,
    /// The hall being found in a drawing of the selected layout.
    finding: Option<Finding>,
    /// What the layers to find it in are narrowed to.
    pub find_hall_layer: String,
    /// What the lists of layers are narrowed to.
    pub find_layer: String,
    /// The scale as it is being typed, by file.
    pub scale_typed: Option<(String, String)>,
    revision: u64,
    /// A layout's file or a drawing was read since `take_read_anew`.
    read_anew: bool,
}

impl Layouts {
    /// Another project, or another model in it: `use_` is the layout it stands in.
    pub fn stand(&mut self, root: Option<&TreeFolder>, use_: Option<&LayoutUse>) {
        if self.root.as_ref() != root {
            *self = Layouts { root: root.cloned(), revision: self.revision + 1, ..Layouts::default() };
        }
        if self.model.as_ref() != use_ {
            if self.model.as_ref().map(|model| &model.name) != use_.map(|use_| &use_.name) {
                self.model_moved = None;
                self.moving = None;
                if self.alone.is_none() {
                    self.leave_the_hall();
                }
            }
            self.model = use_.cloned();
            // Put under the model, a layout shown alone shows there, whichever way it came to it,
            // such as after the model file was adopted first.
            if self.alone.as_ref().is_some_and(|alone| use_.is_some_and(|use_| same(&use_.name, alone))) {
                self.show_alone(None);
            }
            self.list_read = None;
            self.revision += 1;
        }
    }

    /// Another model was opened: the canvas is its own again.
    pub fn another_model(&mut self) {
        self.show_alone(None);
        self.model_moved = None;
    }

    /// Goes on from `before`, the layouts of the project the window had, so that what is drawn of
    /// them is told apart.
    pub(crate) fn go_on_from(&mut self, before: &Layouts) {
        self.revision = before.revision + 1;
    }

    /// Changes whenever what the canvas shows may have.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The layout the open model stands in, and where.
    pub fn model_use(&self) -> Option<&LayoutUse> {
        self.model_moved.as_ref().or(self.model.as_ref())
    }

    /// The layout shown alone on the canvas.
    pub fn alone(&self) -> Option<&str> {
        self.alone.as_deref()
    }

    /// Shows a layout alone, or the open model again.
    pub fn show_alone(&mut self, layout: Option<&str>) {
        // The one the model stands in shows under it.
        let layout = layout.filter(|layout| !self.model.as_ref().is_some_and(|model| same(&model.name, layout)));
        if self.alone.as_deref() != layout {
            self.alone = layout.map(str::to_string);
            self.moving = None;
            self.leave_the_hall();
            self.find_layer.clear();
            self.revision += 1;
        }
    }

    /// The layout the panel is about: the one shown alone, or the open model's.
    pub fn selected(&self) -> Option<&str> {
        self.alone.as_deref().or(self.model.as_ref().map(|model| model.name.as_str()))
    }

    fn loaded(&self, name: &str) -> Option<&Loaded> {
        self.loaded.get(&name.to_lowercase())
    }

    /// The selected layout as shown, or why it can't be. None while it is read.
    pub fn shown(&self) -> Option<Result<&Layout, &str>> {
        let loaded = self.loaded(self.selected()?)?;
        Some(match &loaded.read {
            Ok(()) => Ok(&loaded.shown),
            Err(why) => Err(why),
        })
    }

    pub fn listed(&self) -> Option<Result<&Listed, &str>> {
        self.listed.as_ref().map(|listed| listed.as_ref().map_err(String::as_str))
    }

    pub fn row(&self, name: &str) -> Option<&Row> {
        self.listed.as_ref()?.as_ref().ok()?.rows.iter().find(|row| same(&row.name, name))
    }

    /// The names of the layouts that are to be read and kept.
    fn kept(&self) -> Vec<String> {
        let mut kept: Vec<String> = Vec::new();
        for name in self.alone.iter().map(String::as_str).chain(self.model.iter().map(|model| model.name.as_str())) {
            if !kept.iter().any(|there| same(there, name)) {
                kept.push(name.to_string());
            }
        }
        kept
    }

    /// The files whose changes the window is to be woken for.
    pub fn watched(&self) -> Vec<PathBuf> {
        let Some(root) = &self.root else { return Vec::new() };
        let mut watched = Vec::new();
        for name in self.kept() {
            watched.push(root.place_of(&path_of(&name)));
            let drawings = self.loaded(&name).into_iter().flat_map(|loaded| &loaded.shown.drawings);
            watched.extend(drawings.map(|drawing| drawing_at(root, &drawing.file).place()));
        }
        watched
    }

    /// What is to be read next. `listing` is whether the list shows.
    pub fn next(&mut self, listing: bool) -> Option<Next> {
        let root = self.root.clone()?;
        let look = self.looked.is_none_or(|looked| looked.elapsed() >= LOOK_AGAIN);
        if look {
            self.looked = Some(Instant::now());
        }
        let kept = self.kept();
        self.loaded.retain(|name, _| kept.iter().any(|kept| same(kept, name)));
        for name in kept {
            let known = name.to_lowercase();
            if self.asked.contains_key(&known) {
                continue;
            }
            let loaded = self.loaded.get(&known);
            if loaded.is_some_and(|loaded| loaded.unsaved > 0 || !look) {
                continue;
            }
            let stamp = root.stamp(&path_of(&name));
            if loaded.is_none_or(|loaded| loaded.stamp != stamp) {
                self.asked.insert(known, (loaded.map_or(0, |loaded| loaded.edits), stamp));
                return Some(Next::One(name));
            }
        }
        if let Some(question) = self.next_of_finding() {
            return Some(Next::Drawing(question));
        }
        if listing && !self.list_asked && self.list_read.is_none_or(|read| read.elapsed() >= READ_AGAIN) {
            self.list_asked = true;
            return Some(Next::List);
        }
        None
    }

    /// Takes in what was read.
    pub fn came(&mut self, answered: Answered) {
        match answered {
            Answered::List(listed) => {
                self.list_asked = false;
                self.list_read = Some(Instant::now());
                self.listed = Some(listed);
            }
            Answered::One(name, read) => {
                let known = name.to_lowercase();
                let Some((edits, stamp)) = self.asked.remove(&known) else { return };
                // One read while a pillar is dragged is read again once it is let go.
                if self.held.is_some() || self.loaded.get(&known).is_some_and(|loaded| loaded.edits != edits || loaded.unsaved > 0) {
                    return;
                }
                let (read, layout) = match read {
                    Ok(layout) => (Ok(()), layout),
                    Err(why) => (Err(why), Layout::default()),
                };
                self.loaded.insert(known, Loaded { read, shown: layout.clone(), asked: layout, stamp, unsaved: 0, edits });
                self.foresee();
                self.revision += 1;
                self.read_anew = true;
                if self.chosen.is_some_and(|item| !self.hall().is_some_and(|(hall, _)| hall::has(hall, item))) {
                    self.choose(None);
                }
            }
            Answered::Drawing(question, read) => {
                if self.finding.as_mut().is_some_and(|finding| finding.came(question, read)) {
                    self.foresee();
                    self.revision += 1;
                }
            }
        }
    }

    /// Has the drawings shown read, and takes in those that were. `waker` wakes the window for one.
    pub fn read_drawings(&mut self, waker: Option<&crabsim_chat::Waker>) {
        let Some(root) = self.root.clone() else { return };
        let mut wanted: Vec<(At, Option<f64>)> = Vec::new();
        let mut want = |path: At, metres: Option<f64>| match wanted.iter_mut().find(|(there, _)| *there == path) {
            // The largest unit asks for the finest curves.
            Some((_, largest)) => *largest = largest.map_or(metres, |there| Some(metres.map_or(there, |metres| metres.max(there)))),
            None => wanted.push((path, metres)),
        };
        for loaded in self.loaded.values() {
            for drawing in &loaded.shown.drawings {
                let path = drawing_at(&root, &drawing.file);
                let unit = drawing.unit.or(self.files.ready(&path.place()).and_then(|ready| ready.contents.unit));
                want(path, unit.map(|unit| unit.metres() * drawing.scale.times()));
            }
        }
        if let Some(path) = self.adding_at() {
            want(path, None);
        }
        self.files.want(&wanted, waker);
        if self.files.take_in() {
            self.revision += 1;
            self.read_anew = true;
        }
    }

    /// Whether a layout or a drawing was read since the last call: what is wrong with a model
    /// depends on them too, though its own file stays as it is.
    pub fn take_read_anew(&mut self) -> bool {
        std::mem::take(&mut self.read_anew)
    }

    // ---------- What the canvas shows ----------

    /// The drawings of the layouts kept, each layout's lowest first.
    pub fn on_canvas(&self) -> Vec<OnCanvas> {
        let Some(root) = &self.root else { return Vec::new() };
        let mut drawn = Vec::new();
        for name in self.kept() {
            let Some(loaded) = self.loaded(&name) else { continue };
            let shows = self.selected().is_some_and(|selected| same(selected, &name));
            let use_ = self.use_of(&name);
            let pointed = self.finding.as_ref().filter(|_| shows).and_then(|finding| Some((finding.file.as_str(), finding.pointed.as_deref()?)));
            for drawing in &loaded.shown.drawings {
                let file = drawing_at(root, &drawing.file).place();
                let Some(ready) = self.files.ready(&file) else { continue };
                let Some(place) = placement(drawing, &ready.contents, use_) else { continue };
                let off: HashSet<String> = drawing.layers_off.iter().map(|layer| layer.to_lowercase()).collect();
                let on = |layer: &str| match pointed {
                    // The layer pointed at while the hall is looked for shows alone, also one that is off.
                    Some((file, pointed)) => same(file, &drawing.file) && same(pointed, layer),
                    None => !off.contains(&layer.to_lowercase()),
                };
                let layers = ready.contents.layers.iter().map(|layer| on(&layer.name)).collect();
                drawn.push(OnCanvas { layout: name.clone(), file, ready: ready.clone(), place, strength: drawing.strength as f32, layers, shows });
            }
        }
        drawn
    }

    /// Where the open model stands in the layout `name`, unless that is shown alone.
    fn use_of(&self, name: &str) -> Option<&LayoutUse> {
        self.model_use().filter(|use_| same(&use_.name, name) && !self.alone.as_ref().is_some_and(|alone| same(alone, name)))
    }

    /// The rectangle around the selected layout on the canvas, its drawings and its hall, or around
    /// one of them.
    pub fn extent(&self, of: Option<&Whole>) -> Option<Rect> {
        let file = match of {
            None => None,
            Some(Whole::Drawing(file)) => Some(file.as_str()),
            Some(Whole::Hall) => return self.halls_extent(),
        };
        let drawings = self.drawings_extent(file);
        let hall = self.halls_extent().filter(|_| of.is_none());
        let corners = drawings.iter().chain(&hall).flat_map(|rect| [rect.min, rect.max]);
        hall::around(corners.map(|at| PlanPoint { x: at.x, y: at.y }))
    }

    fn halls_extent(&self) -> Option<Rect> {
        let (hall, stands) = self.hall()?;
        hall::around(hall::corners_of(hall::extent(hall)?).into_iter().map(|corner| stands.map_or(corner, |stands| stands.in_model(corner))))
    }

    fn drawings_extent(&self, file: Option<&str>) -> Option<Rect> {
        let (root, name) = (self.root.as_ref()?, self.selected()?);
        let loaded = self.loaded(name)?;
        let mut around: Option<Rect> = None;
        for drawing in loaded.shown.drawings.iter().filter(|drawing| file.is_none_or(|file| same(file, &drawing.file))) {
            let Some(ready) = self.files.ready(&drawing_at(root, &drawing.file).place()) else { continue };
            let Some(bounds) = ready.contents.bounds else { continue };
            for (x, y) in [(bounds.min[0], bounds.min[1]), (bounds.max[0], bounds.min[1]), (bounds.min[0], bounds.max[1]), (bounds.max[0], bounds.max[1])] {
                let Some(at) = drawing.in_layout(PlanPoint { x, y }, ready.contents.unit) else { continue };
                let at = self.use_of(name).map_or(at, |use_| use_.in_model(at));
                let around = around.get_or_insert(Rect { min: Point { x: at.x, y: at.y }, max: Point { x: at.x, y: at.y } });
                (around.min.x, around.min.y) = (around.min.x.min(at.x), around.min.y.min(at.y));
                (around.max.x, around.max.y) = (around.max.x.max(at.x), around.max.y.max(at.y));
            }
        }
        around
    }

    /// The rectangle the canvas is to show now, once the drawing asked for is read.
    pub fn take_show_whole(&mut self) -> Option<Rect> {
        let (layout, whole) = self.show_whole.clone()?;
        if !self.selected().is_some_and(|selected| same(selected, &layout)) {
            // The model is still to be put in it.
            return None;
        }
        let extent = self.extent(Some(&whole));
        if extent.is_some() || whole == Whole::Hall {
            self.show_whole = None;
        }
        extent
    }

    /// Has the canvas show a drawing of the selected layout whole, or its hall.
    pub fn show_whole(&mut self, whole: Whole) {
        self.show_whole = self.selected().map(|selected| (selected.to_string(), whole));
    }

    /// How a drawing's file stands.
    pub fn standing(&self, file: &str) -> Option<Standing<'_>> {
        self.files.standing(&drawing_at(self.root.as_ref()?, file).place())
    }

    /// Whether a drawing that is to show is still being read for the first time.
    pub fn waits(&self) -> bool {
        self.shown().and_then(Result::ok).is_some_and(|layout| layout.drawings.iter().any(|drawing| matches!(self.standing(&drawing.file), None | Some(Standing::Reading(_)))))
    }

    // ---------- Setting ----------

    fn selected_loaded(&mut self) -> Option<&mut Loaded> {
        let name = self.selected()?.to_lowercase();
        self.loaded.get_mut(&name).filter(|loaded| loaded.read.is_ok())
    }

    /// Shows a drawing of the selected layout as `set` makes it. `save` saves it.
    pub fn edit(&mut self, file: &str, set: impl FnOnce(&mut Drawing)) {
        let Some(loaded) = self.selected_loaded() else { return };
        if let Some(drawing) = loaded.shown.drawings.iter_mut().find(|drawing| same(&drawing.file, file)) {
            set(drawing);
            self.revision += 1;
        }
    }

    /// Switches a layer of a drawing on or off, or every one of `layers`.
    pub fn switch_layers(&mut self, file: &str, layers: &[String], on: bool) {
        self.edit(file, |drawing| {
            let switched: HashSet<String> = layers.iter().map(|layer| layer.to_lowercase()).collect();
            drawing.layers_off.retain(|off| !switched.contains(&off.to_lowercase()));
            if !on {
                drawing.layers_off.extend(layers.iter().cloned());
            }
        });
    }

    // ---------- The hall ----------

    /// The selected layout's hall as it is being set, and where it lies under the open model, none
    /// when it shows alone.
    pub fn hall(&self) -> Option<(&Hall, Option<&LayoutUse>)> {
        let name = self.selected()?;
        let loaded = self.loaded(name).filter(|loaded| loaded.read.is_ok())?;
        Some((&loaded.shown.hall, self.use_of(name)))
    }

    /// The hall as the canvas draws it: the selected layout's, or as it would be with what was
    /// found in a drawing.
    pub fn hall_on_canvas(&self) -> Option<(&Hall, Option<&LayoutUse>)> {
        let (hall, stands) = self.hall()?;
        Some((self.finding.as_ref().and_then(|finding| finding.foreseen.as_ref()).unwrap_or(hall), stands))
    }

    /// The hall the open model stands in, and where, also while another layout shows alone.
    pub fn models_hall(&self) -> Option<(&Hall, &LayoutUse)> {
        let use_ = self.model_use()?;
        let loaded = self.loaded(&use_.name).filter(|loaded| loaded.read.is_ok())?;
        Some((&loaded.shown.hall, use_))
    }

    /// Shows the selected layout's hall as `set` makes it. `save` saves it.
    pub fn edit_hall(&mut self, set: impl FnOnce(&mut Hall)) {
        let Some(loaded) = self.selected_loaded() else { return };
        set(&mut loaded.shown.hall);
        self.revision += 1;
    }

    /// The entry of the hall whose values the panel shows, and which the canvas marks.
    pub fn chosen(&self) -> Option<Item> {
        self.chosen
    }

    pub fn choose(&mut self, item: Option<Item>) {
        self.new_pillars = None;
        if self.chosen != item {
            self.chosen = item;
            self.area_typed = None;
            self.revision += 1;
        }
    }

    fn leave_the_hall(&mut self) {
        self.choose(None);
        self.held = None;
        self.new_outline = [0.0; 2];
        self.stop_finding();
    }

    /// Takes the chosen entry out of the hall.
    pub fn remove_chosen(&mut self) -> Option<LayoutChange> {
        let item = self.chosen?;
        self.held = None;
        self.edit_hall(|hall| hall::remove(hall, item));
        self.choose(None);
        self.save()
    }

    /// Adds pillars, or an area, and chooses what was added.
    pub fn add_to_hall(&mut self, add: impl FnOnce(&mut Hall) -> Item) -> Option<LayoutChange> {
        let mut added = None;
        self.edit_hall(|hall| added = Some(add(hall)));
        self.choose(added);
        self.save()
    }

    /// Whether a press on the canvas takes hold of the hall's pillars and areas: while they are
    /// being placed, and always in a layout shown alone, where there is nothing else to press.
    /// Not while it is looked for in a drawing, when the canvas shows it as it would be.
    pub fn hall_is_held(&self) -> bool {
        match self.moving {
            _ if self.finding.is_some() => false,
            Some(Moving::Hall) => true,
            Some(_) => false,
            None => self.alone.is_some(),
        }
    }

    /// What of the hall lies at `at` on the canvas, for a press `within` so many metres of it.
    pub fn under(&self, at: Point, within: f64) -> Option<Item> {
        let (hall, stands) = self.hall().filter(|_| self.hall_is_held())?;
        hall::item_under(hall, in_layout(at, stands), within)
    }

    /// Takes hold of what lies at `at` on the canvas, choosing it, or lets go of what was chosen.
    pub fn press(&mut self, at: Point, within: f64) {
        self.held = self.hall().filter(|_| self.hall_is_held()).and_then(|(hall, stands)| Held::at(hall, in_layout(at, stands), within));
        self.choose(self.held.as_ref().map(|held| held.item));
    }

    /// Drags what was taken hold of to `to` on the canvas.
    pub fn drag(&mut self, to: Point) {
        let Some(held) = &self.held else { return };
        let dragged = held.dragged(in_layout(to, self.hall().and_then(|(_, stands)| stands)));
        self.edit_hall(|hall| *hall = dragged);
    }

    /// Whether something of the hall is being dragged.
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }

    /// Lets go of it. What saves its new place, if it has one.
    pub fn let_go(&mut self) -> Option<LayoutChange> {
        self.held.take()?;
        self.save()
    }

    // ---------- Finding the hall in a drawing ----------

    /// The hall being found in a drawing.
    pub fn finding(&self) -> Option<&Finding> {
        self.finding.as_ref()
    }

    /// The drawings of the selected layout a hall can be found in: those read, with a unit.
    pub fn drawings_to_find_in(&self) -> Vec<&str> {
        let Some(Ok(layout)) = self.shown() else { return Vec::new() };
        let can = |drawing: &&Drawing| matches!(self.standing(&drawing.file), Some(Standing::Ready(ready)) if ready.contents.bounds.is_some() && drawing.unit.or(ready.contents.unit).is_some());
        layout.drawings.iter().filter(can).map(|drawing| drawing.file.as_str()).collect()
    }

    /// Begins to find the hall in a drawing of the selected layout, shown whole.
    pub fn begin_finding(&mut self, file: &str) {
        if self.finding.as_ref().is_some_and(|finding| same(&finding.file, file)) {
            return;
        }
        self.leave_the_hall();
        self.moving = None;
        self.finding = Some(Finding::new(file));
        self.show_whole(Whole::Drawing(file.to_string()));
        self.revision += 1;
    }

    /// Leaves the hall as it is.
    pub fn stop_finding(&mut self) {
        if self.finding.take().is_some() {
            self.find_hall_layer.clear();
            self.revision += 1;
        }
    }

    /// The layers of the drawing the hall is found in, or why there are none, such as its file
    /// being gone. None while it is read.
    pub fn layers_to_find_in(&self) -> Option<Result<&Arc<Ready>, String>> {
        let file = &self.finding.as_ref()?.file;
        let drawing = self.shown()?.ok()?.drawings.iter().find(|drawing| same(&drawing.file, file))?;
        match self.standing(file)? {
            Standing::Reading(_) => None,
            Standing::Failed(why) => Some(Err(format!("{file} can't be shown: {why}."))),
            Standing::Ready(ready) if drawing.unit.or(ready.contents.unit).is_none() => Some(Err(format!("{file} names no unit. Choose one under \u{201c}Unit, scale and place\u{201d} first."))),
            Standing::Ready(ready) => Some(Ok(ready)),
        }
    }

    /// What is to be asked of the drawing next: once it is saved as it shows, since it is read as
    /// its layout's file has it.
    fn next_of_finding(&mut self) -> Option<Question> {
        let file = self.finding.as_ref()?.file.clone();
        let name = self.selected()?.to_string();
        let loaded = self.loaded(&name)?;
        let there = loaded.shown.drawings.iter().position(|drawing| same(&drawing.file, &file));
        let Some(place) = there else {
            // Taken out of the layout, here or by an agent.
            self.stop_finding();
            return None;
        };
        let drawing = loaded.shown.drawings[place].clone();
        let saved = loaded.unsaved == 0 && loaded.asked.drawings.get(place) == Some(&drawing);
        let ready = self.layers_to_find_in().and_then(Result::ok).filter(|_| saved).cloned();
        let finding = self.finding.as_mut()?;
        let Some(ready) = ready else {
            finding.waits_for_the_drawing();
            return None;
        };
        let had = finding.found().is_some();
        let next = finding.next(&path_of(&name), &drawing, ready.number, ready.contents.layers.iter().map(|layer| layer.name.clone()));
        // A newer version of the file may have none of the layers ticked.
        if had && finding.found().is_none() {
            self.foresee();
            self.revision += 1;
        }
        next
    }

    /// Takes a layer of the drawing for the walls, the pillars or areas, or not.
    pub fn tick_layer(&mut self, layer: &str, shows: Shows, on: bool) {
        if let Some(finding) = &mut self.finding {
            finding.tick(layer, shows, on);
            self.foresee();
            self.revision += 1;
        }
    }

    /// Whether the hall's own pillars and areas stay beside those found.
    pub fn keep_beside_found(&mut self, keep: bool) {
        if let Some(finding) = &mut self.finding {
            finding.set_keep(keep);
            self.foresee();
            self.revision += 1;
        }
    }

    /// Has the canvas show this layer of the drawing alone, or all of it again.
    pub fn point_at_layer(&mut self, layer: Option<&str>) {
        if let Some(finding) = &mut self.finding
            && finding.pointed.as_deref() != layer
        {
            finding.pointed = layer.map(str::to_string);
            self.revision += 1;
        }
    }

    fn foresee(&mut self) {
        let Some(mut finding) = self.finding.take() else { return };
        if let Some((hall, _)) = self.hall() {
            finding.foresee(hall);
        }
        self.finding = Some(finding);
    }

    /// Takes what was found into the hall, as the canvas shows it.
    pub fn use_found(&mut self) -> Option<LayoutChange> {
        let hall = self.finding.as_mut().filter(|finding| finding.can_be_used())?.foreseen.take()?;
        self.stop_finding();
        self.edit_hall(|there| *there = hall);
        self.save()
    }

    /// What saves everything set in the selected layout since it was last saved, if anything.
    pub fn save(&mut self) -> Option<LayoutChange> {
        let name = self.selected()?.to_string();
        let loaded = self.selected_loaded()?;
        let mut drawings = Vec::new();
        for (shown, asked) in loaded.shown.drawings.iter_mut().zip(&loaded.asked.drawings) {
            // As readable in the file as an object's place.
            for point in [&mut shown.position, &mut shown.base_point] {
                (point.x, point.y) = (rounded(point.x), rounded(point.y));
            }
            shown.rotation_degrees = rounded(shown.rotation_degrees);
            shown.strength = (shown.strength * 100.0).round() / 100.0;
            if shown == asked {
                continue;
            }
            let mut set = json!({ "file": shown.file });
            if shown.unit != asked.unit {
                set["unit"] = json!(shown.unit.map_or("", LengthUnit::name));
            }
            if shown.scale != asked.scale {
                set["scale"] = json!(shown.scale.written());
            }
            if shown.base_point != asked.base_point {
                set["base_point"] = plan_point(shown.base_point);
            }
            if shown.position != asked.position {
                set["position"] = plan_point(shown.position);
            }
            if shown.rotation_degrees != asked.rotation_degrees {
                set["rotation_degrees"] = json!(shown.rotation_degrees);
            }
            if shown.strength != asked.strength {
                set["strength"] = json!(percent(shown.strength));
            }
            if shown.layers_off != asked.layers_off {
                set["layers_off"] = json!(shown.layers_off);
            }
            drawings.push(set);
        }
        let hall = hall::changes(&loaded.shown.hall, &loaded.asked.hall);
        if drawings.is_empty() && hall.is_empty() {
            return None;
        }
        loaded.asked = loaded.shown.clone();
        let what = match drawings.as_slice() {
            [] => format!("Changing the hall of the layout {name}"),
            [one] if hall.is_empty() => format!("Changing {} in the layout {name}", one["file"].as_str().unwrap_or_default()),
            _ => format!("Changing the layout {name}"),
        };
        let mut input = json!({ "path": path_of(&name) });
        if !drawings.is_empty() {
            input["drawings"] = json!(drawings);
        }
        if !hall.is_empty() {
            input["hall"] = Value::Object(hall);
        }
        Some(self.asks(LayoutChange::new("set_layout", &name, input, what)))
    }

    /// Notes that `change` is asked for.
    fn asks(&mut self, change: LayoutChange) -> LayoutChange {
        if let Some(loaded) = self.loaded.get_mut(&change.layout.to_lowercase()) {
            loaded.unsaved += 1;
            loaded.edits += 1;
        }
        change
    }

    /// Takes a drawing out of the selected layout. Its file stays in the folder.
    pub fn remove_drawing(&mut self, file: &str) -> Option<LayoutChange> {
        let name = self.selected()?.to_string();
        let loaded = self.selected_loaded()?;
        loaded.shown.drawings.retain(|drawing| !same(&drawing.file, file));
        loaded.asked.drawings.retain(|drawing| !same(&drawing.file, file));
        self.revision += 1;
        self.moving = None;
        let input = json!({ "path": path_of(&name), "remove_drawings": [file] });
        Some(self.asks(LayoutChange::new("set_layout", &name, input, format!("Taking {file} out of the layout {name}"))))
    }

    /// Deletes a layout no model stands in.
    pub fn delete(&mut self, name: &str) -> LayoutChange {
        self.asks(LayoutChange::new("delete_model", name, json!({ "path": path_of(name) }), format!("Deleting the layout {name}")))
    }

    /// Takes back the selected layout's last changes, or brings back what was taken back.
    pub fn step(&mut self, back: bool, steps: usize) -> Option<LayoutChange> {
        let name = self.selected()?.to_string();
        let (operation, what) = if back { ("undo_model", "Undoing") } else { ("redo_model", "Redoing") };
        let last = if steps == 1 { "the last change".to_string() } else { format!("the last {steps} changes") };
        Some(self.asks(LayoutChange::new(operation, &name, json!({ "path": path_of(&name), "steps": steps }), format!("{what} {last} to the layout {name}"))))
    }

    /// Accepts the selected layout's file as someone changed it outside crabsim.
    pub fn adopt(&mut self) -> Option<LayoutChange> {
        let name = self.selected()?.to_string();
        Some(self.asks(LayoutChange::new("adopt_model", &name, json!({ "path": path_of(&name) }), format!("Adopting the layout {name}"))))
    }

    /// What keeps the name typed from being the layout's, once something is typed.
    pub fn naming_problem(&self) -> Option<String> {
        let name = self.naming.as_ref()?.typed.trim();
        if name.is_empty() {
            return None;
        }
        self.row(name).map(|row| format!("There is a layout `{}` already.", row.name)).or_else(|| Some(format!("{}.", crate::status::capitalised(&layout_name_problem(name)?))))
    }

    /// What makes the layout named in the dialog, once a name is typed that can be one.
    pub fn name_it(&mut self) -> Option<LayoutChange> {
        let naming = self.naming.as_ref()?;
        let name = naming.typed.trim().to_string();
        if name.is_empty() || self.naming_problem().is_some() {
            return None;
        }
        let change = match &naming.copy_of {
            Some(from) => LayoutChange::new("copy_model", &name, json!({ "from": path_of(from), "to": path_of(&name) }), format!("Copying the layout {from} to {name}")),
            None => LayoutChange::new("set_layout", &name, json!({ "path": path_of(&name) }), format!("Making the layout {name}")),
        };
        self.naming = None;
        Some(change)
    }

    /// `change` is saved.
    pub fn made(&mut self, change: &LayoutChange) {
        self.settled(change);
        self.list_read = None;
        if let (Some((from, file)), Some(root)) = (&change.copies, self.root.clone()) {
            self.files.copied(from, &drawing_at(&root, file));
            self.adding = None;
            self.show_whole = Some((change.layout.clone(), Whole::Drawing(file.clone())));
        }
        match change.operation {
            "delete_model" => {
                self.loaded.remove(&change.layout.to_lowercase());
                if self.alone.as_ref().is_some_and(|alone| same(alone, &change.layout)) {
                    self.show_alone(None);
                }
            }
            // One just made shows, but for the one the open model is to stand in.
            "copy_model" | "set_layout" if !change.connects && !self.kept().iter().any(|kept| same(kept, &change.layout)) => self.show_alone(Some(&change.layout)),
            _ => {}
        }
        self.revision += 1;
    }

    /// `change` was refused for `why`, or left alone by the user: the layout shows as its file has it.
    pub fn not_made(&mut self, change: &LayoutChange, why: Option<&str>) {
        self.settled(change);
        if change.adds()
            && let Some(adding) = &mut self.adding
        {
            adding.saving = false;
            adding.source = None;
            adding.refused = why.map(str::to_string);
        }
        self.revision += 1;
    }

    fn settled(&mut self, change: &LayoutChange) {
        if let Some(loaded) = self.loaded.get_mut(&change.layout.to_lowercase()) {
            loaded.unsaved = loaded.unsaved.saturating_sub(1);
            loaded.stamp = None;
        }
        self.looked = None;
    }

    // ---------- The model in the layout ----------

    /// Shows the open model's layout where the user is putting it.
    pub fn put_model(&mut self, set: impl FnOnce(&mut LayoutUse)) {
        let Some(mut use_) = self.model_use().cloned() else { return };
        set(&mut use_);
        self.model_moved = Some(use_);
        self.revision += 1;
    }

    /// Where the open model's layout was put, if that isn't saved yet.
    pub fn save_model(&mut self) -> Option<LayoutUse> {
        let moved = self.model_moved.as_mut()?;
        (moved.position.x, moved.position.y) = (rounded(moved.position.x), rounded(moved.position.y));
        moved.rotation_degrees = rounded(moved.rotation_degrees);
        let moved = moved.clone();
        if Some(&moved) == self.model.as_ref() {
            self.model_moved = None;
            return None;
        }
        Some(moved)
    }

    /// Putting it there was saved or refused.
    pub fn model_put(&mut self) {
        self.model_moved = None;
        self.revision += 1;
    }

    // ---------- Placing on the canvas ----------

    /// What is being placed by dragging it on the canvas.
    pub fn moving(&self) -> Option<&Moving> {
        self.moving.as_ref()
    }

    pub fn move_on_canvas(&mut self, moving: Option<Moving>) {
        self.moving = moving;
        self.held = None;
    }

    /// Moves what is being placed by so many metres on the canvas.
    pub fn move_by(&mut self, by: Point) {
        match self.moving.clone() {
            Some(Moving::Layout) => self.put_model(|use_| (use_.position.x, use_.position.y) = (use_.position.x + by.x, use_.position.y + by.y)),
            Some(Moving::Drawing(file)) => {
                let turned = self.selected().and_then(|name| self.use_of(name)).map_or(0.0, |use_| use_.rotation_degrees);
                let (sin, cos) = (-turned).to_radians().sin_cos();
                self.edit(&file, |drawing| {
                    drawing.position.x += by.x * cos - by.y * sin;
                    drawing.position.y += by.x * sin + by.y * cos;
                });
            }
            Some(Moving::Hall) | None => {}
        }
    }

    // ---------- Adding a drawing ----------

    /// Opens the dialog, for the selected layout or a new one.
    pub fn begin_adding(&mut self) {
        self.adding = Some(Adding { into: self.selected().map(str::to_string), scale: "1:1".to_string(), ..Adding::default() });
        self.list_read = None;
    }

    /// Chooses the DXF at `typed`, a path as the user gave it.
    pub fn choose_path(&mut self, typed: &str) {
        // Windows' "Copy as path" puts quotes around it.
        let typed = typed.trim().trim_matches('"').trim();
        let path = PathBuf::from(typed);
        let source = match self.root.as_ref().map(|root| root.place_of(&format!("{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}"))) {
            Some(there) if path.parent() == Some(&there) => Source::There(path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
            _ => Source::File(path.clone()),
        };
        let ending = path.extension().map(|ending| ending.to_string_lossy().to_lowercase());
        let refused = if typed.is_empty() {
            None
        } else if ending.as_deref() == Some("dwg") {
            Some("crabsim reads DXF files, not DWG ones. Save the drawing as DXF in the CAD program, in any version.".to_string())
        } else {
            drawing_file_problem(&source.name()).map(|why| format!("{}.", crate::status::capitalised(&why)))
        };
        let Some(adding) = &mut self.adding else { return };
        adding.typed = typed.to_string();
        adding.source = (refused.is_none() && !typed.is_empty()).then_some(source);
        adding.refused = refused;
        (adding.unit, adding.confirmed, adding.replace) = (None, false, false);
    }

    /// Chooses a DXF that is in the folder already.
    pub fn choose_there(&mut self, file: &str) {
        let Some(adding) = &mut self.adding else { return };
        adding.source = Some(Source::There(file.to_string()));
        adding.refused = None;
        (adding.unit, adding.confirmed, adding.replace) = (None, false, false);
    }

    fn adding_path(&self) -> Option<PathBuf> {
        Some(self.adding_at()?.place())
    }

    fn adding_at(&self) -> Option<At> {
        match self.adding.as_ref()?.source.as_ref()? {
            Source::File(path) => Some(At::on_disk(path)),
            Source::There(name) => Some(drawing_at(self.root.as_ref()?, name)),
        }
    }

    /// The DXFs in the folder that the layout being added to doesn't show.
    pub fn files_to_add(&self) -> Vec<&str> {
        let Some(Ok(listed)) = &self.listed else { return Vec::new() };
        let into = self.adding.as_ref().and_then(|adding| adding.into.as_deref());
        let shown = into.and_then(|into| self.loaded(into)).map(|loaded| loaded.shown.drawings.as_slice()).unwrap_or_default();
        listed.files.iter().map(String::as_str).filter(|file| !shown.iter().any(|drawing| same(&drawing.file, file))).collect()
    }

    /// What the DXF being added holds, once it is read.
    pub fn adding_contents(&self) -> Option<&Contents> {
        Some(&self.files.ready(&self.adding_path()?)?.contents)
    }

    /// Where adding stands. A file that can't be read goes back to choosing one.
    pub fn adding_step(&mut self) -> Option<Step> {
        let path = self.adding_path();
        let standing = path.as_ref().and_then(|path| self.files.standing(path)).map(|standing| match standing {
            Standing::Reading(since) => Err(Ok(since)),
            Standing::Failed(why) => Err(Err(why.to_string())),
            Standing::Ready(ready) => Ok(ready.contents.unit.is_some()),
        });
        let there = self.adding.as_ref().and_then(|adding| self.file_there(&adding.source.as_ref()?.name())).is_some();
        let adding = self.adding.as_mut()?;
        if adding.saving {
            return Some(Step::Saving);
        }
        let Some(source) = &adding.source else { return Some(Step::Choose) };
        let named = match standing {
            None => return Some(Step::Reading(Duration::ZERO)),
            Some(Err(Ok(since))) => return Some(Step::Reading(since)),
            Some(Err(Err(why))) => {
                adding.refused = Some(format!("{} can't be shown: {why}.", source.name()));
                adding.source = None;
                return Some(Step::Choose);
            }
            Some(Ok(named)) => named,
        };
        if matches!(source, Source::File(_)) && !adding.replace && there {
            return Some(Step::SameName);
        }
        if !named && !adding.confirmed {
            return Some(Step::Unit);
        }
        Some(Step::Add)
    }

    /// The size the drawing being added has with this unit and the scale typed, in metres.
    pub fn adding_size(&self, unit: LengthUnit) -> Option<[f64; 2]> {
        let scale = Scale::parse(&self.adding.as_ref()?.scale)?;
        Some(self.adding_contents()?.bounds?.size().map(|side| side * unit.metres() * scale.times()))
    }

    /// What adds the drawing, once `adding_step` says that nothing is left to ask. With `connect`
    /// the open model stands in the layout from then on, if it is a new one.
    pub fn add(&mut self, connect: bool) -> Option<LayoutChange> {
        let path = self.adding_path()?;
        let adding = self.adding.clone()?;
        let ready = self.files.ready(&path)?;
        if adding.confirmed || adding.replace {
            ready.answered();
        }
        let contents = ready.contents.clone();
        let source = adding.source.as_ref()?;
        // Windows takes names differing only in capitals for one file, so the one there keeps its own.
        let name = self.file_there(&source.name()).unwrap_or_else(|| source.name());
        let stem = name.clone();
        let stem = Path::new(&stem).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        let layout = adding.into.clone().unwrap_or_else(|| self.free_name(&stem));
        let shown = self.loaded(&layout).is_some_and(|loaded| loaded.shown.drawings.iter().any(|drawing| same(&drawing.file, &name)));
        let mut drawing = json!({ "file": name });
        if let Source::File(from) = source {
            drawing["from"] = json!(from.display().to_string());
            if adding.replace {
                drawing["replace"] = json!(true);
            }
        }
        if contents.unit.is_none() {
            drawing["unit"] = json!(adding.unit?.name());
            drawing["scale"] = json!(Scale::parse(&adding.scale)?.written());
        }
        // One the layout shows already keeps how it is set.
        if !shown {
            if let Some(corner) = contents.bounds.and_then(far_from_zero) {
                drawing["base_point"] = plan_point(corner);
            }
            let off: Vec<&str> = contents.layers.iter().filter(|layer| layer.off).map(|layer| layer.name.as_str()).collect();
            if !off.is_empty() {
                drawing["layers_off"] = json!(off);
            }
        }
        let input = json!({ "path": path_of(&layout), "drawings": [drawing] });
        let mut change = LayoutChange::new("set_layout", &layout, input, format!("Adding {name} to the layout {layout}"));
        change.copies = Some((path, name));
        change.connects = connect && adding.into.is_none();
        self.adding.as_mut()?.saving = true;
        Some(self.asks(change))
    }

    /// The drawing of this name in the folder, whatever its capitals.
    pub fn file_there(&self, name: &str) -> Option<String> {
        let listed = self.listed.as_ref()?.as_ref().ok()?;
        listed.files.iter().find(|file| same(file, name)).cloned()
    }

    /// A name for a new layout that none has yet.
    fn free_name(&self, wanted: &str) -> String {
        let wanted = if layout_name_problem(wanted).is_none() { wanted } else { "layout" };
        let taken = |name: &str| self.row(name).is_some() || self.loaded(name).is_some();
        (1..).map(|number| if number == 1 { wanted.to_string() } else { format!("{wanted} {number}") }).find(|name| !taken(name)).expect("some number is free")
    }
}

/// Where a point of the canvas lies in a layout, which stands under the model or shows alone.
pub fn in_layout(at: Point, stands: Option<&LayoutUse>) -> PlanPoint {
    let at = PlanPoint { x: at.x, y: at.y };
    stands.map_or(at, |stands| stands.in_layout(at))
}

/// Where the drawing's origin lies on the canvas; none without a unit.
fn placement(drawing: &Drawing, contents: &Contents, use_: Option<&LayoutUse>) -> Option<Placement> {
    let metres = drawing.unit.or(contents.unit)?.metres() * drawing.scale.times();
    let [x, y] = contents.origin;
    let at = drawing.in_layout(PlanPoint { x, y }, contents.unit)?;
    let at = use_.map_or(at, |use_| use_.in_model(at));
    Some(Placement { at: Point { x: at.x, y: at.y }, turn_degrees: drawing.rotation_degrees + use_.map_or(0.0, |use_| use_.rotation_degrees), metres })
}

/// The lower left corner of a drawing that lies farther from its zero than it is large, such as a
/// site plan in the country's coordinates.
fn far_from_zero(bounds: crabsim_dxf::Bounds) -> Option<PlanPoint> {
    let size = bounds.size();
    let far = (0..2).any(|axis| bounds.min[axis] > size[axis].max(size[1 - axis]) || -bounds.max[axis] > size[axis].max(size[1 - axis]));
    far.then(|| PlanPoint { x: rounded(bounds.min[0]), y: rounded(bounds.min[1]) })
}

/// To the thousandth, as readable in the file.
fn rounded(number: f64) -> f64 {
    (number * 1000.0).round() / 1000.0 + 0.0
}

fn plan_point(point: PlanPoint) -> Value {
    json!({ "x": point.x, "y": point.y })
}

/// A strength from 0 to 1 as a layout file writes it.
pub fn percent(strength: f64) -> String {
    format!("{}%", (strength * 100.0).round())
}

/// A size in metres in words, such as `76.3 x 57.2 m`, with as many digits as tell a hall from
/// another.
pub fn size_words(size: [f64; 2]) -> String {
    let largest = size[0].max(size[1]);
    let (over, unit) = if largest >= 10_000.0 { (1000.0, "km") } else if largest < 0.5 { (0.001, "mm") } else { (1.0, "m") };
    let digits = match largest / over {
        large if large >= 1000.0 => 0,
        large if large >= 10.0 => 1,
        _ => 2,
    };
    format!("{:.digits$} \u{d7} {:.digits$} {unit}", size[0] / over, size[1] / over)
}
