//! Reading a file's JSON into a `Model`, noting every problem with its shape as it goes rather than
//! stopping at the first. What can't be read is left at its default, and noted in `Broken`, so the
//! checks that follow don't report it a second time.

use crate::{Attributes, Bend, Direction, DistributionStrategy, MuValues, Segment, WeightedStrategy, WEIGHABLE, BUILT_IN_CLASSES, Class, Connection, Failures, Instance, Model, Problem, TimeDistribution, State, StateNotes, WorkStep, FORMAT_VERSION, OLDER_VERSIONS, escape};
use crate::form::*;
use crate::carrying::OLDER_NAME;
use crate::from_stages::Stages;
use crabsim::time::parse_time;
use crate::{exit_strategy_from_name, start_from_name, Capacity, Exits, ExitStrategy, Side, StartMode};
use crabsim::{Dimensions, Position, SimTime, Type};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// What couldn't be read, so the checks leave it alone.
#[derive(Debug, Default)]
pub(crate) struct Broken {
    /// Instances whose stream couldn't be read, given another one so the rest can be checked.
    pub streams: HashSet<usize>,
    /// Instances, by index, whose name couldn't be read.
    pub names: HashSet<usize>,
    /// Instances whose class couldn't be read.
    pub classes: HashSet<usize>,
    /// Attributes of instances that were there but couldn't be read.
    pub attributes: HashSet<(usize, &'static str)>,
    /// Connections, by index, whose `from` or `to` couldn't be read.
    pub connections: HashSet<usize>,
    /// Connections whose `exit` couldn't be read.
    pub exits: HashSet<usize>,
    /// Connections whose `entrance` couldn't be read.
    pub entrances: HashSet<usize>,
    /// Classes, by index, whose name couldn't be read.
    pub class_names: HashSet<usize>,
    /// Classes whose parent couldn't be read.
    pub class_parents: HashSet<usize>,
    /// Attributes of classes that were there but couldn't be read.
    pub class_attributes: HashSet<(usize, &'static str)>,
    /// Folders, by index, that weren't text.
    pub folders: HashSet<usize>,
    /// A library's code modules and moves, by index, that couldn't be read.
    pub code: HashSet<usize>,
    pub moves: HashSet<usize>,
    /// A layout's drawings, by index, whose file couldn't be read, and layers switched off, by
    /// drawing and place, that weren't text.
    pub drawing_files: HashSet<usize>,
    pub layers: HashSet<(usize, usize)>,
    /// What instances and classes give a name crabsim doesn't know that no value of an attribute of
    /// the user's own is, such as a list: each with whether it is an instance's, its place, the name
    /// and what it is given.
    pub own_values: Vec<(bool, usize, String, Value)>,
    /// Classes, by index, that declare their attributes under the name before ADR 0044.
    pub older_names: HashSet<usize>,
    /// Process times, by pointer, given as one line that reads a table's cell whatever holds, which a
    /// saved file has as `{"table": …}`.
    pub lines_of_tables: HashSet<String>,
    /// What of a layout's hall couldn't be read, by its pointer.
    pub hall: HashSet<String>,
    /// Enums, by name, whose words couldn't all be read.
    pub enums: HashSet<String>,
    /// How the stages of a file older than scenarios (ADR 0043) are checked, until they become
    /// scenarios.
    pub stages: Option<Stages>,
}

/// Why an observer in the first form, `{"code": …, "when": […]}`, isn't read: the table it would
/// be, with its own function on the attributes it watched.
fn first_form_message(fields: &Map<String, Value>) -> String {
    let call = fields.get("code").cloned().unwrap_or_else(|| serde_json::json!({ "function": "<module>.<function>", "with": {} }));
    let rows: Map<String, Value> = crate::observe::first_form_attributes(fields.get("when")).into_iter().map(|attribute| (attribute, call.clone())).collect();
    format!(
        "this observer is in its first form, `code` with `when`, which crabsim no longer reads: `on_change` is a table from each attribute it observes to the function it calls, such as {}. Each row calls at every change of its attribute, giving the function the old and new value as a `Change<T>` parameter; a state is an attribute of its own, yes or no (`failed`, `blocked`), and conditions such as `mus >= 3` are compared in the function. syntax on_change shows the form",
        Value::Object(rows)
    )
}

/// Reads a library file as far as it can, with every problem in its shape.
pub(crate) fn read_library(text: &str) -> (crate::library::Library, Vec<Problem>, Broken) {
    let mut reader = Reader::default();
    let library = match serde_json::from_str::<Value>(text) {
        Ok(value) => reader.library(&value),
        Err(error) => {
            reader.problem(String::new(), None, format!("this isn't JSON: {error}"));
            crate::library::Library::default()
        }
    };
    (library, reader.problems, reader.broken)
}

/// Reads a layout file as far as it can, with every problem in its shape.
pub(crate) fn read_layout(text: &str) -> (crate::Layout, Vec<Problem>, Broken) {
    let mut reader = Reader::default();
    let layout = match serde_json::from_str::<Value>(text) {
        Ok(value) => reader.layout(&value),
        Err(error) => {
            reader.problem(String::new(), None, format!("this isn't JSON: {error}"));
            crate::Layout::default()
        }
    };
    (layout, reader.problems, reader.broken)
}

pub(crate) fn read(text: &str) -> (Model, Vec<Problem>, Broken) {
    let mut reader = Reader::default();
    let model = match serde_json::from_str::<Value>(text) {
        Ok(value) => reader.model(&value),
        Err(error) => {
            reader.problem(String::new(), None, format!("this isn't JSON: {error}"));
            Model::default()
        }
    };
    (model, reader.problems, reader.broken)
}

/// An expectation's agreement in a file written before requests held drafts (ADR 0030, amended
/// on 2026-11-28): `proposed`, or `accepted` or `questioned`, which are agreed now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Older {
    Proposed,
    Agreed,
}

/// What a request held in a file written before requests held drafts.
#[derive(Debug, Clone, Default)]
struct OlderRequest {
    /// The expectations that checked it, by id.
    expectations: Vec<String>,
    /// The user accepted it with them.
    accepted: bool,
}

/// What an older file's request says, when an agent's proposed expectation listed by no request
/// becomes a request of its own.
pub const CONVERTED_REASON: &str = "proposed as expectations on their own, before an agent proposed only through requests";

/// Turns what a file of the older format version holds into requests with drafts, as the file
/// will be saved on its next change: a proposed line moves into the drafts of the first waiting request listing it, a
/// proposed line no such request lists into one request of the agent's own, `built` is dropped, a
/// questioned line is agreed again, its question left in the history, an accepted request is
/// accepted, with its agreed lines naming it and copied into its drafts as their record, and one
/// not accepted is waiting. A file of today's version is left as it is.
fn convert_older(expectations: Vec<(crate::Expectation, Option<Older>)>, requests: Vec<(crate::Request, Option<OlderRequest>)>) -> (Vec<crate::Expectation>, Vec<crate::Request>) {
    let older = expectations.iter().any(|(_, older)| older.is_some()) || requests.iter().any(|(_, older)| older.is_some());
    if !older {
        return (expectations.into_iter().map(|(expectation, _)| expectation).collect(), requests.into_iter().map(|(request, _)| request).collect());
    }
    let mut requests: Vec<(crate::Request, OlderRequest)> = requests
        .into_iter()
        .map(|(mut request, older)| {
            let older = older.unwrap_or_default();
            if older.accepted {
                request.state = crate::RequestState::Accepted;
            }
            (request, older)
        })
        .collect();
    let mut agreed = Vec::new();
    let mut orphans = Vec::new();
    for (mut expectation, older) in expectations {
        let listing = |accepted: bool| requests.iter().position(|(request, older)| (request.state == crate::RequestState::Accepted) == accepted && older.expectations.contains(&expectation.id));
        match older {
            Some(Older::Proposed) => match listing(false) {
                Some(at) => requests[at].0.drafts.push(crate::Draft::new(expectation)),
                None => orphans.push(expectation),
            },
            // An agreed line names the first accepted request listing it, whose record it is.
            _ => {
                if expectation.request.is_none()
                    && let Some(at) = listing(true)
                {
                    let request = &mut requests[at].0;
                    request.drafts.push(crate::Draft::new(expectation.clone()));
                    expectation.request = Some(request.id.clone());
                }
                agreed.push(expectation);
            }
        }
    }
    let mut requests: Vec<crate::Request> = requests.into_iter().map(|(request, _)| request).collect();
    if !orphans.is_empty() {
        let id = (1..).map(|n| format!("r{n}")).find(|id| !requests.iter().any(|request| &request.id == id)).expect("a free id");
        requests.push(crate::Request { id, reason: Some(CONVERTED_REASON.to_string()), drafts: orphans.into_iter().map(crate::Draft::new).collect(), ..crate::Request::default() });
    }
    (agreed, requests)
}

#[derive(Default)]
struct Reader {
    problems: Vec<Problem>,
    broken: Broken,
    /// The file is of format version 2, whose requests and expectations are converted.
    older: bool,
    /// The names of the enums it defines, read before the classes whose attributes name them.
    enums: Vec<String>,
}

/// Why a file with scenarios has no `stages`, `stage` or check settings on a line.
const NO_STAGE: &str = "since format version 4: a line names in `scenarios` those it counts in, and a scenario holds the length, warm-up and number of runs";

/// How pillars and an area kept clear are written.
const PILLARS_SAY: &str = "{\"size\": [0.5, 0.5], \"every\": [12, 12], \"from\": [12, 12], \"to\": [60, 36]} or {\"size\": [0.5, 0.5], \"at\": [30, 18]}";
const KEEP_CLEAR_SAY: &str = "{\"name\": \"Aisle\", \"area\": [[0, 30], [72, 30], [72, 34], [0, 34]]}";

impl Reader {
    fn problem(&mut self, pointer: String, name: Option<&str>, message: impl Into<String>) {
        self.problems.push(Problem { pointer, name: name.map(str::to_owned), message: message.into() });
    }

    /// The fields of an object, with a problem for each one not in `known`. `None` if it isn't one.
    /// Among attributes those are the user's own, checked once every class is read (`carrying`).
    fn object<'v>(&mut self, value: &'v Value, pointer: &str, name: Option<&str>, what: &str, known: &[&str]) -> Option<&'v Map<String, Value>> {
        let Some(fields) = value.as_object() else {
            self.problem(pointer.to_owned(), name, format!("{what} should be an object"));
            return None;
        };
        for key in fields.keys().filter(|key| !known.contains(&key.as_str())) {
            if what == "attributes" {
                continue;
            }
            let guess = crate::suggest::did_you_mean(key, known.iter().copied());
            self.problem(format!("{pointer}/{}", escape(key)), name, format!("unknown field `{key}` in {what}{guess}"));
        }
        Some(fields)
    }

    /// The enums a file defines (ADR 0044), each a list of words by its name.
    fn enums(&mut self, value: Option<&Value>) -> Vec<crate::Enum> {
        const SAY: &str = "`enums` names each enum with its words, such as {\"Colour\": [\"red\", \"blue\"]}";
        let fields = match value {
            None => return Vec::new(),
            Some(Value::Object(fields)) => fields,
            Some(_) => {
                self.problem("/enums".into(), None, SAY);
                return Vec::new();
            }
        };
        let mut enums = Vec::new();
        for (name, words) in fields {
            let pointer = format!("/enums/{}", escape(name));
            let read = match words {
                Value::Array(words) => words.iter().enumerate().map(|(place, word)| self.text(word, &format!("{pointer}/{place}"), None)).collect::<Vec<_>>().into_iter().collect(),
                _ => {
                    self.problem(pointer, None, SAY);
                    None
                }
            };
            // Kept without its words, so what is of it isn't said to be of no type.
            if read.is_none() {
                self.broken.enums.insert(name.clone());
            }
            self.enums.push(name.clone());
            enums.push(crate::Enum { name: name.clone(), words: read.unwrap_or_default(), library: None });
        }
        enums
    }

    /// The folders a file keeps (ADR 0040), each a path; one that isn't text left empty and noted.
    fn folders(&mut self, value: Option<&Value>) -> Vec<String> {
        match value {
            None => Vec::new(),
            Some(Value::Array(folders)) => folders
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    self.text(value, &format!("/folders/{index}"), None).unwrap_or_else(|| {
                        self.broken.folders.insert(index);
                        String::new()
                    })
                })
                .collect(),
            Some(_) => {
                self.problem("/folders".into(), None, "`folders` should be a list of folders' paths, such as [\"Welding/Robots\"]");
                Vec::new()
            }
        }
    }

    /// A library file (ADR 0040, spec issue 339, PR M2): its classes read as a model file's are.
    fn library(&mut self, value: &Value) -> crate::library::Library {
        use crate::library::{Library, Move, LIBRARY_FORMAT_VERSION, OLDER_LIBRARY_FORMAT_VERSION};
        let mut library = Library::default();
        let Some(fields) = self.object(value, "", None, "a library file", &LIBRARY_TOP_LEVEL) else {
            return library;
        };
        match fields.get("format_version") {
            None => self.problem(String::new(), None, format!("`format_version` is missing: this crabsim reads library files of version {LIBRARY_FORMAT_VERSION}")),
            Some(version) if matches!(version.as_u64(), Some(LIBRARY_FORMAT_VERSION | OLDER_LIBRARY_FORMAT_VERSION)) => {}
            Some(version) => self.problem(
                "/format_version".into(),
                None,
                format!("library file format version {version} isn't supported: this crabsim reads version {LIBRARY_FORMAT_VERSION}, and version {OLDER_LIBRARY_FORMAT_VERSION}, which it saves as {LIBRARY_FORMAT_VERSION}"),
            ),
        }
        library.schema = fields.get("$schema").and_then(|value| self.text(value, "/$schema", None));
        match fields.get("name").map(Value::as_str) {
            None => self.problem(String::new(), None, "`name` is missing: the library's name, such as \"conveyors\""),
            Some(Some(name)) if crate::is_library_name(name) => library.name = name.to_owned(),
            Some(_) => self.problem("/name".into(), None, "a library's name is lowercase letters, digits and underscores, starting with a letter, such as \"conveyors\""),
        }
        match fields.get("version") {
            None => self.problem(String::new(), None, "`version` is missing: the library's version, a whole number from 1"),
            Some(version) => match version.as_u64().filter(|version| (1..=u64::from(u32::MAX)).contains(version)) {
                Some(version) => library.version = version as u32,
                None => self.problem("/version".into(), None, "a library's version is a whole number from 1"),
            },
        }
        library.id = fields.get("id").and_then(|value| match value.as_str() {
            Some(id) if crate::library::is_library_id(id) => Some(id.to_owned()),
            _ => {
                self.problem("/id".into(), None, "a library's id is 32 hexadecimal digits, in lowercase, that crabsim gives it: leave it as it was, the same in every version");
                None
            }
        });
        library.description = fields.get("description").and_then(|value| self.text(value, "/description", None));
        library.crabsim = fields.get("crabsim").and_then(|value| self.text(value, "/crabsim", None));
        if let Some(value) = fields.get("libraries") {
            library.libraries = self.libraries(value, false).0;
        }
        library.enums = self.enums(fields.get("enums"));
        library.folders = self.folders(fields.get("folders"));
        library.classes = match fields.get("classes") {
            None => Vec::new(),
            Some(Value::Array(classes)) => classes.iter().enumerate().map(|(index, value)| self.class(index, value)).collect(),
            Some(_) => {
                self.problem("/classes".into(), None, "`classes` should be a list");
                Vec::new()
            }
        };
        library.code = match fields.get("code") {
            None => Vec::new(),
            Some(Value::Array(modules)) => modules
                .iter()
                .enumerate()
                .map(|(index, value)| match value.as_str() {
                    Some(module) if crate::is_library_name(module) => module.to_owned(),
                    _ => {
                        self.problem(format!("/code/{index}"), None, "a code module's name is lowercase letters, digits and `_`, starting with a letter, such as \"routing\"");
                        self.broken.code.insert(index);
                        String::new()
                    }
                })
                .collect(),
            Some(_) => {
                self.problem("/code".into(), None, "`code` should be a list of the library's code modules, such as [\"routing\"]");
                Vec::new()
            }
        };
        library.moves = match fields.get("moves") {
            None => Vec::new(),
            Some(Value::Array(moves)) => moves
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let pointer = format!("/moves/{index}");
                    let Some(fields) = self.object(value, &pointer, None, "a move", &MOVE) else {
                        self.broken.moves.insert(index);
                        return Move::default();
                    };
                    let mut end = |key: &str| match fields.get(key).map(Value::as_str) {
                        Some(Some(path)) => Some(path.to_owned()),
                        Some(None) => {
                            self.problem(format!("{pointer}/{key}"), None, "this should be a class's path");
                            None
                        }
                        None => {
                            self.problem(pointer.clone(), None, format!("`{key}` is missing: a move says the class's path `from` the version before and `to` in this one"));
                            None
                        }
                    };
                    let (from, to) = (end("from"), end("to"));
                    match (from, to) {
                        (Some(from), Some(to)) => Move { from, to },
                        _ => {
                            self.broken.moves.insert(index);
                            Move::default()
                        }
                    }
                })
                .collect(),
            Some(_) => {
                self.problem("/moves".into(), None, "`moves` should be a list of the classes moved or renamed since the version before, such as [{\"from\": \"Arm\", \"to\": \"Robots/Arm\"}]");
                Vec::new()
            }
        };
        library
    }

    /// A layout file (ADR 0046).
    fn layout(&mut self, value: &Value) -> crate::Layout {
        use crate::layout::LAYOUT_VERSION;
        if value.get("format_version").is_some() && !crate::is_layout(value) {
            self.problem(String::new(), None, "this is a model or library file, not a layout: a layout has a `layout_version`");
            return crate::Layout::default();
        }
        let Some(fields) = self.object(value, "", None, "a layout file", &LAYOUT_TOP_LEVEL) else {
            return crate::Layout::default();
        };
        match fields.get("layout_version") {
            None => self.problem(String::new(), None, format!("`layout_version` is missing: this crabsim reads layouts of version {LAYOUT_VERSION}")),
            Some(version) if version.as_u64() == Some(LAYOUT_VERSION) => {}
            Some(version) => self.problem("/layout_version".into(), None, format!("layout version {version} isn't supported: this crabsim reads version {LAYOUT_VERSION}")),
        }
        let schema = fields.get("$schema").and_then(|value| self.text(value, "/$schema", None));
        let description = fields.get("description").and_then(|value| self.text(value, "/description", None));
        let drawings = match fields.get("drawings") {
            None => Vec::new(),
            Some(Value::Array(drawings)) => drawings.iter().enumerate().map(|(index, value)| self.drawing(index, value)).collect(),
            Some(_) => {
                self.problem("/drawings".into(), None, "`drawings` should be a list, such as [{\"file\": \"hall 3.dxf\"}]");
                Vec::new()
            }
        };
        let hall = fields.get("hall").map(|value| self.hall(value)).unwrap_or_default();
        crate::Layout { schema, description, drawings, hall }
    }

    /// A layout's hall. What of it can't be read goes into `broken.hall`, and a list keeps a place
    /// for each of its entries.
    fn hall(&mut self, value: &Value) -> crate::Hall {
        let mut hall = crate::Hall::default();
        let Some(fields) = self.object(value, "/hall", None, "a layout's hall", &HALL) else { return hall };
        if let Some(value) = fields.get("outline") {
            hall.outline = self.corners(value, "/hall/outline", None, "`outline`");
        }
        hall.wall_height = self.hall_length(fields, "wall_height", "/hall", None);
        hall.clearance = self.hall_length(fields, "clearance", "/hall", None).unwrap_or(0.0);
        match fields.get("pillars") {
            None => {}
            Some(Value::Array(pillars)) => hall.pillars = pillars.iter().enumerate().map(|(index, value)| self.pillars(value, &format!("/hall/pillars/{index}"))).collect(),
            Some(_) => self.problem("/hall/pillars".into(), None, format!("`pillars` should be a list, such as [{PILLARS_SAY}]")),
        }
        match fields.get("keep_clear") {
            None => {}
            Some(Value::Array(areas)) => hall.keep_clear = areas.iter().enumerate().map(|(index, value)| self.keep_clear(value, &format!("/hall/keep_clear/{index}"))).collect(),
            Some(_) => self.problem("/hall/keep_clear".into(), None, format!("`keep_clear` should be a list, such as [{KEEP_CLEAR_SAY}]")),
        }
        hall
    }

    /// Pillars of one size: one of them, or a grid.
    fn pillars(&mut self, value: &Value, pointer: &str) -> crate::hall::Pillars {
        use crate::hall::{PillarPlace, Pillars};
        let read = (|| {
            let fields = self.object(value, pointer, None, "pillars", &PILLARS)?;
            let size = match fields.get("size") {
                None => {
                    self.problem(pointer.to_owned(), None, "`size` is missing: how thick a pillar is along x and y in metres, such as [0.5, 0.5]. Ask for it, or write in the layout's `description` what is assumed");
                    None
                }
                Some(value) => self.pair(value, &format!("{pointer}/size"), None, "a pillar's size", "[0.5, 0.5]"),
            };
            let grid: Vec<&str> = ["every", "from", "to"].into_iter().filter(|key| fields.contains_key(*key)).collect();
            let place = match (fields.get("at"), grid.len()) {
                (Some(value), 0) => self.pair(value, &format!("{pointer}/at"), None, "a pillar's place", "[12, 24]").map(PillarPlace::At),
                (None, 3) => {
                    let mut read = |key: &str, what: &str| self.pair(&fields[key], &format!("{pointer}/{key}"), None, what, "[12, 12]");
                    let (every, from, to) = (read("every", "the distance between pillars"), read("from", "the first pillar's place"), read("to", "the last pillar's place"));
                    every.zip(from).zip(to).map(|((every, from), to)| PillarPlace::Grid { every, from, to })
                }
                _ => {
                    self.problem(pointer.to_owned(), None, format!("one pillar has its place in `at`, and a grid has `every`, `from` and `to`, such as {PILLARS_SAY}"));
                    None
                }
            };
            let height = self.hall_length(fields, "height", pointer, None);
            Some(Pillars { size: size?, place: place?, height })
        })();
        read.unwrap_or_else(|| {
            self.broken.hall.insert(pointer.to_owned());
            Pillars { size: Default::default(), place: PillarPlace::At(Default::default()), height: None }
        })
    }

    fn keep_clear(&mut self, value: &Value, pointer: &str) -> crate::hall::KeepClear {
        let mut area = crate::hall::KeepClear { name: String::new(), area: Vec::new(), up_to: None };
        let name = value.get("name").and_then(Value::as_str);
        let Some(fields) = self.object(value, pointer, name, "an area kept clear", &KEEP_CLEAR) else {
            self.broken.hall.extend(["name", "area"].map(|key| format!("{pointer}/{key}")));
            return area;
        };
        for (key, missing) in [("name", "such as \"Aisle\""), ("area", "its corners in order, such as [[0, 30], [72, 30], [72, 34], [0, 34]]")] {
            if !fields.contains_key(key) {
                self.problem(pointer.to_owned(), name, format!("`{key}` is missing: {missing}"));
                self.broken.hall.insert(format!("{pointer}/{key}"));
            }
        }
        if let Some(value) = fields.get("name") {
            match self.text(value, &format!("{pointer}/name"), None) {
                Some(name) => area.name = name,
                None => drop(self.broken.hall.insert(format!("{pointer}/name"))),
            }
        }
        if let Some(value) = fields.get("area") {
            area.area = self.corners(value, &format!("{pointer}/area"), name, "`area`");
        }
        area.up_to = self.hall_length(fields, "up_to", pointer, name);
        area
    }

    /// A length of the hall that may be left out.
    fn hall_length(&mut self, fields: &Map<String, Value>, key: &str, pointer: &str, name: Option<&str>) -> Option<f64> {
        self.measure(&Type::Length, fields.get(key)?, &format!("{pointer}/{key}"), name)
    }

    /// A polygon's corners, `[[0, 0], [72, 0], [72, 48], [0, 48]]`. One that ends where it began,
    /// as many programs write them, is read without its last corner. Empty and in `broken.hall`
    /// if a corner can't be read.
    fn corners(&mut self, value: &Value, pointer: &str, name: Option<&str>, what: &str) -> Vec<crate::layout::Point> {
        let read = match value {
            Value::Array(corners) => {
                // Every one is read, for every problem.
                let read: Vec<_> = corners.iter().enumerate().map(|(index, corner)| self.pair(corner, &format!("{pointer}/{index}"), name, "a corner", "[72, 48]")).collect();
                read.into_iter().collect::<Option<Vec<_>>>()
            }
            _ => {
                self.problem(pointer.to_owned(), name, format!("{what} should be a list of its corners in order, such as [[0, 0], [72, 0], [72, 48], [0, 48]]"));
                None
            }
        };
        let Some(mut corners) = read else {
            self.broken.hall.insert(pointer.to_owned());
            return Vec::new();
        };
        if corners.len() > 3 && corners.first() == corners.last() {
            corners.pop();
        }
        corners
    }

    /// Two lengths along x and y, `[12, 24]`.
    fn pair(&mut self, value: &Value, pointer: &str, name: Option<&str>, what: &str, example: &str) -> Option<crate::layout::Point> {
        let Some([x, y]) = value.as_array().map(Vec::as_slice) else {
            self.problem(pointer.to_owned(), name, format!("{what} is two lengths, along x and along y, such as {example}"));
            return None;
        };
        let x = self.measure(&Type::Length, x, &format!("{pointer}/0"), name);
        let y = self.measure(&Type::Length, y, &format!("{pointer}/1"), name);
        Some(crate::layout::Point { x: x?, y: y? })
    }

    fn drawing(&mut self, index: usize, value: &Value) -> crate::Drawing {
        use crate::layout::{LengthUnit, Scale};
        let pointer = format!("/drawings/{index}");
        let mut drawing = crate::Drawing::new("");
        let file = value.get("file").and_then(Value::as_str);
        let Some(fields) = self.object(value, &pointer, file, "a drawing", &DRAWING) else {
            self.broken.drawing_files.insert(index);
            return drawing;
        };
        match fields.get("file") {
            None => self.problem(pointer.clone(), None, "`file` is missing: the DXF file's name in `layouts/drawings/`, such as \"hall 3.dxf\""),
            Some(value) => drawing.file = self.text(value, &format!("{pointer}/file"), None).unwrap_or_default(),
        }
        if file.is_none() {
            self.broken.drawing_files.insert(index);
        }
        if let Some(value) = fields.get("unit") {
            drawing.unit = value.as_str().and_then(LengthUnit::from_name);
            if drawing.unit.is_none() {
                let names: Vec<String> = LengthUnit::ALL.iter().map(|unit| format!("\"{}\"", unit.name())).collect();
                self.problem(format!("{pointer}/unit"), file, format!("{value} is not a drawing's unit: use {}, or leave `unit` out for the one the DXF names", names.join(", ")));
            }
        }
        if let Some(value) = fields.get("scale") {
            match value.as_str().and_then(Scale::parse) {
                Some(scale) => drawing.scale = scale,
                None => self.problem(format!("{pointer}/scale"), file, format!("{value} is not a scale: write what is drawn and what that is in the hall, such as \"1:100\"")),
            }
        }
        if let Some(value) = fields.get("base_point") {
            drawing.base_point = self.point(&Type::Float, value, &format!("{pointer}/base_point"), file, "a drawing's base point").unwrap_or_default();
        }
        (drawing.position, drawing.rotation_degrees) = self.placed(fields, &pointer, file);
        if let Some(value) = fields.get("strength") {
            drawing.strength = self.measure(&Type::Share, value, &format!("{pointer}/strength"), file).unwrap_or(1.0);
        }
        match fields.get("layers_off") {
            None => {}
            Some(Value::Array(layers)) => {
                for (place, value) in layers.iter().enumerate() {
                    let layer = self.text(value, &format!("{pointer}/layers_off/{place}"), file);
                    if layer.is_none() {
                        self.broken.layers.insert((index, place));
                    }
                    drawing.layers_off.push(layer.unwrap_or_default());
                }
            }
            Some(_) => self.problem(format!("{pointer}/layers_off"), file, "`layers_off` should be a list of the drawing's layers that don't show, such as [\"Dimensions\"]"),
        }
        drawing
    }

    /// The layout a model stands in. `None` without a name, whatever else it says.
    fn layout_use(&mut self, value: &Value) -> Option<crate::LayoutUse> {
        const SAY: &str = "`layout` names the layout the model stands in, such as {\"name\": \"hall 3\"}, with its `position` and `rotation_degrees` where it isn't at the model's zero";
        if !value.is_object() {
            self.problem("/layout".into(), None, SAY);
            return None;
        }
        let fields = self.object(value, "/layout", None, "a model's layout", &LAYOUT_USE)?;
        let name = match fields.get("name") {
            None => {
                self.problem("/layout".into(), None, format!("`name` is missing: {SAY}"));
                None
            }
            Some(value) => self.text(value, "/layout/name", None),
        };
        let (position, rotation_degrees) = self.placed(fields, "/layout", None);
        Some(crate::LayoutUse { name: name?, position, rotation_degrees })
    }

    /// Where a layout or a drawing lies: its `position` and `rotation_degrees`, 0 when left out.
    fn placed(&mut self, fields: &Map<String, Value>, pointer: &str, name: Option<&str>) -> (crate::layout::Point, f64) {
        let position = fields.get("position").and_then(|value| self.point(&Type::Length, value, &format!("{pointer}/position"), name, "a position seen from above"));
        let rotation = fields.get("rotation_degrees").and_then(|value| self.measure(&Type::Angle, value, &format!("{pointer}/rotation_degrees"), name));
        (position.unwrap_or_default(), rotation.unwrap_or_default())
    }

    /// A point seen from above, its coordinates of type `kind`.
    fn point(&mut self, kind: &Type, value: &Value, pointer: &str, name: Option<&str>, what: &str) -> Option<crate::layout::Point> {
        let fields = self.object(value, pointer, name, what, &POINT)?;
        let x = self.number(kind, fields, "x", pointer, name);
        let y = self.number(kind, fields, "y", pointer, name);
        Some(crate::layout::Point { x: x?, y: y? })
    }

    fn model(&mut self, value: &Value) -> Model {
        if crate::is_layout(value) && value.get("format_version").is_none() {
            self.problem(String::new(), None, "this is a layout, not a model: a model names the layout it stands in, such as \"layout\": {\"name\": \"hall 3\"}");
            return Model::default();
        }
        let Some(fields) = self.object(value, "", None, "a model file", &TOP_LEVEL) else {
            return Model::default();
        };
        match fields.get("format_version") {
            None => {
                self.problem(String::new(), None, format!("`format_version` is missing: this crabsim reads version {FORMAT_VERSION}"));
                // Lines written before scenarios would each be a problem of their own.
                let older_line = |line: &Value| line.get("scenarios").is_none();
                if !fields.contains_key("scenarios") && (fields.contains_key("stages") || fields.get("expectations").and_then(Value::as_array).is_some_and(|lines| lines.iter().any(older_line))) {
                    self.broken.stages = Some(Stages::default());
                }
            }
            Some(version) if version.as_u64() == Some(FORMAT_VERSION) => {}
            Some(version) if version.as_u64().is_some_and(|version| OLDER_VERSIONS.contains(&version)) => {
                self.older = version.as_u64() == Some(2);
                // Before scenarios. Version 4 is this one but for how it writes shares and types,
                // both of which are read either way.
                self.broken.stages = matches!(version.as_u64(), Some(2 | 3)).then(Stages::default);
            }
            // Nothing else is read: every instance's successors would be a problem of its own.
            Some(version) if version.as_u64() == Some(1) => {
                self.problem(
                    "/format_version".into(),
                    None,
                    "format version 1 isn't read any more: since version 2, connections are their own list beside the instances, each with `from`, `to`, its `exit` and its `entrance`, instead of each instance's `successors`. model_file_format shows the format".to_string(),
                );
                return Model::default();
            }
            Some(version) => self.problem(
                "/format_version".into(),
                None,
                format!("format version {version} isn't supported: this crabsim reads version {FORMAT_VERSION}, and versions 2 to 4, which it saves as {FORMAT_VERSION}"),
            ),
        }
        let schema = fields.get("$schema").and_then(|value| self.text(value, "/$schema", None));
        let description = fields.get("description").and_then(|value| self.text(value, "/description", None));
        let layout = fields.get("layout").and_then(|value| self.layout_use(value));
        let enums = self.enums(fields.get("enums"));
        let classes = match fields.get("classes") {
            None => Vec::new(),
            Some(Value::Array(classes)) => classes.iter().enumerate().map(|(index, value)| self.class(index, value)).collect(),
            Some(_) => {
                self.problem("/classes".into(), None, "`classes` should be a list");
                Vec::new()
            }
        };
        let folders = self.folders(fields.get("folders"));
        let instances = match fields.get("instances") {
            None => {
                self.problem(String::new(), None, "`instances` is missing");
                Vec::new()
            }
            Some(Value::Array(instances)) => instances.iter().enumerate().map(|(index, value)| self.instance(index, value)).collect(),
            Some(_) => {
                self.problem("/instances".into(), None, "`instances` should be a list");
                Vec::new()
            }
        };
        let connections = match fields.get("connections") {
            None => Vec::new(),
            Some(Value::Array(connections)) => connections.iter().enumerate().map(|(index, value)| self.connection(index, value)).collect(),
            Some(_) => {
                self.problem("/connections".into(), None, "`connections` should be a list");
                Vec::new()
            }
        };
        let hooks = match fields.get("hooks") {
            None => crate::ModelHooks::default(),
            Some(value) => self.model_hooks(value),
        };
        let expectations: Vec<(crate::Expectation, Option<Older>)> = match fields.get("expectations") {
            None => Vec::new(),
            Some(Value::Array(expectations)) => expectations.iter().enumerate().map(|(index, value)| self.expectation(index, value)).collect(),
            Some(_) => {
                self.problem("/expectations".into(), None, "`expectations` should be a list");
                Vec::new()
            }
        };
        let requests: Vec<(crate::Request, Option<OlderRequest>)> = match fields.get("requests") {
            None => Vec::new(),
            Some(Value::Array(requests)) => requests.iter().enumerate().map(|(index, value)| self.request(index, value)).collect(),
            Some(_) => {
                self.problem("/requests".into(), None, "`requests` should be a list");
                Vec::new()
            }
        };
        let (expectations, requests) = convert_older(expectations, requests);
        let mut scenarios = Vec::new();
        match fields.get("scenarios") {
            None => {}
            Some(_) if self.broken.stages.is_some() => self.no_scenarios("", None),
            Some(Value::Array(list)) => {
                for (index, value) in list.iter().enumerate() {
                    scenarios.push(self.scenario(value, &format!("/scenarios/{index}"), &SCENARIO[..6]).unwrap_or_default());
                }
            }
            Some(_) => self.problem("/scenarios".into(), None, "`scenarios` should be a list"),
        }
        match (fields.get("stages"), self.broken.stages) {
            (None, _) => {}
            (Some(_), None) => self.problem("/stages".into(), None, format!("there are no `stages` {NO_STAGE}")),
            (Some(value), Some(mut stages)) => {
                if let Some(fields) = self.object(value, "/stages", None, "`stages`", &STAGES) {
                    for (stage, run) in STAGES.into_iter().zip([&mut stages.verification, &mut stages.validation]) {
                        let Some(value) = fields.get(stage) else { continue };
                        let pointer = format!("/stages/{stage}");
                        if let Some(settings) = self.object(value, &pointer, None, "a stage's settings", &RUN_SETTINGS) {
                            *run = self.run_settings(settings, &pointer, None);
                            self.run_problems(run, &pointer, None);
                        }
                    }
                }
                self.broken.stages = Some(stages);
            }
        }
        let (libraries, version_choices) = match fields.get("libraries") {
            None => Default::default(),
            Some(value) => self.libraries(value, true),
        };
        let mut texts_replaced = std::collections::BTreeMap::new();
        match fields.get("texts_replaced") {
            None => {}
            Some(Value::Object(by_attribute)) => {
                for attribute in by_attribute.keys() {
                    let texts = self.names(by_attribute, attribute, "/texts_replaced", None).unwrap_or_default();
                    texts_replaced.insert(attribute.clone(), texts.into_iter().collect());
                }
            }
            Some(_) => self.problem("/texts_replaced".to_owned(), None, "`texts_replaced` should be an object: each attribute's name with a list of texts"),
        }
        Model { schema, description, layout, enums, classes, folders, instances, connections, hooks, libraries, expectations, requests, scenarios, linked: Vec::new(), version_choices, meetings: Vec::new(), texts_replaced }
    }

    /// Notes that a file of this version has no `scenarios`, given at `pointer`.
    fn no_scenarios(&mut self, pointer: &str, name: Option<&str>) {
        self.problem(format!("{pointer}/scenarios"), name, "`scenarios` came with format version 4, and this file says it is an older one");
    }

    /// One scenario (ADR 0043), with the fields in `known`. A row that can't be read is left out,
    /// its problem noted.
    fn scenario(&mut self, value: &Value, pointer: &str, known: &[&str]) -> Option<crate::Scenario> {
        let fields = self.object(value, pointer, None, "a scenario", known)?;
        let mut scenario = crate::Scenario::default();
        let name = fields.get("name").and_then(Value::as_str);
        // A missing name is left empty, which the checks report.
        if let Some(value) = fields.get("name") {
            scenario.name = self.text(value, &format!("{pointer}/name"), None).unwrap_or_default();
        }
        scenario.run = self.run_settings(fields, pointer, name);
        scenario.runs_by_itself = fields.get("runs_by_itself").and_then(|value| self.yes_or_no(value, &format!("{pointer}/runs_by_itself"), name));
        match fields.get("changes") {
            None => {}
            Some(Value::Array(rows)) => {
                for (row, value) in rows.iter().enumerate() {
                    scenario.changes.extend(self.changed_value(value, &format!("{pointer}/changes/{row}"), name));
                }
            }
            Some(_) => self.problem(format!("{pointer}/changes"), name, "`changes` should be a list of rows, such as [{\"classes\": [\"Conveyor\"], \"attribute\": \"speed\", \"value\": \"-10%\"}]"),
        }
        Some(scenario)
    }

    /// One row of a scenario: which objects have which attribute at which value there.
    fn changed_value(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::ChangedValue> {
        let fields = self.object(value, pointer, name, "a changed value", &CHANGE)?;
        let all = fields.get("all").map_or(Some(false), |value| self.yes_or_no(value, &format!("{pointer}/all"), name));
        let objects = self.names(fields, "objects", pointer, name);
        let classes = self.names(fields, "classes", pointer, name);
        let except = match fields.get("except") {
            None => Some(crate::Except::default()),
            Some(value) => {
                let at = format!("{pointer}/except");
                self.object(value, &at, name, "a row's `except`", &EXCEPT).and_then(|fields| {
                    let objects = self.names(fields, "objects", &at, name);
                    let classes = self.names(fields, "classes", &at, name);
                    Some(crate::Except { objects: objects?, classes: classes? })
                })
            }
        };
        let attribute = match fields.get("attribute") {
            None => {
                self.problem(pointer.to_owned(), name, "`attribute` is missing: what the row changes, such as `speed`, `process_time` or `breakdowns`");
                None
            }
            Some(value) => {
                let at = format!("{pointer}/attribute");
                self.text(value, &at, name).and_then(|text| crate::Changeable::named(&text).map_err(|message| self.problem(at, name, message)).ok())
            }
        };
        let profile = match fields.get("profile") {
            None => Some(None),
            Some(value) => self.text(value, &format!("{pointer}/profile"), name).map(Some),
        };
        let new = match (fields.get("value"), &attribute) {
            (None, _) => {
                self.problem(pointer.to_owned(), name, "`value` is missing: a fixed value, such as \"45s\", or one relative to each object's own, such as \"-10%\"");
                None
            }
            (Some(value), Some(attribute)) => attribute.read(value).map_err(|message| self.problem(format!("{pointer}/value"), name, message)).ok(),
            (Some(_), None) => None,
        };
        Some(crate::ChangedValue { all: all?, objects: objects?, classes: classes?, except: except?, attribute: attribute?, profile: profile?, value: new? })
    }

    /// The list of names `key` holds, empty when it is left out. `None` if any can't be read.
    fn names(&mut self, fields: &Map<String, Value>, key: &str, pointer: &str, name: Option<&str>) -> Option<Vec<String>> {
        match fields.get(key) {
            None => Some(Vec::new()),
            Some(Value::Array(names)) => {
                let read: Vec<Option<String>> = names.iter().enumerate().map(|(place, value)| self.text(value, &format!("{pointer}/{key}/{place}"), name)).collect();
                read.into_iter().collect()
            }
            Some(_) => {
                self.problem(format!("{pointer}/{key}"), name, format!("`{key}` should be a list of names"));
                None
            }
        }
    }

    /// The scenarios a line names, in a file that has them.
    fn scenarios_named(&mut self, fields: &Map<String, Value>, pointer: &str, name: Option<&str>) -> Vec<String> {
        if fields.contains_key("scenarios") && self.broken.stages.is_some() {
            self.no_scenarios(pointer, name);
            return Vec::new();
        }
        self.names(fields, "scenarios", pointer, name).unwrap_or_default()
    }

    /// A scenario a request proposes: a scenario, possibly naming the one it `replaces`, or a
    /// removal, `removes` alone.
    fn scenario_draft(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::ScenarioDraft> {
        if let Some(removes) = value.get("removes") {
            let fields = self.object(value, pointer, name, "a proposed scenario", &SCENARIO)?;
            let removes = self.text(removes, &format!("{pointer}/removes"), name)?;
            if fields.len() > 1 {
                self.problem(pointer.to_owned(), name, "a request that removes a scenario has `removes` alone: to change the scenario, give its new version with `replaces`");
            }
            return Some(crate::ScenarioDraft { scenario: None, replaces: Some(removes) });
        }
        let scenario = self.scenario(value, pointer, &SCENARIO)?;
        let replaces = value.get("replaces").and_then(|value| self.text(value, &format!("{pointer}/replaces"), name));
        Some(crate::ScenarioDraft { scenario: Some(scenario), replaces })
    }

    /// What is wrong with how a stage or a line of one was checked, a file with scenarios having
    /// neither once it is read.
    fn run_problems(&mut self, run: &crate::RunSettings, pointer: &str, name: Option<&str>) {
        crate::agree::run_problems(run, &mut |at, message| self.problem(format!("{pointer}{at}"), name, message));
    }

    /// How a check runs: its length, warm-up and observations, each optional.
    fn run_settings(&mut self, fields: &Map<String, Value>, pointer: &str, name: Option<&str>) -> crate::RunSettings {
        let mut run = crate::RunSettings::default();
        if let Some(value) = fields.get("length") {
            run.length = self.time(value, &format!("{pointer}/length"), name);
        }
        if let Some(value) = fields.get("warm_up") {
            run.warm_up = self.time(value, &format!("{pointer}/warm_up"), name);
        }
        if let Some(value) = fields.get("observations") {
            run.observations = self.count(value, &format!("{pointer}/observations"), name).map(|count| count.min(u64::from(u32::MAX)) as u32);
        }
        run
    }

    /// One request (ADR 0030): its origin, its agent, a restatement, its drafts, its thread and
    /// its state, and what an older file's request held instead, to convert it.
    fn request(&mut self, index: usize, value: &Value) -> (crate::Request, Option<OlderRequest>) {
        let pointer = format!("/requests/{index}");
        let mut request = crate::Request::default();
        let Some(fields) = self.object(value, &pointer, None, "a request", &REQUEST) else {
            return (request, None);
        };
        let id = fields.get("id").and_then(|value| value.as_str()).map(str::to_owned);
        let name = id.as_deref();
        if let Some(value) = fields.get("id") {
            request.id = self.text(value, &format!("{pointer}/id"), name).unwrap_or_default();
        }
        for key in ["words", "reason", "agent", "restatement"] {
            let text = fields.get(key).and_then(|value| self.text(value, &format!("{pointer}/{key}"), name));
            match key {
                "words" => request.words = text,
                "reason" => request.reason = text,
                "agent" => request.agent = text,
                _ => request.restatement = text,
            }
        }
        match fields.get("scenarios") {
            None => {}
            Some(_) if self.broken.stages.is_some() => self.no_scenarios(&pointer, name),
            Some(Value::Array(scenarios)) => {
                for (place, value) in scenarios.iter().enumerate() {
                    request.scenarios.extend(self.scenario_draft(&format!("{pointer}/scenarios/{place}"), value, name));
                }
            }
            Some(_) => self.problem(format!("{pointer}/scenarios"), name, "a request's `scenarios` should be a list of scenarios"),
        }
        // An answered request's drafts are its record, which may be from before scenarios.
        let record = matches!(fields.get("state").and_then(Value::as_str), Some("accepted" | "declined"));
        match fields.get("drafts") {
            None => {}
            Some(Value::Array(drafts)) => {
                for (place, value) in drafts.iter().enumerate() {
                    if let Some(draft) = self.draft(&format!("{pointer}/drafts/{place}"), value, name, record) {
                        request.drafts.push(draft);
                    }
                }
            }
            Some(_) => self.problem(format!("{pointer}/drafts"), name, "`drafts` should be a list of draft lines"),
        }
        if let Some(value) = fields.get("publish") {
            request.publish = self.publish(&format!("{pointer}/publish"), value, name);
        }
        if let Some(value) = fields.get("use_library") {
            request.use_library = self.use_library(&format!("{pointer}/use_library"), value, name);
        }
        if let Some(value) = fields.get("grant") {
            request.grant = self.grant(&format!("{pointer}/grant"), value, name);
        }
        if let Some(value) = fields.get("import_library") {
            request.import_library = self.import_library(&format!("{pointer}/import_library"), value, name);
        }
        if let Some(value) = fields.get("discard_library_draft") {
            request.discard_library_draft = self.discard_library_draft(&format!("{pointer}/discard_library_draft"), value, name);
        }
        match fields.get("thread") {
            None => {}
            Some(Value::Array(thread)) => {
                for (place, value) in thread.iter().enumerate() {
                    if let Some(said) = self.said(&format!("{pointer}/thread/{place}"), value, name) {
                        request.thread.push(said);
                    }
                }
            }
            Some(_) => self.problem(format!("{pointer}/thread"), name, "`thread` should be a list of answers and notes"),
        }
        // An older file's request listed its expectations, said whether the user accepted it,
        // and was `open` or `built`.
        let mut older = self.older.then(OlderRequest::default);
        if !self.older {
            for key in ["expectations", "accepted"] {
                if fields.contains_key(key) {
                    self.problem(
                        format!("{pointer}/{key}"),
                        name,
                        format!("a request has no `{key}` since format version 3: it holds its `drafts`, which the user accepts with it, and its `state` says whether the user did"),
                    );
                }
            }
        }
        match fields.get("expectations").filter(|_| self.older) {
            None => {}
            Some(Value::Array(ids)) => {
                let mut listed = Vec::new();
                for (place, value) in ids.iter().enumerate() {
                    if let Some(id) = self.text(value, &format!("{pointer}/expectations/{place}"), name) {
                        listed.push(id);
                    }
                }
                older.get_or_insert_with(OlderRequest::default).expectations = listed;
            }
            Some(_) => self.problem(format!("{pointer}/expectations"), name, "`expectations` should be a list of expectations' ids"),
        }
        if let Some(value) = fields.get("accepted").filter(|_| self.older) {
            let accepted = self.yes_or_no(value, &format!("{pointer}/accepted"), name).unwrap_or(false);
            older.get_or_insert_with(OlderRequest::default).accepted = accepted;
        }
        match fields.get("state").map(|value| value.as_str()) {
            None => {}
            Some(Some("open" | "built")) if self.older => {}
            Some(Some(state)) if !self.older && crate::RequestState::named(state).is_some() => request.state = crate::RequestState::named(state).expect("named"),
            Some(_) => self.problem(
                format!("{pointer}/state"),
                name,
                "a request's `state` is `waiting`, the default, `accepted` or `declined`: whether it is met, broken or superseded is what crabsim's checks and later requests say, not the file",
            ),
        }
        (request, older)
    }

    /// The libraries a model or library names, each with the version it uses (spec issue 156, PR
    /// 3b-3). A model's entry may be an object instead (ADR 0040, spec issue 339, PR M4): its
    /// `version`, the versions it keeps beside it in `kept`, and in `uses` the versions it, and
    /// every library it brings, uses in place of those they pin. A library pins one version of
    /// each library it builds on, so its entries are numbers.
    fn libraries(&mut self, value: &Value, in_model: bool) -> (Vec<(String, u32)>, crate::using::VersionChoices) {
        let mut choices = crate::using::VersionChoices::default();
        let Some(fields) = value.as_object() else {
            let what = if in_model { "the model's hooks and classes use" } else { "this library builds on" };
            self.problem("/libraries".into(), None, format!("`libraries` names each library {what} with its version, such as {{\"sorting\": 2}}"));
            return (Vec::new(), choices);
        };
        let mut libraries = Vec::new();
        for (library, entry) in fields {
            let pointer = format!("/libraries/{}", escape(library));
            if !crate::is_library_name(library) {
                self.problem(pointer.clone(), None, format!("`{library}` isn't a library's name: lowercase letters, digits and underscores, starting with a letter"));
                continue;
            }
            let version_of = |value: &Value| value.as_u64().filter(|version| (1..=u64::from(u32::MAX)).contains(version)).map(|version| version as u32);
            let (version, at) = match entry {
                Value::Object(_) if in_model => {
                    let Some(choice) = self.object(entry, &pointer, None, "a library's entry", &LIBRARY_USE) else { continue };
                    (choice.get("version").and_then(version_of), format!("{pointer}/version"))
                }
                Value::Object(_) => {
                    self.problem(pointer, None, format!("a library pins one version of each library it builds on, such as {{\"{library}\": 3}}: keeping or using other versions is a model's choice"));
                    continue;
                }
                _ => (version_of(entry), pointer.clone()),
            };
            let Some(version) = version else {
                let message = if entry.is_object() { format!("`version` is missing or isn't a whole number from 1: the version of `{library}` the model uses") } else { format!("library `{library}` needs the version {} uses, a whole number from 1", if in_model { "the model" } else { "this library" }) };
                self.problem(if entry.get("version").is_some() { at } else { pointer }, None, message);
                continue;
            };
            libraries.push((library.clone(), version));
            let Some(choice) = entry.as_object() else { continue };
            if let Some(kept) = choice.get("kept") {
                let at = format!("{pointer}/kept");
                let listed: Option<Vec<u32>> = kept.as_array().and_then(|kept| kept.iter().map(version_of).collect());
                match listed {
                    None => self.problem(at, None, format!("`kept` lists the versions of `{library}` kept beside version {version}, each a whole number from 1, such as [3]")),
                    Some(listed) if listed.contains(&version) => self.problem(at, None, format!("version {version} is the one the model uses, so it can't be kept beside itself")),
                    Some(listed) if (1..listed.len()).any(|i| listed[..i].contains(&listed[i])) => self.problem(at, None, "`kept` lists a version twice"),
                    Some(listed) if listed.is_empty() => self.problem(at, None, format!("`kept` is empty: leave it out, or write `\"{library}\": {version}`")),
                    Some(listed) => choices.kept.push((library.clone(), listed)),
                }
            }
            if let Some(uses) = choice.get("uses") {
                let at = format!("{pointer}/uses");
                let Some(uses) = uses.as_object().filter(|uses| !uses.is_empty()) else {
                    self.problem(at, None, format!("`uses` names each library `{library}` brings with the version it uses in place of the one pinned, such as {{\"conveyors\": 4}}"));
                    continue;
                };
                let mut used = Vec::new();
                for (other, other_version) in uses {
                    let at = format!("{at}/{}", escape(other));
                    match version_of(other_version) {
                        _ if !crate::is_library_name(other) => self.problem(at, None, format!("`{other}` isn't a library's name")),
                        _ if other == library => self.problem(at, None, format!("`{library}` is the library this entry names: its version is `version`")),
                        Some(other_version) => used.push((other.clone(), other_version)),
                        None => self.problem(at, None, format!("the version of `{other}` that `{library}` uses is a whole number from 1")),
                    }
                }
                if !used.is_empty() {
                    choices.uses.push((library.clone(), used));
                }
            }
        }
        (libraries, choices)
    }

    /// What a request asks to publish as a library's version: a module of its model's own code,
    /// or without `module` the model's draft of the library (ADR 0040), or of `from` as a library of
    /// its own (ADR 0049).
    fn publish(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::Publish> {
        let fields = self.object(value, pointer, name, "a publish entry", &PUBLISH)?;
        let module = fields.get("module").map(|value| self.text(value, &format!("{pointer}/module"), name));
        let from = fields.get("from").map(|value| self.text(value, &format!("{pointer}/from"), name));
        let library = fields.get("library").and_then(|value| self.text(value, &format!("{pointer}/library"), name));
        let version = fields.get("version").and_then(|value| self.count(value, &format!("{pointer}/version"), name));
        let from_fits = match (&module, &from, &library) {
            (_, None, _) => true,
            (None, Some(Some(from)), Some(library)) => crate::is_library_name(from) && from != library && version == Some(1),
            _ => false,
        };
        match (module, library, version) {
            (module @ (None | Some(Some(_))), Some(library), Some(version)) if from_fits && crate::is_library_name(&library) && version >= 1 && version <= u64::from(u32::MAX) => {
                Some(crate::Publish { module: module.flatten(), from: from.flatten(), library, version: version as u32 })
            }
            _ => {
                self.problem(pointer.to_string(), name, "a publish entry has `library`, a name of lowercase letters, digits and underscores, `version`, a whole number from 1, and `module`, the model's own module, unless it publishes the model's draft of the library, or its draft of the library in `from`, which becomes `library`, a new one of another name, at version 1");
                None
            }
        }
    }

    /// What library version a request asks the model to use.
    fn use_library(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::UseLibrary> {
        let fields = self.object(value, pointer, name, "a use_library entry", &USE_LIBRARY)?;
        let library = fields.get("library").and_then(|value| self.text(value, &format!("{pointer}/library"), name));
        let version = fields.get("version").and_then(|value| self.count(value, &format!("{pointer}/version"), name));
        let mut versions = std::collections::BTreeMap::new();
        if let Some(value) = fields.get("versions") {
            let at = format!("{pointer}/versions");
            match value.as_object() {
                Some(answers) => {
                    for (library, choice) in answers {
                        if !crate::is_library_name(library) {
                            self.problem(format!("{at}/{}", crate::escape(library)), name, format!("`{library}` isn't a library's name"));
                            continue;
                        }
                        match crate::MeetingChoice::from_value(choice) {
                            Some(choice) => {
                                versions.insert(library.clone(), choice);
                            }
                            None => self.problem(format!("{at}/{}", crate::escape(library)), name, format!("`versions` answers where versions of a library meet, by library name: a version to use, a whole number from 1, or \"{}\"", crate::KEEP_ALL)),
                        }
                    }
                }
                None => self.problem(at, name, "`versions` is an object answering where versions of a library meet, by library name"),
            }
        }
        match (library, version) {
            (Some(library), Some(version)) if crate::is_library_name(&library) && version >= 1 && version <= u64::from(u32::MAX) => Some(crate::UseLibrary { library, version: version as u32, versions }),
            _ => {
                self.problem(pointer.to_string(), name, "a use_library entry has `library`, a name of lowercase letters, digits and underscores, and `version`, a whole number from 1");
                None
            }
        }
    }

    /// What library a request asks the right to edit.
    fn grant(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::Grant> {
        let fields = self.object(value, pointer, name, "a grant entry", &GRANT)?;
        match fields.get("library").and_then(|value| self.text(value, &format!("{pointer}/library"), name)) {
            Some(library) if crate::is_library_name(&library) => Some(crate::Grant { library }),
            _ => {
                self.problem(pointer.to_string(), name, "a grant entry has `library`, a name of lowercase letters, digits and underscores");
                None
            }
        }
    }

    /// Which library's draft a request asks the user to throw away.
    fn discard_library_draft(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::DiscardLibraryDraft> {
        let fields = self.object(value, pointer, name, "a discard_library_draft entry", &DISCARD_LIBRARY_DRAFT)?;
        match fields.get("library").and_then(|value| self.text(value, &format!("{pointer}/library"), name)) {
            Some(library) if crate::is_library_name(&library) => Some(crate::DiscardLibraryDraft { library }),
            _ => {
                self.problem(pointer.to_string(), name, "a discard_library_draft entry has `library`, a name of lowercase letters, digits and underscores");
                None
            }
        }
    }

    /// What libraries a request asks the user to import, with its choice for each clash.
    fn import_library(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::ImportLibrary> {
        let fields = self.object(value, pointer, name, "an import_library entry", &IMPORT_LIBRARY)?;
        let Some(file) = fields.get("file").and_then(|value| self.text(value, &format!("{pointer}/file"), name)) else {
            self.problem(pointer.to_string(), name, "an import_library entry has `file`, a `.crablib` or a folder beside the crabsim file");
            return None;
        };
        let mut clashes = Vec::new();
        match fields.get("clashes") {
            None => {}
            Some(Value::Array(listed)) => {
                for (place, value) in listed.iter().enumerate() {
                    let at = format!("{pointer}/clashes/{place}");
                    let Some(choice) = self.clash(&at, value, name) else { continue };
                    // Two answers for one version leave it unsaid which holds.
                    if clashes.iter().any(|other: &crate::ClashChoice| other.library == choice.library && other.version == choice.version) {
                        self.problem(at, name, format!("`{}` version {} is answered already: one choice for each clash", choice.library, choice.version));
                        continue;
                    }
                    clashes.push(choice);
                }
            }
            Some(_) => self.problem(format!("{pointer}/clashes"), name, "`clashes` should be a list of choices, each with `library`, `version` and `choice`"),
        }
        Some(crate::ImportLibrary { file, clashes })
    }

    /// One clash of an import_library entry: a library version and what to do with it.
    fn clash(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::ClashChoice> {
        let fields = self.object(value, pointer, name, "a clash", &CLASH)?;
        let library = fields.get("library").and_then(|value| self.text(value, &format!("{pointer}/library"), name));
        let version = fields.get("version").and_then(|value| self.count(value, &format!("{pointer}/version"), name));
        let choice = fields.get("choice").and_then(|value| self.text(value, &format!("{pointer}/choice"), name));
        // A field there but of the wrong type is reported by the readers above; one missing or out
        // of its range here.
        let mut sound = true;
        if !library.as_deref().is_some_and(crate::is_library_name) {
            if library.is_some() || !fields.contains_key("library") {
                self.problem(format!("{pointer}/library"), name, "a clash's `library` is a library's name: lowercase letters, digits and underscores, starting with a letter");
            }
            sound = false;
        }
        if !version.is_some_and(|version| (1..=u64::from(u32::MAX)).contains(&version)) {
            if version.is_some() || !fields.contains_key("version") {
                self.problem(format!("{pointer}/version"), name, "a clash's `version` is a whole number from 1");
            }
            sound = false;
        }
        let answer = choice.as_deref().and_then(crate::ClashAnswer::from_name);
        if answer.is_none() && (choice.is_some() || !fields.contains_key("choice")) {
            self.problem(format!("{pointer}/choice"), name, "a clash's `choice` is `keep_both`, `replace` or `use_existing`");
        }
        Some(crate::ClashChoice { library: library.filter(|_| sound)?, version: version.filter(|_| sound)? as u32, choice: answer? })
    }

    /// One draft line of a request: a line written as an expectation is, possibly naming the
    /// agreed line it `replaces`, or a removal, `removes` alone.
    fn draft(&mut self, pointer: &str, value: &Value, name: Option<&str>, record: bool) -> Option<crate::Draft> {
        let fields = self.object(value, pointer, name, "a draft", &DRAFT)?;
        if let Some(value) = fields.get("removes") {
            let removes = self.text(value, &format!("{pointer}/removes"), name)?;
            if fields.len() > 1 {
                self.problem(pointer.to_owned(), name, "a draft that removes a line has `removes` alone: to change the line, give its new line with `replaces`");
            }
            return Some(crate::Draft::removing(removes));
        }
        let line = self.line(fields, pointer, record);
        let replaces = fields.get("replaces").and_then(|value| self.text(value, &format!("{pointer}/replaces"), name));
        Some(crate::Draft { line: Some(line), replaces })
    }

    /// One entry of a request's thread.
    fn said(&mut self, pointer: &str, value: &Value, name: Option<&str>) -> Option<crate::Said> {
        let fields = self.object(value, pointer, name, "a thread entry", &SAID)?;
        let mut said = crate::Said { at: String::new(), by: String::new(), answer: None, comment: None };
        for key in ["at", "by"] {
            match fields.get(key) {
                Some(value) => {
                    let text = self.text(value, &format!("{pointer}/{key}"), name).unwrap_or_default();
                    if key == "at" { said.at = text } else { said.by = text }
                }
                None => self.problem(pointer.to_owned(), name, format!("`{key}` is missing")),
            }
        }
        if let Some(value) = fields.get("answer") {
            match value.as_str().and_then(crate::Answer::named) {
                Some(answer) => said.answer = Some(answer),
                None => self.problem(format!("{pointer}/answer"), name, "`answer` is `accept`, `ask_for_changes` or `decline`"),
            }
        }
        said.comment = fields.get("comment").and_then(|value| self.text(value, &format!("{pointer}/comment"), name));
        Some(said)
    }

    /// One agreed expectation (ADR 0030), and its agreement in an older file, which had every
    /// line here with its `state`.
    fn expectation(&mut self, index: usize, value: &Value) -> (crate::Expectation, Option<Older>) {
        let pointer = format!("/expectations/{index}");
        let Some(fields) = self.object(value, &pointer, None, "an expectation", &EXPECTATION) else {
            return (crate::Expectation::new(String::new(), String::new()), None);
        };
        let mut expectation = self.line(fields, &pointer, false);
        let id = Some(expectation.id.clone()).filter(|id| !id.is_empty());
        expectation.request = fields.get("request").and_then(|value| self.text(value, &format!("{pointer}/request"), id.as_deref()));
        if !self.older {
            for key in ["state", "question"] {
                if fields.contains_key(key) {
                    self.problem(
                        format!("{pointer}/{key}"),
                        id.as_deref(),
                        format!("an expectation has no `{key}` since format version 3: the expectations are what's agreed, an agent proposes lines as a request's `drafts`, and proposes a change to an agreed line as a request saying why"),
                    );
                }
            }
            return (expectation, None);
        }
        // An older file's expectation was proposed when its `state` was left out. A question is
        // dropped as the line is agreed again: the change history keeps it.
        let older = match fields.get("state").map(|value| value.as_str()) {
            None | Some(Some("proposed")) => Some(Older::Proposed),
            Some(Some("accepted" | "questioned")) => Some(Older::Agreed),
            Some(_) => {
                self.problem(format!("{pointer}/state"), id.as_deref(), "`state` is `proposed`, `accepted` or `questioned`");
                Some(Older::Agreed)
            }
        };
        (expectation, older)
    }

    /// The fields an expectation and a draft line share: its id, text, scenarios or stage and
    /// check settings, which in a file with scenarios only an answered request's `record` has,
    /// assumptions and source. A missing id or text is left empty, which the checks report as
    /// they do an empty one. The text is kept in its canonical form when it parses.
    fn line(&mut self, fields: &Map<String, Value>, pointer: &str, record: bool) -> crate::Expectation {
        let mut line = crate::Expectation::new(String::new(), String::new());
        let id = fields.get("id").and_then(|value| value.as_str()).map(str::to_owned);
        for key in ["id", "text"] {
            if let Some(value) = fields.get(key)
                && let Some(text) = self.text(value, &format!("{pointer}/{key}"), id.as_deref()) {
                    if key == "id" { line.id = text } else { line.text = text }
                }
        }
        if let Some(Ok(rule)) = crate::LayoutRule::parse(&line.text) {
            line.text = rule.text();
        } else if let Ok(check) = crate::expect::Check::parse(&line.text) {
            line.text = check.text();
        }
        line.scenarios = self.scenarios_named(fields, pointer, id.as_deref());
        line.assumptions = fields.get("assumptions").and_then(|value| self.text(value, &format!("{pointer}/assumptions"), id.as_deref()));
        line.source = fields.get("source").and_then(|value| self.text(value, &format!("{pointer}/source"), id.as_deref()));
        if self.broken.stages.is_none() && !record {
            for key in ["stage", "length", "warm_up", "observations"].into_iter().filter(|key| fields.contains_key(*key)) {
                self.problem(format!("{pointer}/{key}"), id.as_deref(), format!("a line has no `{key}` {NO_STAGE}"));
            }
            return line;
        }
        let mut in_stage = crate::InStage::default();
        match fields.get("stage").map(Value::as_str) {
            None | Some(Some("verification")) => {}
            Some(Some("validation")) => in_stage.validation = true,
            Some(_) => self.problem(format!("{pointer}/stage"), id.as_deref(), "`stage` is `verification` or `validation`"),
        }
        in_stage.run = self.run_settings(fields, pointer, id.as_deref());
        if !record {
            self.run_problems(&in_stage.run, pointer, id.as_deref());
        }
        line.in_stage = Some(in_stage).filter(|in_stage| *in_stage != crate::InStage::default());
        line
    }

    fn connection(&mut self, index: usize, value: &Value) -> Connection {
        let pointer = format!("/connections/{index}");
        let mut connection = Connection::new(String::new(), String::new(), 0, 0);
        let Some(fields) = self.object(value, &pointer, None, "a connection", &CONNECTION) else {
            self.broken.connections.insert(index);
            self.broken.exits.insert(index);
            self.broken.entrances.insert(index);
            return connection;
        };
        for key in ["from", "to"] {
            match fields.get(key).map(|value| value.as_str()) {
                Some(Some(text)) => {
                    if key == "from" { connection.from = text.to_owned() } else { connection.to = text.to_owned() }
                }
                Some(None) => {
                    self.problem(format!("{pointer}/{key}"), None, format!("`{key}` should be an instance's name"));
                    self.broken.connections.insert(index);
                }
                None => {
                    self.problem(pointer.clone(), None, format!("`{key}` is missing"));
                    self.broken.connections.insert(index);
                }
            }
        }
        for key in ["exit", "entrance"] {
            let place = match fields.get(key) {
                Some(value) => match value.as_u64().filter(|&place| place >= 1) {
                    Some(place) => Some(place),
                    None => {
                        self.problem(format!("{pointer}/{key}"), None, format!("{value} is not a place: write a whole number, 1 or more"));
                        None
                    }
                },
                None => {
                    self.problem(pointer.clone(), None, format!("`{key}` is missing"));
                    None
                }
            };
            match (key, place) {
                ("exit", Some(place)) => connection.exit = place,
                ("exit", None) => {
                    self.broken.exits.insert(index);
                }
                (_, Some(place)) => connection.entrance = place,
                (_, None) => {
                    self.broken.entrances.insert(index);
                }
            }
        }
        if let Some(description) = fields.get("description") {
            connection.description = self.text(description, &format!("{pointer}/description"), None);
        }
        for key in ["from_side", "to_side"] {
            if let Some(value) = fields.get(key) {
                let side = self.side(value, &format!("{pointer}/{key}"), None);
                if key == "from_side" { connection.from_side = side } else { connection.to_side = side }
            }
        }
        connection
    }

    /// A cross conveyor's side: `front`, `back`, `left` or `right`.
    fn side(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Side> {
        let side = value.as_str().and_then(Side::from_name);
        if side.is_none() {
            self.problem(pointer.to_owned(), name, "a side is \"front\", \"back\", \"left\" or \"right\"");
        }
        side
    }

    /// The sides of a cross conveyor that turn MUs, such as `["left", "front"]`, each once.
    fn turns(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<Side>> {
        let Some(items) = value.as_array() else {
            self.problem(pointer.to_owned(), name, r#"turns is a list of sides, such as ["left"]"#);
            return None;
        };
        let mut sides = Vec::new();
        let mut ok = true;
        for (index, item) in items.iter().enumerate() {
            match self.side(item, &format!("{pointer}/{index}"), name) {
                Some(side) if sides.contains(&side) => {
                    self.problem(format!("{pointer}/{index}"), name, format!("the {} side is listed twice", side.name()));
                    ok = false;
                }
                Some(side) => sides.push(side),
                None => ok = false,
            }
        }
        ok.then_some(sides)
    }

    /// A cross conveyor's exits: each side's list of destinations, such as
    /// `{"left": ["Mill"], "right": ["Rework", "Shipping"]}`.
    fn exits(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Exits> {
        const SAY: &str = r#"exits list each exit side's destinations, such as {"left": ["Mill"], "right": ["Rework", "Shipping"]}"#;
        let Some(fields) = value.as_object() else {
            self.problem(pointer.to_owned(), name, SAY);
            return None;
        };
        let mut exits = Exits::new();
        let mut ok = true;
        for (key, list) in fields {
            let at = format!("{pointer}/{}", crate::escape(key));
            let Some(side) = Side::from_name(key) else {
                self.problem(at, name, format!("`{key}` is no side: a side is \"front\", \"back\", \"left\" or \"right\""));
                ok = false;
                continue;
            };
            let names = list.as_array().and_then(|items| items.iter().map(|item| item.as_str().map(str::to_owned)).collect::<Option<Vec<String>>>());
            match names {
                Some(names) => {
                    exits.insert(side, names);
                }
                None => {
                    self.problem(at, name, SAY);
                    ok = false;
                }
            }
        }
        ok.then_some(exits)
    }

    fn instance(&mut self, index: usize, value: &Value) -> Instance {
        let pointer = format!("/instances/{index}");
        let readable_name = value.get("name").and_then(Value::as_str).map(str::to_owned);
        let name = readable_name.as_deref();
        let mut instance = Instance::new(String::new(), String::new());
        let Some(fields) = self.object(value, &pointer, name, "an instance", &INSTANCE) else {
            self.broken.names.insert(index);
            self.broken.classes.insert(index);
            return instance;
        };
        match fields.get("name").map(|value| value.as_str()) {
            Some(Some(text)) => instance.name = text.to_owned(),
            Some(None) => {
                self.problem(format!("{pointer}/name"), None, "`name` should be text");
                self.broken.names.insert(index);
            }
            None => {
                self.problem(pointer.clone(), None, "`name` is missing");
                self.broken.names.insert(index);
            }
        }
        match fields.get("class").map(|value| value.as_str()) {
            Some(Some(text)) => instance.class = text.to_owned(),
            Some(None) => {
                self.problem(format!("{pointer}/class"), name, "`class` should be text");
                self.broken.classes.insert(index);
            }
            None => {
                self.problem(pointer.clone(), name, "`class` is missing");
                self.broken.classes.insert(index);
            }
        }
        if let Some(stream) = fields.get("stream") {
            match stream.as_u64() {
                Some(stream) => instance.stream = Some(stream),
                None => {
                    self.problem(format!("{pointer}/stream"), name, format!("{stream} is not a stream: write a whole number, 0 or more"));
                    self.broken.streams.insert(index);
                }
            }
        }
        if let Some(position) = fields.get("position") {
            instance.position = self.position(position, &format!("{pointer}/position"), name);
        }
        if let Some(attributes) = fields.get("attributes") {
            self.own_values(attributes, true, index);
            let (attributes, broken) = self.attributes(attributes, &format!("{pointer}/attributes"), name);
            instance.attributes = attributes;
            self.broken.attributes.extend(broken.into_iter().map(|key| (index, key)));
        }
        instance
    }

    fn class(&mut self, index: usize, value: &Value) -> Class {
        let pointer = format!("/classes/{index}");
        let readable_name = value.get("name").and_then(Value::as_str).map(str::to_owned);
        let name = readable_name.as_deref();
        let mut class = Class::new(String::new(), String::new());
        let Some(fields) = self.object(value, &pointer, name, "a class", &CLASS) else {
            self.broken.class_names.insert(index);
            self.broken.class_parents.insert(index);
            return class;
        };
        for (key, broken) in [("name", &mut self.broken.class_names), ("parent", &mut self.broken.class_parents)] {
            let (at, message) = match fields.get(key).map(|value| value.as_str()) {
                Some(Some(_)) if key == "parent" && class.refines_built_in() => {
                    class.parent = class.name.clone();
                    (format!("{pointer}/parent"), refinement_with_parent(&class.name))
                }
                Some(Some(text)) => {
                    if key == "name" { class.name = text.to_owned() } else { class.parent = text.to_owned() }
                    continue;
                }
                Some(None) => (format!("{pointer}/{key}"), format!("`{key}` should be text")),
                // A class named like a built-in is the model's own values for it, with no parent.
                None if key == "parent" && BUILT_IN_CLASSES.contains(&class.name.as_str()) => {
                    class.parent = class.name.clone();
                    continue;
                }
                // `Welding/Station` is a class in a folder, never the model's values for Station.
                None if key == "parent" && BUILT_IN_CLASSES.contains(&crate::own_name(&class.name)) && crate::folder_of(&class.name).is_some() => {
                    let built_in = crate::own_name(&class.name);
                    (pointer.clone(), format!("`parent` is missing: a class in a folder never refines the built-in class `{built_in}`, which only `{built_in}` at a model's root does, so `{}` needs a parent", class.name))
                }
                None => (pointer.clone(), format!("`{key}` is missing")),
            };
            broken.insert(index);
            self.problems.push(Problem { pointer: at, name: if key == "name" { None } else { readable_name.clone() }, message });
        }
        if let Some(attributes) = fields.get("attributes") {
            self.own_values(attributes, false, index);
            if attributes.get("own_attributes").is_none() && attributes.get(OLDER_NAME).is_some() {
                self.broken.older_names.insert(index);
            }
            let (attributes, broken) = self.attributes(attributes, &format!("{pointer}/attributes"), name);
            class.attributes = attributes;
            self.broken.class_attributes.extend(broken.into_iter().map(|key| (index, key)));
        }
        class
    }

    /// Notes what `attributes` gives names crabsim doesn't know that can't be an own attribute's value.
    fn own_values(&mut self, attributes: &Value, instance: bool, index: usize) {
        for (name, value) in attributes.as_object().into_iter().flatten().filter(|(name, _)| is_own(name)) {
            if crate::types::own_value(value).is_none() {
                self.broken.own_values.push((instance, index, name.clone(), value.clone()));
            }
        }
    }

    /// The attributes read, and those that were there but couldn't be read.
    fn attributes(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> (Attributes, Vec<&'static str>) {
        let mut attributes = Attributes::default();
        let mut broken = Vec::new();
        let Some(fields) = self.object(value, pointer, name, "attributes", &ATTRIBUTES) else {
            return (attributes, broken);
        };
        attributes.own_values = fields.iter().filter(|(name, _)| is_own(name)).filter_map(|(name, value)| Some((name.clone(), crate::types::own_value(value)?))).collect();
        if fields.contains_key("own_attributes") && fields.contains_key(OLDER_NAME) {
            self.problem(format!("{pointer}/{OLDER_NAME}"), name, "`mu_attributes` is what `own_attributes` was called before: move its attributes there");
        }
        for key in ATTRIBUTES {
            // Written before ADR 0044, an MU class's under another name.
            let older = fields.get(OLDER_NAME).filter(|_| key == "own_attributes").map(|value| (OLDER_NAME, value));
            let Some((written, value)) = fields.get(key).map(|value| (key, value)).or(older) else { continue };
            let at = format!("{pointer}/{written}");
            let read = match key {
                "interval" => self.time(value, &at, name).map(|time| attributes.interval = Some(time)),
                "process_time" if value.get("code").is_some() => self.process_time_code(value, &at, name).map(|(code, default)| {
                    attributes.process_time = Some(default);
                    attributes.process_time_code = Some(code);
                }),
                "process_time" if value.get("table").is_some() => self.process_time_table(value, &at, name).map(|(line, default)| {
                    attributes.process_time = Some(default);
                    attributes.process_time_rules = Some(vec![line]);
                }),
                "process_time" if value.is_object() => self.process_time_rules(value, &at, name).map(|(lines, default)| {
                    attributes.process_time = Some(default);
                    attributes.process_time_rules = Some(lines);
                }),
                "process_time" => self.time(value, &at, name).map(|time| attributes.process_time = Some(time)),
                "failures" => self.failure_list(value, &at, name).map(|failures| attributes.failures = Some(failures)),
                "starting_mus" => self.count(value, &at, name).map(|count| attributes.starting_mus = Some(count)),
                "capacity" if value.is_object() => self.carrier(value, &at, name).map(|carrier| attributes.carrier = Some(carrier)),
                "capacity" => self.capacity(value, &at, name).map(|capacity| attributes.capacity = Some(capacity)),
                "start" if matches!(value.as_str(), Some("all_parts" | "each_part")) => {
                    attributes.join_start = Some(if value.as_str() == Some("each_part") { crabsim::Start::EachPart } else { crabsim::Start::AllParts });
                    Some(())
                }
                "start" => self.start(value, &at, name).map(|start| attributes.start = Some(start)),
                "limit" => self.count(value, &at, name).map(|limit| attributes.limit = Some(limit)),
                "orders" => self.text(value, &at, name).map(|orders| attributes.orders = Some(orders)),
                "repeat_orders" => self.yes_or_no(value, &at, name).map(|repeat| attributes.repeat_orders = Some(repeat)),
                "own_attributes" => self.own_attributes(value, &at, name).map(|declared| attributes.own_attributes = Some(declared)),
                "main" => self.choose(value, &at, name, "an Assembly station's `main`").map(|main| attributes.main = Some(main)),
                "parts" => self.parts(value, &at, name).map(|parts| attributes.parts = Some(parts)),
                "parts_time" => self.parts_time(value, &at, name).map(|time| attributes.parts_time = Some(time)),
                "unload" => self.unload(value, &at, name).map(|unload| attributes.unload = Some(unload)),
                "dwelling_time" => self.time(value, &at, name).map(|time| attributes.dwelling_time = Some(time)),
                "load_time" => self.time(value, &at, name).map(|time| attributes.load_time = Some(time)),
                "unload_time" => self.time(value, &at, name).map(|time| attributes.unload_time = Some(time)),
                "places" => self.places(value, &at, name).map(|places| attributes.places = Some(places)),
                "load_place" => self.place_number(value, &at, name).map(|place| attributes.load_place = Some(place)),
                "unload_place" => self.place_number(value, &at, name).map(|place| attributes.unload_place = Some(place)),
                "index_time" => self.time(value, &at, name).map(|time| attributes.index_time = Some(time)),
                "exit_strategy" => self.exit_strategy(value, &at, name).map(|strategy| attributes.exit_strategy = Some(strategy)),
                "histogram_bar_width" => self.count(value, &at, name).map(|width| attributes.histogram_bar_width = Some(width)),
                "stop_freezes_dwelling" => self.yes_or_no(value, &at, name).map(|freezes| attributes.stop_freezes_dwelling = Some(freezes)),
                "dimensions" => self.dimensions(value, &at, name).map(|dimensions| attributes.dimensions = Some(dimensions)),
                "description" => self.text(value, &at, name).map(|text| attributes.description = Some(text)),
                "state_notes" => self.state_notes(value, &at, name).map(|notes| attributes.state_notes = Some(notes)),
                "distribution" => self.distribution(value, &at, name).map(|strategy| attributes.distribution = Some(strategy)),
                "mu_class" => self.text(value, &at, name).map(|class| attributes.mu_class = Some(class)),
                "mu_values" => self.mu_values(value, &at, name).map(|values| attributes.mu_values = Some(values)),
                "length" => self.measure(&Type::Length, value, &at, name).map(|length| attributes.length = Some(length)),
                "width" => self.measure(&Type::Length, value, &at, name).map(|width| attributes.width = Some(width)),
                "booking_point" => self.measure(&Type::Share, value, &at, name).map(|share| attributes.booking_point = Some(share)),
                "path" => self.path(value, &at, name).map(|path| attributes.path = Some(path)),
                "speed" => self.measure(&Type::Speed, value, &at, name).map(|speed| attributes.speed = Some(speed)),
                "gap" => self.measure(&Type::Length, value, &at, name).map(|gap| attributes.gap = Some(gap)),
                "accumulating" => self.yes_or_no(value, &at, name).map(|accumulating| attributes.accumulating = Some(accumulating)),
                "direction" => self.direction(value, &at, name).map(|direction| attributes.direction = Some(direction)),
                "min_radius" => self.measure(&Type::Length, value, &at, name).map(|radius| attributes.min_radius = Some(radius)),
                "max_incline" => self.measure(&Type::Angle, value, &at, name).map(|degrees| attributes.max_incline = Some(degrees)),
                "work_plan" => self.work_plan(value, &at, name).map(|plan| attributes.work_plan = Some(plan)),
                "detour" => self.text(value, &at, name).map(|detour| attributes.detour = Some(detour)),
                "switch_time" => self.time(value, &at, name).map(|time| attributes.switch_time = Some(time)),
                "release_time" => self.time(value, &at, name).map(|time| attributes.release_time = Some(time)),
                "exits" => self.exits(value, &at, name).map(|exits| attributes.exits = Some(exits)),
                "turns" => self.turns(value, &at, name).map(|turns| attributes.turns = Some(turns)),
                "turn_time" => self.time(value, &at, name).map(|time| attributes.turn_time = Some(time)),
                "on_entry" => self.code_hook(value, &at, name).map(|hook| attributes.on_entry = Some(hook)),
                "on_exit" => self.code_hook(value, &at, name).map(|hook| attributes.on_exit = Some(hook)),
                "on_change" => self.change_hook(value, &at, name).map(|hook| attributes.on_change = Some(hook)),
                "columns" => self.columns(value, &at, name).map(|columns| attributes.columns = Some(columns)),
                "value_type" => self.cell_type(Some(value), &at, name).filter(|kind| self.no_table_in_a_list(kind, &at, name)).map(|kind| attributes.value_type = Some(kind)),
                "row_index" => self.text(value, &at, name).map(|index| attributes.row_index = Some(index)),
                "rows" => self.cells(value, &at, name).map(|rows| attributes.rows = Some(rows)),
                "csv_file" => self.text(value, &at, name).map(|file| attributes.csv_file = Some(file)),
                "csv_writes" => self.csv_writes(value, &at, name).map(|writes| attributes.csv_writes = Some(writes)),
                "reset_to_default" => self.yes_or_no(value, &at, name).map(|reset| attributes.reset_to_default = Some(reset)),
                "row_limit" => self.count(value, &at, name).map(|limit| attributes.row_limit = Some(limit)),
                _ => unreachable!("every attribute is read"),
            };
            if read.is_none() {
                broken.push(key);
            }
        }
        (attributes, broken)
    }

    fn text(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<String> {
        let text = value.as_str().map(str::to_owned);
        if text.is_none() {
            self.problem(pointer.to_owned(), name, "this should be text");
        }
        text
    }

    fn time(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<SimTime> {
        let time = value.as_str().and_then(parse_time);
        if time.is_none() {
            let message = match value.as_str() {
                None => format!("{value} is not a time: write it as text, such as \"300s\", \"5min\", \"2h\", \"1:30\", \"8:00:00\" or \"2d 06:00:00\""),
                Some(text) if text.chars().any(char::is_alphabetic) => format!(
                    "{value} is not a time: its unit is s, min, h or d, one to a time, such as \"300s\", \"5min\", \"1.5h\" or \"2d\", or it is written such as \"1:30\", \"8:00:00\", \"2d 06:00:00\" or \"300\" for seconds"
                ),
                Some(_) => format!("{value} is not a time, which is written such as \"300s\", \"5min\", \"2h\", \"1:30\", \"8:00:00\", \"2d 06:00:00\" or \"300\" for seconds"),
            };
            self.problem(pointer.to_owned(), name, message);
        }
        time
    }

    fn yes_or_no(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<bool> {
        let answer = value.as_bool();
        if answer.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} should be true or false"));
        }
        answer
    }

    fn count(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<u64> {
        let count = value.as_u64();
        if count.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} should be a whole number, 0 or more"));
        }
        count
    }

    /// A whole number, or unlimited, which is written `"unlimited"` and also read from -1.
    fn capacity(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Capacity> {
        if value.as_str() == Some("unlimited") || value.as_i64() == Some(-1) {
            return Some(Capacity::Unlimited);
        }
        let capacity = value.as_u64().map(Capacity::Limited);
        if capacity.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} should be a whole number from 1, or \"unlimited\""));
        }
        capacity
    }

    fn start(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<StartMode> {
        let start = value.as_str().and_then(start_from_name);
        if start.is_none() {
            self.problem(
                pointer.to_owned(),
                name,
                format!("{value} is not a start: use \"individual\" or \"batch\" for a Station, \"all_parts\" or \"each_part\" for an Assembly station"),
            );
        }
        start
    }

    fn exit_strategy(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<ExitStrategy> {
        let strategy = value.as_str().and_then(exit_strategy_from_name);
        if strategy.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} is not an exit strategy: use \"first_in_first_out\" or \"last_in_first_out\""));
        }
        strategy
    }

    fn csv_writes(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::CsvWrites> {
        let writes = value.as_str().and_then(crate::csv_writes_from_name);
        if writes.is_none() {
            let say = "\"per_run\" (the file itself from a run in the window, one for each observation from an experiment), \"always\" (the file itself from an experiment's first observation too) or \"never\"";
            self.problem(pointer.to_owned(), name, format!("{value} doesn't say where code's CSV files go: use {say}"));
        }
        writes
    }

    /// The number of type `kind` the field `key` has to have.
    fn number(&mut self, kind: &Type, fields: &Map<String, Value>, key: &str, pointer: &str, name: Option<&str>) -> Option<f64> {
        match fields.get(key) {
            None => {
                self.problem(pointer.to_owned(), name, format!("`{key}` is missing"));
                None
            }
            Some(value) => self.measure(kind, value, &format!("{pointer}/{key}"), name),
        }
    }

    /// A length, speed, angle, share or plain number, in its base unit, metres, metres a second,
    /// degrees or 1 for a whole: a number, or text with its unit or percent sign.
    fn measure(&mut self, kind: &Type, value: &Value, pointer: &str, name: Option<&str>) -> Option<f64> {
        let number = crate::types::read_number(kind, value);
        if number.is_none() {
            self.problem(pointer.to_owned(), name, crate::types::not_a(kind, value));
        }
        number
    }

    fn direction(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Direction> {
        let direction = value.as_str().and_then(Direction::from_name);
        if direction.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} is not a direction: use \"forward\" or \"backward\""));
        }
        direction
    }

    /// A conveyor's path: a list of segments, each one of the kinds of `SEGMENTS`, such as
    /// `{"straight": 10}` or `{"arc": {"radius": 1.5, "angle": 90}}`. Whether the values make a
    /// sound path is checked later.
    fn path(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<Segment>> {
        const SAY: &str = r#"a path is a list of segments, such as [{"straight": 10}, {"arc": {"radius": 1.5, "angle": 90}}], in metres and degrees"#;
        let Some(items) = value.as_array() else {
            self.problem(pointer.to_owned(), name, SAY);
            return None;
        };
        let mut path = Vec::new();
        let mut ok = true;
        for (index, item) in items.iter().enumerate() {
            let at = format!("{pointer}/{index}");
            let Some(fields) = item.as_object() else {
                self.problem(at, name, SAY);
                ok = false;
                continue;
            };
            let mut kinds = fields.iter();
            let (Some((kind, body)), None) = (kinds.next(), kinds.next()) else {
                self.problem(at, name, "a segment is one of its kinds: straight, arc, transition or helix, such as {\"straight\": 10}");
                ok = false;
                continue;
            };
            match self.segment(kind, body, &format!("{at}/{}", escape(kind)), name) {
                Some(segment) => path.push(segment),
                None => ok = false,
            }
        }
        ok.then_some(path)
    }

    /// One segment of the kind `kind`, from what it holds.
    fn segment(&mut self, kind: &str, body: &Value, at: &str, name: Option<&str>) -> Option<Segment> {
        if kind == "straight" && !body.is_object() {
            return self.measure(&Type::Length, body, at, name).map(Segment::straight);
        }
        let Some((_, fields)) = SEGMENTS.iter().find(|(known, _)| *known == kind) else {
            let guess = crate::suggest::did_you_mean(kind, SEGMENTS.map(|(known, _)| known));
            self.problem(at.to_owned(), name, format!("unknown segment `{kind}`{guess}: a segment is a straight, an arc, a transition or a helix"));
            return None;
        };
        let what = format!("a {kind}");
        let fields_read = self.object(body, at, name, &what, fields)?;
        let rise = match fields_read.get("rise") {
            Some(rise) => self.measure(&Type::Length, rise, &format!("{at}/rise"), name),
            // A helix always climbs or falls: a flat turn is an arc.
            None if kind == "helix" => self.number(&Type::Length, fields_read, "rise", at, name),
            None => Some(0.0),
        };
        match kind {
            "straight" => Some(Segment::Straight { length: self.number(&Type::Length, fields_read, "length", at, name)?, rise: rise? }),
            "arc" => {
                let radius = self.number(&Type::Length, fields_read, "radius", at, name);
                let angle = self.number(&Type::Angle, fields_read, "angle", at, name);
                Some(Segment::Arc { radius: radius?, angle: angle?, rise: rise? })
            }
            "transition" => {
                let length = self.number(&Type::Length, fields_read, "length", at, name);
                let to = match fields_read.get("to_radius") {
                    None => {
                        self.problem(at.to_owned(), name, "`to_radius` is missing: the radius it eases to, or \"straight\"");
                        None
                    }
                    Some(Value::String(word)) if word == "straight" => Some(Bend::Straight),
                    Some(value) => match crate::types::read_number(&Type::Length, value) {
                        Some(radius) => Some(Bend::Radius(radius)),
                        None => {
                            self.problem(format!("{at}/to_radius"), name, format!("{value} should be a radius in metres, or \"straight\""));
                            None
                        }
                    },
                };
                Some(Segment::Transition { length: length?, to: to?, rise: rise? })
            }
            _ => {
                let radius = self.number(&Type::Length, fields_read, "radius", at, name);
                let turns = self.number(&Type::Float, fields_read, "turns", at, name);
                Some(Segment::Helix { radius: radius?, turns: turns?, rise: rise? })
            }
        }
    }

    /// A Source's own values for its MUs, each optional. The values that can be read are kept.
    /// Any other field is a value of the MU class's own attribute (ADR 0036), checked against
    /// what the class declares later.
    fn mu_values(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<MuValues> {
        let Some(fields) = value.as_object() else {
            self.problem(pointer.to_owned(), name, "MU values should be an object");
            return None;
        };
        let mut values = MuValues::default();
        let mut read = |key: &str, kind: Type| fields.get(key).and_then(|value| self.measure(&kind, value, &format!("{pointer}/{key}"), name));
        values.length = read("length", Type::Length);
        values.width = read("width", Type::Length);
        values.booking_point = read("booking_point", Type::Share);
        values.work_plan = fields.get("work_plan").and_then(|plan| self.work_plan(plan, &format!("{pointer}/work_plan"), name));
        for (key, value) in fields.iter().filter(|(key, _)| !MU_VALUES.contains(&key.as_str())) {
            let at = format!("{pointer}/{}", escape(key));
            if value.get("from").is_some() {
                match value.as_object().filter(|fields| fields.len() == 1).and_then(|fields| fields.get("from")).and_then(Value::as_str) {
                    Some("sequence") => values.attributes.push((key.clone(), crate::SourceMuValue::Sequence)),
                    _ => self.problem(at, name, r#"a value counted by the Source is written {"from": "sequence"}"#),
                }
                continue;
            }
            if let Some(read) = self.mu_value(value, &at, name) {
                values.attributes.push((key.clone(), crate::SourceMuValue::Value(read)));
            }
        }
        Some(values)
    }

    /// A value of an own attribute as written, its type checked later: a number, true or false,
    /// or text, which a time attribute reads as a time.
    fn mu_value(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::OwnValue> {
        let read = crate::types::own_value(value).filter(|_| !value.is_array());
        if read.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} should be an attribute's value: a number, true or false, a time or text"));
        }
        read
    }

    /// An MU class's carrier capacity, `{"x": 2, "y": 2, "z": 1}`, each from 1, 1 where left out.
    fn carrier(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::CarrierCapacity> {
        let fields = self.object(value, pointer, name, "a carrier's capacity", &CARRIER)?;
        let mut ok = true;
        let mut read = |key: &str| match fields.get(key) {
            None => 1,
            Some(value) => match value.as_u64().filter(|&n| n >= 1).and_then(|n| u32::try_from(n).ok()) {
                Some(n) => n,
                None => {
                    self.problem(format!("{pointer}/{key}"), name, format!("{value} should be a whole number from 1: how many places the carrier has along {key}"));
                    ok = false;
                    1
                }
            },
        };
        let carrier = crate::CarrierCapacity { x: read("x"), y: read("y"), z: read("z") };
        ok.then_some(carrier)
    }

    /// The attributes of the user's own a class declares, `{"order": {"type": "Int", "default": 0}}`,
    /// in the order written.
    fn own_attributes(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<crate::OwnAttribute>> {
        let Some(fields) = value.as_object() else {
            self.problem(pointer.to_owned(), name, r#"a class's own attributes are an object of names, such as {"order": {"type": "Int", "default": 0}}"#);
            return None;
        };
        let mut declared = Vec::new();
        let mut ok = true;
        for (attribute, value) in fields {
            let at = format!("{pointer}/{}", escape(attribute));
            if !crate::rules::is_name(attribute) {
                self.problem(at.clone(), name, format!("`{attribute}` can't be an attribute's name: use letters, digits and _, starting with a letter"));
                ok = false;
                continue;
            }
            let Some(declaration) = self.object(value, &at, name, "an own attribute", &OWN_ATTRIBUTE) else {
                ok = false;
                continue;
            };
            let kind = match declaration.get("type") {
                Some(Value::String(kind)) => {
                    let enums: Vec<&str> = self.enums.iter().map(String::as_str).collect();
                    match crate::types::own_attribute_type(kind, &enums) {
                        Ok(kind) => kind,
                        Err(message) => {
                            self.problem(format!("{at}/type"), name, message);
                            ok = false;
                            continue;
                        }
                    }
                }
                Some(kind) => {
                    self.problem(format!("{at}/type"), name, format!("{kind} is not a type's name: write it as text, such as \"Int\""));
                    ok = false;
                    continue;
                }
                None => {
                    self.problem(at.clone(), name, "`type` is missing: Int, Float, Bool, Time, Length, Speed, Share, Angle, String, Object, Table, List<Time> or the name of an enum");
                    ok = false;
                    continue;
                }
            };
            let Some(table) = self.own_table(declaration, &kind, &at, name) else {
                ok = false;
                continue;
            };
            let default = match declaration.get("default") {
                None => None,
                Some(value) if table.is_some() => match self.cells(value, &format!("{at}/default"), name) {
                    // What is of its type is checked once every column's is known.
                    Some(rows) => Some(crate::OwnValue::List(rows)),
                    None => {
                        ok = false;
                        continue;
                    }
                },
                Some(value) => {
                    let pointer = format!("{at}/default");
                    match self.mu_value(value, &pointer, name).map(|read| crate::coerce(&read, &kind)) {
                        Some(Some(read)) => Some(read),
                        Some(None) => {
                            self.problem(pointer, name, crate::types::not_a(&kind, value));
                            ok = false;
                            continue;
                        }
                        None => {
                            ok = false;
                            continue;
                        }
                    }
                }
            };
            declared.push(crate::OwnAttribute { name: attribute.clone(), kind, default, table: table.map(std::sync::Arc::new) });
        }
        ok.then_some(declared)
    }

    /// What an attribute of type `Table` or `List` declares beside its type, `None` inside for one of
    /// another, which has none of it.
    fn own_table(&mut self, declaration: &Map<String, Value>, kind: &Type, at: &str, name: Option<&str>) -> Option<Option<crate::OwnTable>> {
        let fits = |key: &str| match kind {
            Type::Table => true,
            Type::List(_) => matches!(key, "csv_writes" | "reset_to_default" | "row_limit"),
            _ => false,
        };
        let mut ok = true;
        for key in ["columns", "row_index", "csv_writes", "reset_to_default", "row_limit"].into_iter().filter(|key| declaration.contains_key(*key) && !fits(key)) {
            let whose = if matches!(kind, Type::List(_)) || matches!(key, "columns" | "row_index") { "a Table" } else { "a Table or a List" };
            self.problem(format!("{at}/{key}"), name, format!("only {whose} has `{key}`, and this is {}", crate::types::with_article(kind)));
            ok = false;
        }
        if !matches!(kind, Type::Table | Type::List(_)) {
            return ok.then_some(None);
        }
        let mut table = crate::OwnTable::default();
        for (key, value) in declaration {
            let at = format!("{at}/{key}");
            ok &= match key.as_str() {
                "columns" if fits(key) => self.columns(value, &at, name).map(|columns| table.columns.columns = columns).is_some(),
                "row_index" if fits(key) => self.text(value, &at, name).map(|index| table.columns.row_index = Some(index)).is_some(),
                "csv_writes" => self.csv_writes(value, &at, name).map(|writes| table.csv_writes = Some(writes)).is_some(),
                "reset_to_default" => self.yes_or_no(value, &at, name).map(|reset| table.reset_to_default = Some(reset)).is_some(),
                "row_limit" => self.count(value, &at, name).map(|limit| table.row_limit = Some(limit)).is_some(),
                _ => true,
            };
        }
        ok.then_some(Some(table))
    }

    /// A table's columns, each headed by a name, an object or a class, with the type of its cells and,
    /// for a column of tables, their columns.
    fn columns(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<std::sync::Arc<[crate::TableColumn]>> {
        const SAY: &str = "a table's columns are a list, each with its heading and the type of its cells, such as [{\"name\": \"Part\", \"type\": \"Class<MU>\"}, {\"object\": \"Weld 1\", \"type\": \"Time\"}]";
        let Some(given) = value.as_array() else {
            self.problem(pointer.to_owned(), name, SAY);
            return None;
        };
        let columns: Vec<Option<crate::TableColumn>> = given.iter().enumerate().map(|(place, column)| self.column(column, &format!("{pointer}/{place}"), name)).collect();
        columns.into_iter().collect()
    }

    fn column(&mut self, value: &Value, at: &str, name: Option<&str>) -> Option<crate::TableColumn> {
        let fields = self.object(value, at, name, "a table's column", &COLUMN)?;
        let mut heading = None;
        for (key, headed) in [("name", crate::Heading::Name as fn(String) -> crate::Heading), ("object", crate::Heading::Object), ("class", crate::Heading::Class)] {
            let Some(value) = fields.get(key) else { continue };
            if heading.is_some() {
                self.problem(format!("{at}/{key}"), name, "a column has one heading: a `name`, an `object` or a `class`");
                return None;
            }
            heading = Some(headed(self.text(value, &format!("{at}/{key}"), name)?));
        }
        if heading.is_none() {
            self.problem(at.to_owned(), name, "a column needs its heading: a `name`, an `object` or a `class`, such as {\"name\": \"Part\", \"type\": \"Class<MU>\"}");
        }
        let kind = self.cell_type(fields.get("type"), &format!("{at}/type"), name)?;
        let inner = match (&kind, fields.get("columns"), fields.get("row_index")) {
            (Type::Table, columns, index) => {
                let columns = match columns {
                    Some(columns) => self.columns(columns, &format!("{at}/columns"), name)?,
                    None => [].into(),
                };
                let row_index = match index {
                    Some(index) => Some(self.text(index, &format!("{at}/row_index"), name)?),
                    None => None,
                };
                Some(std::sync::Arc::new(crate::Columns { columns, row_index }))
            }
            (_, None, None) => None,
            (kind, columns, _) => {
                let key = if columns.is_some() { "columns" } else { "row_index" };
                self.problem(format!("{at}/{key}"), name, format!("only a column of type Table has `{key}`, and this one's cells are each {}", crate::types::with_article(kind)));
                return None;
            }
        };
        Some(crate::TableColumn { heading: heading?, kind, inner })
    }

    /// The type of a column's cells or a list's values.
    fn cell_type(&mut self, value: Option<&Value>, at: &str, name: Option<&str>) -> Option<Type> {
        let read = match value {
            Some(Value::String(kind)) => {
                let enums: Vec<&str> = self.enums.iter().map(String::as_str).collect();
                crate::types::cell_type(kind, &enums)
            }
            Some(kind) => Err(format!("{kind} is not a type's name: write it as text, such as \"Time\"")),
            None => Err("`type` is missing: what every cell of the column is, such as \"Time\"".to_string()),
        };
        match read {
            Ok(kind) => Some(kind),
            Err(message) => {
                // One missing is said of the column.
                let at = if value.is_none() { at.trim_end_matches("/type") } else { at };
                self.problem(at.to_owned(), name, message);
                None
            }
        }
    }

    fn no_table_in_a_list(&mut self, kind: &Type, at: &str, name: Option<&str>) -> bool {
        let one = !matches!(kind, Type::Table | Type::List(_));
        if !one {
            self.problem(at.to_owned(), name, format!("a List's values can't each be {}: a Table's column can", crate::types::with_article(kind)));
        }
        one
    }

    /// Rows or values as written, each cell's type checked once the columns are known.
    fn cells(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<std::sync::Arc<[Option<crate::OwnValue>]>> {
        let Some(given) = value.as_array() else {
            self.problem(pointer.to_owned(), name, format!("{value} should be a list: a Table's rows, each a list of its cells, such as [[\"Frame\", \"45s\"]], or a List's values, such as [\"30s\", \"45s\"]"));
            return None;
        };
        let mut cells = Vec::with_capacity(given.len());
        for (place, value) in given.iter().enumerate() {
            match value {
                Value::Null => cells.push(None),
                Value::Object(_) => self.problem(format!("{pointer}/{place}"), name, format!("{value} is no cell: a number, true or false, text, or the rows of a table or values of a list in a list")),
                Value::Array(_) => cells.extend(self.cells(value, &format!("{pointer}/{place}"), name).map(|values| Some(crate::OwnValue::List(values)))),
                value => cells.push(crate::types::own_value(value)),
            }
        }
        (cells.len() == given.len()).then(|| cells.into())
    }

    /// An Assembly station's main MU or a part entry's choice: `{"entrance": 2}` or
    /// `{"class": "Frame"}`, one of them, from the fields given.
    fn choice(&mut self, fields: &Map<String, Value>, pointer: &str, name: Option<&str>, what: &str) -> Option<crate::Choose> {
        match (fields.get("entrance"), fields.get("class")) {
            (Some(entrance), None) => {
                let number = entrance.as_u64().filter(|&n| n >= 1).and_then(|n| u32::try_from(n).ok());
                if number.is_none() {
                    self.problem(format!("{pointer}/entrance"), name, format!("{entrance} should be an entrance's number, from 1"));
                }
                number.map(crate::Choose::Entrance)
            }
            (None, Some(class)) => self.text(class, &format!("{pointer}/class"), name).map(crate::Choose::Class),
            _ => {
                self.problem(pointer.to_owned(), name, format!("{what} takes MUs by `entrance` or by `class`, one of them"));
                None
            }
        }
    }

    fn choose(&mut self, value: &Value, pointer: &str, name: Option<&str>, what: &str) -> Option<crate::Choose> {
        let fields = self.object(value, pointer, name, what, &CHOOSE)?;
        self.choice(fields, pointer, name, what)
    }

    /// An Assembly station's part entries, each by entrance or class, with its `count` (1 by
    /// default, or `"mu.<attribute>"`), `process_time` and `match`.
    fn parts(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<crate::PartLine>> {
        const SAY: &str = r#"an Assembly station's parts are a list of entries, such as [{"class": "Wheel", "count": 4}, {"entrance": 2, "count": "mu.doors", "match": "order"}]"#;
        let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
            self.problem(pointer.to_owned(), name, SAY);
            return None;
        };
        let mut parts = Vec::new();
        let mut ok = true;
        for (index, item) in items.iter().enumerate() {
            let at = format!("{pointer}/{index}");
            let Some(fields) = self.object(item, &at, name, "a part entry", &PART) else {
                ok = false;
                continue;
            };
            let choose = self.choice(fields, &at, name, "a part entry");
            let count = match fields.get("count") {
                None => Some(crate::PartsCount::Fixed(1)),
                Some(Value::String(text)) => match text.strip_prefix("mu.").filter(|attribute| crate::rules::is_name(attribute)) {
                    Some(attribute) => Some(crate::PartsCount::Attribute(attribute.to_owned())),
                    None => {
                        self.problem(format!("{at}/count"), name, format!("\"{text}\" is not a count: write a number, or \"mu.<attribute>\" for the main MU's int attribute"));
                        None
                    }
                },
                Some(count) => match count.as_u64().and_then(|n| u32::try_from(n).ok()) {
                    Some(n) => Some(crate::PartsCount::Fixed(n)),
                    None => {
                        self.problem(format!("{at}/count"), name, format!("{count} is not a count: write a whole number, 0 or more, or \"mu.<attribute>\""));
                        None
                    }
                },
            };
            let process_time = match fields.get("process_time") {
                None => Some(None),
                Some(time) => self.time(time, &format!("{at}/process_time"), name).map(Some),
            };
            let matching = match fields.get("match") {
                None => Some(None),
                Some(attribute) => self.text(attribute, &format!("{at}/match"), name).map(Some),
            };
            match (choose, count, process_time, matching) {
                (Some(choose), Some(count), Some(process_time), Some(matching)) => parts.push(crate::PartLine { choose, count, process_time, matching }),
                _ => ok = false,
            }
        }
        ok.then_some(parts)
    }

    fn parts_time(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crabsim::PartsTime> {
        let time = match value.as_str() {
            Some("station") => Some(crabsim::PartsTime::Station),
            Some("sum") => Some(crabsim::PartsTime::Sum),
            _ => None,
        };
        if time.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} is not an Assembly station's parts_time: use \"station\" for its own process time or \"sum\" for that and each part's"));
        }
        time
    }

    /// A Disassembly station's unload entries, each by `class` or `where`, with its `count` (all
    /// by default) and `exit`.
    fn unload(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<crate::UnloadLine>> {
        const SAY: &str = r#"a Disassembly station's unload entries are a list, such as [{"class": "Product", "exit": 2}, {"where": {"attribute": "line", "equals": "A"}, "count": "up to 2", "exit": 3}]"#;
        let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
            self.problem(pointer.to_owned(), name, SAY);
            return None;
        };
        let mut unload = Vec::new();
        let mut ok = true;
        for (index, item) in items.iter().enumerate() {
            let at = format!("{pointer}/{index}");
            let Some(fields) = self.object(item, &at, name, "an unload entry", &UNLOAD) else {
                ok = false;
                continue;
            };
            let choose = match (fields.get("class"), fields.get("where")) {
                (Some(class), None) => self.text(class, &format!("{at}/class"), name).map(crate::UnloadChoose::Class),
                (None, Some(condition)) => {
                    let pointer = format!("{at}/where");
                    self.object(condition, &pointer, name, "an unload entry's `where`", &UNLOAD_WHERE).and_then(|fields| {
                        let attribute = match fields.get("attribute") {
                            Some(attribute) => self.text(attribute, &format!("{pointer}/attribute"), name),
                            None => {
                                self.problem(pointer.clone(), name, "`attribute` is missing");
                                None
                            }
                        };
                        let equals = match fields.get("equals") {
                            Some(equals) => self.mu_value(equals, &format!("{pointer}/equals"), name),
                            None => {
                                self.problem(pointer.clone(), name, "`equals` is missing");
                                None
                            }
                        };
                        Some(crate::UnloadChoose::Where { attribute: attribute?, equals: equals? })
                    })
                }
                _ => {
                    self.problem(at.clone(), name, "an unload entry takes MUs by `class` or by `where`, one of them");
                    None
                }
            };
            let count = match fields.get("count") {
                None => Some(crabsim::UnloadCount::All),
                Some(count) => {
                    let read = match count {
                        Value::String(text) if text == "all" => Some(crabsim::UnloadCount::All),
                        Value::String(text) => text.strip_prefix("up to ").and_then(|n| n.trim().parse::<u32>().ok()).filter(|&n| n >= 1).map(crabsim::UnloadCount::UpTo),
                        _ => count.as_u64().filter(|&n| n == 1).map(|_| crabsim::UnloadCount::UpTo(1)),
                    };
                    if read.is_none() {
                        self.problem(format!("{at}/count"), name, format!("{count} is not an unload count: write 1, \"up to 3\" or \"all\""));
                    }
                    read
                }
            };
            let exit = match fields.get("exit") {
                None => {
                    self.problem(at.clone(), name, "`exit` is missing: the number of the exit these MUs leave by");
                    None
                }
                Some(exit) => {
                    let number = exit.as_u64().filter(|&n| n >= 1).and_then(|n| u32::try_from(n).ok());
                    if number.is_none() {
                        self.problem(format!("{at}/exit"), name, format!("{exit} should be an exit's number, from 1"));
                    }
                    number
                }
            };
            match (choose, count, exit) {
                (Some(choose), Some(count), Some(exit)) => unload.push(crate::UnloadLine { choose, count, exit }),
                _ => ok = false,
            }
        }
        ok.then_some(unload)
    }

    /// A work plan: a list of steps, each `{"at": name}` with an optional `"process_time"`. Whether
    /// the names are places in the model is checked later.
    fn work_plan(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<WorkStep>> {
        const SAY: &str = r#"a work plan is a list of steps, such as [{"at": "Saw", "process_time": "0:40"}, {"at": "Shipping"}]"#;
        let Some(items) = value.as_array() else {
            self.problem(pointer.to_owned(), name, SAY);
            return None;
        };
        let mut plan = Vec::new();
        let mut ok = true;
        for (index, item) in items.iter().enumerate() {
            let at = format!("{pointer}/{index}");
            let Some(fields) = self.object(item, &at, name, "a work plan step", &WORK_STEP) else {
                ok = false;
                continue;
            };
            let place = match fields.get("at") {
                None => {
                    self.problem(at.clone(), name, "`at` is missing: a step names where the MU goes, an instance or a class");
                    None
                }
                Some(place) => self.text(place, &format!("{at}/at"), name),
            };
            let process_time = match fields.get("process_time") {
                None => Some(None),
                Some(time) => self.time(time, &format!("{at}/process_time"), name).map(Some),
            };
            match (place, process_time) {
                (Some(place), Some(process_time)) => plan.push(WorkStep { at: place, process_time }),
                _ => ok = false,
            }
        }
        ok.then_some(plan)
    }

    /// An Indexing table's places, each `{"process_time": ...}`, at least one.
    fn places(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<crate::TablePlace>> {
        const SAY: &str = r#"an Indexing table's places are a list of at least one, each with its process time, such as [{"process_time": "0"}, {"process_time": "40s"}, {"process_time": "0"}]"#;
        let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
            self.problem(pointer.to_owned(), name, SAY);
            return None;
        };
        if items.len() > usize::from(u16::MAX) {
            self.problem(pointer.to_owned(), name, format!("an Indexing table has at most {} places", u16::MAX));
            return None;
        }
        let mut places = Vec::new();
        let mut ok = true;
        for (index, item) in items.iter().enumerate() {
            let at = format!("{pointer}/{index}");
            let Some(fields) = self.object(item, &at, name, "a place", &PLACE) else {
                ok = false;
                continue;
            };
            match fields.get("process_time") {
                None => {
                    self.problem(at.clone(), name, "`process_time` is missing: give each place its time, \"0\" for a place that only carries");
                    ok = false;
                }
                Some(time) => match self.time(time, &format!("{at}/process_time"), name) {
                    Some(process_time) => places.push(crate::TablePlace { process_time }),
                    None => ok = false,
                },
            }
        }
        ok.then_some(places)
    }

    /// A place of an Indexing table, counted from 1.
    fn place_number(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<u16> {
        let place = value.as_u64().filter(|&place| place >= 1).and_then(|place| u16::try_from(place).ok());
        if place.is_none() {
            self.problem(pointer.to_owned(), name, format!("{value} should be a place's number, from 1"));
        }
        place
    }

    fn position(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Position> {
        let fields = self.object(value, pointer, name, "a position", &POSITION)?;
        let x = self.number(&Type::Length, fields, "x", pointer, name);
        let y = self.number(&Type::Length, fields, "y", pointer, name);
        let z = if fields.contains_key("z") { self.number(&Type::Length, fields, "z", pointer, name) } else { Some(0.0) };
        Some(Position { x: x?, y: y?, z: z? })
    }

    /// `"round_robin"`, `{"weighted": {"by": ..., "order": ..., "rank": ..., "drains": [...]}}`
    /// with all but `by` optional, or `{"by_destination": {"then": ...}}` with either of the
    /// others as `then`, round robin when left out.
    fn distribution(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<DistributionStrategy> {
        const SAY: &str = r#"a distribution is "round_robin", {"weighted": {"by": "process_time"}}, with "order", "rank" and "drains" optional, or {"by_destination": {"then": "round_robin"}}"#;
        if value.as_str() == Some("round_robin") {
            return Some(DistributionStrategy::RoundRobin);
        }
        if let Some(text) = value.as_str() {
            self.problem(pointer.to_owned(), name, format!("unknown distribution `{text}`: {SAY}"));
            return None;
        }
        if value.get("code").is_some() {
            return self.code_distribution(value, pointer, name);
        }
        if value.get("rules").is_some() {
            return self.rules_distribution(value, pointer, name);
        }
        let fields = self.object(value, pointer, name, "a distribution", &DISTRIBUTION)?;
        if let Some(by_destination) = fields.get("by_destination") {
            let at = format!("{pointer}/by_destination");
            let fields = self.object(by_destination, &at, name, "a distribution by destination", &["then"])?;
            let then = match fields.get("then") {
                None => DistributionStrategy::RoundRobin,
                Some(then) => self.distribution(then, &format!("{at}/then"), name)?,
            };
            let instead = match then {
                DistributionStrategy::RoundRobin | DistributionStrategy::Weighted(_) => None,
                DistributionStrategy::ByDestination(_) => Some("not by destination again"),
                DistributionStrategy::Rules(_) => Some("not by rules: write the rules around it, {\"rules\": [...], \"default\": {\"by_destination\": {}}}"),
                DistributionStrategy::Code(_) => Some("not by code: write the code around it, {\"code\": ..., \"default\": {\"by_destination\": {}}}"),
            };
            if let Some(instead) = instead {
                self.problem(format!("{at}/then"), name, format!("by destination chooses among the ways that reach by \"round_robin\" or {{\"weighted\": ...}}, {instead}"));
                return None;
            }
            return Some(DistributionStrategy::ByDestination(Box::new(then)));
        }
        let Some(weighted) = fields.get("weighted") else {
            self.problem(pointer.to_owned(), name, SAY.to_string());
            return None;
        };
        let at = format!("{pointer}/weighted");
        let fields = self.object(weighted, &at, name, "a weighted distribution", &WEIGHTED)?;
        let by = match fields.get("by").map(|by| by.as_str()) {
            None => {
                self.problem(at.clone(), name, "`by` is missing: weigh by process_time, interval, starting_mus or capacity");
                None
            }
            Some(by) => {
                let found = by.and_then(|by| WEIGHABLE.into_iter().find(|attribute| attribute.name() == by));
                if found.is_none() {
                    let guess = by.map_or(String::new(), |by| crate::suggest::did_you_mean(by, WEIGHABLE.iter().map(|attribute| attribute.name())));
                    self.problem(format!("{at}/by"), name, format!("weigh by process_time, interval, starting_mus or capacity{guess}"));
                }
                found
            }
        };
        let mut choice = |key: &str, options: [&str; 2]| match fields.get(key) {
            None => Some(0),
            Some(value) => {
                let found = value.as_str().and_then(|text| options.iter().position(|option| *option == text));
                if found.is_none() {
                    self.problem(format!("{at}/{key}"), name, format!("`{key}` is `{}` or `{}`", options[0], options[1]));
                }
                found
            }
        };
        let order = choice("order", ["smallest", "largest"]);
        let rank = choice("rank", ["route", "successor"]);
        let drains = match fields.get("drains") {
            None => Some(None),
            Some(Value::Array(names)) if names.iter().all(Value::is_string) => {
                if names.is_empty() {
                    self.problem(format!("{at}/drains"), name, "a list of drains can't be empty: leave `drains` out to count every Drain");
                    None
                } else {
                    Some(Some(names.iter().filter_map(|drain| drain.as_str().map(str::to_owned)).collect()))
                }
            }
            Some(_) => {
                self.problem(format!("{at}/drains"), name, "`drains` is a list of Drain names, such as [\"Out\"]");
                None
            }
        };
        use crabsim::distribution::{Order, Rank};
        Some(DistributionStrategy::Weighted(WeightedStrategy {
            by: by?,
            order: if order? == 0 { Order::Smallest } else { Order::Largest },
            rank: if rank? == 0 { Rank::Route } else { Rank::Successor },
            drains: drains?,
        }))
    }

    /// `{"function": "<module>.<function>", "with": {…}}`, `with` optional when the function has
    /// no parameters. Whether the module has the function, and the values fit its parameters, is
    /// checked against the code (`Model::code_problems`).
    fn code_call(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::CodeCall> {
        let fields = self.object(value, pointer, name, "a call of code", &CODE_CALL)?;
        let function = match fields.get("function") {
            None => {
                self.problem(pointer.to_owned(), name, "`function` is missing: name the code's function as \"<module>.<function>\"");
                None
            }
            Some(Value::String(function)) if crate::is_function_name(function) => Some(function.clone()),
            Some(other) => {
                self.problem(format!("{pointer}/function"), name, format!("{other} isn't a function's name: write \"<module>.<function>\", such as \"routing.every_nth\""));
                None
            }
        };
        let with = match fields.get("with") {
            None => Some(Map::new()),
            Some(Value::Object(with)) => Some(with.clone()),
            Some(_) => {
                self.problem(format!("{pointer}/with"), name, "`with` holds the function's parameters by name, such as {\"n\": 3}");
                None
            }
        };
        Some(crate::CodeCall { function: function?, with: with? })
    }

    /// `{"code": {…}, "at": ["front", "booking_point", "rear"]}`, `at` optional and the booking
    /// point alone by default.
    fn code_hook(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::CodeHook> {
        let fields = self.object(value, pointer, name, "a hook", &CODE_HOOK)?;
        let code = match fields.get("code") {
            None => {
                self.problem(pointer.to_owned(), name, "`code` is missing: a hook is {\"code\": {\"function\": \"<module>.<function>\"}}");
                None
            }
            Some(code) => self.code_call(code, &format!("{pointer}/code"), name),
        };
        let at = match fields.get("at") {
            None => Some(vec![crabsim::TriggerPoint::BookingPoint]),
            Some(Value::Array(points)) if !points.is_empty() => {
                let read: Vec<Option<crabsim::TriggerPoint>> = points.iter().map(|point| point.as_str().and_then(crate::trigger_point_from_name)).collect();
                if read.iter().any(Option::is_none) {
                    self.problem(format!("{pointer}/at"), name, "a trigger point is \"front\", \"booking_point\" or \"rear\"");
                    None
                } else {
                    // Front first, each once.
                    Some(crabsim::TriggerPoint::ALL.into_iter().filter(|point| read.contains(&Some(*point))).collect())
                }
            }
            Some(_) => {
                self.problem(format!("{pointer}/at"), name, "`at` is a list of trigger points, such as [\"front\", \"rear\"]");
                None
            }
        };
        Some(crate::CodeHook { code: code?, at: at? })
    }

    /// An observer (ADR 0038 amended): a table from each attribute it observes to the function it
    /// calls, `{"failed": {"function": …, "with": {…}}, "mus": "off"}`, each row read here and
    /// checked against what it is on with the model. The first form, `code` with a `when` list,
    /// is refused, its message showing the table.
    fn change_hook(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::ChangeHook> {
        let Some(fields) = value.as_object() else {
            self.problem(pointer.to_owned(), name, "`on_change` is a table from each attribute it observes to the function it calls, such as {\"failed\": {\"function\": \"<module>.<function>\", \"with\": {}}}");
            return None;
        };
        if fields.get("code").is_some_and(|code| code.get("function").is_some()) || fields.contains_key("when") {
            self.problem(pointer.to_owned(), name, first_form_message(fields));
            return None;
        }
        let mut hook = crate::ChangeHook::default();
        let mut sound = true;
        for (attribute, row) in fields {
            let at = format!("{pointer}/{}", escape(attribute));
            let call = match row {
                Value::String(off) if off == "off" => Some(crate::RowCall::Off),
                Value::Object(_) => self.code_call(row, &at, name).map(crate::RowCall::Code),
                _ => {
                    self.problem(at, name, format!("a row is the function `{attribute}` calls, such as {{\"function\": \"<module>.<function>\", \"with\": {{}}}}, or \"off\" to switch off a class's row on it"));
                    None
                }
            };
            match call {
                Some(call) => hook.rows.push(crate::ObserverRow { attribute: attribute.clone(), call }),
                None => sound = false,
            }
        }
        sound.then_some(hook)
    }

    /// `{"code": {…}, "default": <strategy>, "asked_on_entry": "booking_point"}`, the last two
    /// optional.
    fn code_distribution(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<DistributionStrategy> {
        let fields = self.object(value, pointer, name, "a distribution by code", &CODE_DISTRIBUTION)?;
        let code = self.code_call(fields.get("code").expect("looked for"), &format!("{pointer}/code"), name);
        let default = match fields.get("default") {
            None => Some(DistributionStrategy::RoundRobin),
            Some(default) => match self.distribution(default, &format!("{pointer}/default"), name)? {
                DistributionStrategy::Code(_) => {
                    self.problem(format!("{pointer}/default"), name, "code's default is a built-in strategy: \"round_robin\", {\"weighted\": …} or {\"by_destination\": …}");
                    None
                }
                strategy => Some(strategy),
            },
        };
        let asked_on_entry = match fields.get("asked_on_entry") {
            None => Some(None),
            Some(point) => match point.as_str().and_then(crate::trigger_point_from_name) {
                Some(point) => Some(Some(point)),
                None => {
                    self.problem(format!("{pointer}/asked_on_entry"), name, "`asked_on_entry` is a trigger point: \"front\", \"booking_point\" or \"rear\"");
                    None
                }
            },
        };
        Some(DistributionStrategy::Code(Box::new(crate::CodeDistribution { code: code?, default: default?, asked_on_entry: asked_on_entry? })))
    }

    /// `{"rules": ["when … then …", …], "default": …}` (ADR 0030): each line read, its names
    /// checked against the model by `Model::rule_problems`.
    fn rules_distribution(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<DistributionStrategy> {
        let fields = self.object(value, pointer, name, "a distribution by rules", &RULES)?;
        let at = format!("{pointer}/rules");
        let lines = match fields.get("rules") {
            Some(Value::Array(lines)) if !lines.is_empty() => {
                let mut read = Vec::new();
                for (place, line) in lines.iter().enumerate() {
                    let Some(text) = self.text(line, &format!("{at}/{place}"), name) else { continue };
                    match crate::rules::Line::parse(&text) {
                        Ok(line) => read.push(line.text()),
                        // Kept, so that the lines after it keep their places.
                        Err(message) => {
                            self.problem(format!("{at}/{place}"), name, message);
                            read.push(text);
                        }
                    }
                }
                read
            }
            _ => {
                self.problem(at, name, "`rules` is a list of lines, at least one, such as [\"when class = Frame then to Line A\", \"otherwise default\"]");
                return None;
            }
        };
        let default = match fields.get("default") {
            None => Some(DistributionStrategy::RoundRobin),
            Some(default) => match self.distribution(default, &format!("{pointer}/default"), name)? {
                DistributionStrategy::Code(_) | DistributionStrategy::Rules(_) => {
                    self.problem(format!("{pointer}/default"), name, "rules' default is a built-in strategy: \"round_robin\", {\"weighted\": …} or {\"by_destination\": …}");
                    None
                }
                strategy => Some(strategy),
            },
        };
        Some(DistributionStrategy::Rules(Box::new(crate::rules::RuleDistribution { lines, default: default? })))
    }

    /// A Station's process time by MU, `{"rules": ["when … then 30s", …], "default": "20"}`
    /// (ADR 0030): each line read, its names checked against the model by `Model::rule_problems`,
    /// and the Station's own time, which a line's `default` and no line holding fall back on.
    fn process_time_rules(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<(Vec<String>, SimTime)> {
        let fields = self.object(value, pointer, name, "a process time by rules", &RULES)?;
        let at = format!("{pointer}/rules");
        let lines = match fields.get("rules") {
            Some(Value::Array(lines)) if !lines.is_empty() => {
                let mut read = Vec::new();
                for (place, line) in lines.iter().enumerate() {
                    let Some(text) = self.text(line, &format!("{at}/{place}"), name) else { continue };
                    match crate::rules::TimeLine::parse(&text) {
                        Ok(line) => read.push(line.text()),
                        // Kept, so that the lines after it keep their places.
                        Err(message) => {
                            self.problem(format!("{at}/{place}"), name, message);
                            read.push(text);
                        }
                    }
                }
                if let [line] = &read[..]
                    && crate::tables::always_reads(line).is_some()
                {
                    self.broken.lines_of_tables.insert(pointer.to_string());
                }
                Some(read)
            }
            _ => {
                self.problem(at, name, "`rules` is a list of lines, at least one, such as [\"when class = Frame then 30s\", \"when step = Deburr then 50s\"]");
                None
            }
        };
        let default = match fields.get("default") {
            Some(default) => self.time(default, &format!("{pointer}/default"), name),
            None => {
                self.problem(format!("{pointer}/default"), name, "`default` is the Station's own time, for MUs no line gives one, such as \"20\"");
                None
            }
        };
        Some((lines?, default?))
    }

    /// A Station's process time from a table's cell, `{"table": "Cycle times[this, mu.class]",
    /// "default": "20"}` (ADR 0044): the line that reads it for every MU, and the Station's own time.
    fn process_time_table(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<(String, SimTime)> {
        for key in ["rules", "code"].into_iter().filter(|key| value.get(key).is_some()) {
            self.problem(format!("{pointer}/{key}"), name, format!("a process time is given by a `table`'s cell or by `{key}`, not both: a line can read a cell too, such as `otherwise Cycle times[this, mu.class]`"));
        }
        let fields = self.object(value, pointer, name, "a process time from a table", &["table", "default", "rules", "code"])?;
        let at = format!("{pointer}/table");
        let line = self.text(fields.get("table").expect("looked for"), &at, name).and_then(|text| {
            let read = crate::Lookup::parse(&text).unwrap_or_else(|| Err(format!("`{text}` is no cell of a table: write `<table>[<column>, <row>]`, such as `Cycle times[this, mu.class]`")));
            match read {
                Ok(lookup) => Some(format!("otherwise {}", lookup.text())),
                Err(message) => {
                    self.problem(at, name, message);
                    None
                }
            }
        });
        let default = match fields.get("default") {
            Some(default) => self.time(default, &format!("{pointer}/default"), name),
            None => {
                self.problem(format!("{pointer}/default"), name, "`default` is the Station's own time, which MUs it starts with take, such as \"20\"");
                None
            }
        };
        Some((line?, default?))
    }

    /// A Station's process time by code, `{"code": {…}, "default": "20"}` (ADR 0044): the function
    /// asked for each MU, and the Station's own time, needed as for lines, which its starting MUs
    /// take and rankings and bounds read.
    fn process_time_code(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<(crate::CodeCall, SimTime)> {
        if value.get("rules").is_some() {
            self.problem(format!("{pointer}/rules"), name, "a process time is given by `rules` or by `code`, not both: the function would answer for every MU and no line would be read");
        }
        let fields = self.object(value, pointer, name, "a process time by code", &["code", "default", "rules"])?;
        let code = self.code_call(fields.get("code").expect("looked for"), &format!("{pointer}/code"), name);
        let default = match fields.get("default") {
            Some(default) => self.time(default, &format!("{pointer}/default"), name),
            None => {
                self.problem(format!("{pointer}/default"), name, "`default` is the Station's own time, which MUs it starts with take, such as \"20\"");
                None
            }
        };
        Some((code?, default?))
    }

    /// `{"before_init": {"code": {…}}, "after_init": …, "before_reset": …, "after_reset": …}`.
    fn model_hooks(&mut self, value: &Value) -> crate::ModelHooks {
        let mut hooks = crate::ModelHooks::default();
        let Some(fields) = self.object(value, "/hooks", None, "the model's hooks", &HOOKS) else {
            return hooks;
        };
        for (key, hook) in fields {
            let pointer = format!("/hooks/{key}");
            let Some(hook_fields) = self.object(hook, &pointer, None, "a hook", &LIFECYCLE_HOOK) else { continue };
            let Some(code) = hook_fields.get("code") else {
                self.problem(pointer, None, "`code` is missing: a hook is {\"code\": {\"function\": \"<module>.<function>\"}}");
                continue;
            };
            let call = self.code_call(code, &format!("{pointer}/code"), None);
            match key.as_str() {
                "before_init" => hooks.before_init = call,
                "after_init" => hooks.after_init = call,
                "before_reset" => hooks.before_reset = call,
                "after_reset" => hooks.after_reset = call,
                _ => {}
            }
        }
        hooks
    }

    /// Notes by state. A key that isn't a state, or a note that isn't text, is a problem, and the
    /// notes that can be read are kept.
    fn state_notes(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<StateNotes> {
        let known: Vec<&str> = State::ALL.iter().map(|state| state.name()).collect();
        let Some(fields) = value.as_object() else {
            self.problem(pointer.to_owned(), name, r#"state notes should be an object, such as {"blocked": "waits for the conveyor"}"#);
            return None;
        };
        let mut notes = StateNotes::new();
        for (key, note) in fields {
            let at = format!("{pointer}/{}", escape(key));
            match State::from_name(key) {
                None => {
                    let guess = crate::suggest::did_you_mean(key, known.iter().copied());
                    self.problem(at, name, format!("unknown state `{key}`{guess}"));
                }
                Some(state) => {
                    if let Some(note) = self.text(note, &at, name) {
                        notes.insert(state, note);
                    }
                }
            }
        }
        Some(notes)
    }

    fn dimensions(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Dimensions> {
        let fields = self.object(value, pointer, name, "dimensions", &DIMENSIONS)?;
        let length = self.number(&Type::Length, fields, "length", pointer, name);
        let width = self.number(&Type::Length, fields, "width", pointer, name);
        let height = self.number(&Type::Length, fields, "height", pointer, name);
        let rotation_degrees =
            if fields.contains_key("rotation_degrees") { self.number(&Type::Angle, fields, "rotation_degrees", pointer, name) } else { Some(0.0) };
        Some(Dimensions { length: length?, width: width?, height: height?, rotation_degrees: rotation_degrees? })
    }

    /// A list of named profiles, or the single object older files have, read as a list of one.
    fn failure_list(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<Vec<Failures>> {
        let Some(items) = value.as_array() else {
            return self.failures(value, pointer, name, false).map(|failures| vec![failures]);
        };
        let mut all = Vec::new();
        let mut ok = true;
        for (index, item) in items.iter().enumerate() {
            match self.failures(item, &format!("{pointer}/{index}"), name, true) {
                Some(failures) => all.push(failures),
                None => ok = false,
            }
        }
        ok.then_some(all)
    }

    fn failures(&mut self, value: &Value, pointer: &str, name: Option<&str>, named: bool) -> Option<Failures> {
        let known: &[&str] =
            if named { &FAILURES } else { &["availability", "repair_time"] };
        let fields = self.object(value, pointer, name, "failures", known)?;
        let profile_name = if named {
            match fields.get("name") {
                None => {
                    self.problem(pointer.to_owned(), name, "a failure profile needs a `name`");
                    None
                }
                Some(value) => self.text(value, &format!("{pointer}/name"), name),
            }
        } else {
            Some(crate::DEFAULT_FAILURES_NAME.to_owned())
        };
        let stream = match fields.get("stream") {
            None => Some(None),
            Some(stream) => match stream.as_u64() {
                Some(stream) => Some(Some(stream)),
                None => {
                    self.problem(format!("{pointer}/stream"), name, format!("{stream} is not a stream: write a whole number, 0 or more"));
                    None
                }
            },
        };
        let time_basis = match fields.get("time_basis") {
            None => Some(crate::TimeBasis::Simulation),
            Some(value) => match value.as_str().and_then(crate::time_basis_named) {
                Some(basis) => Some(basis),
                None => {
                    self.problem(format!("{pointer}/time_basis"), name, format!("{value} is not a time basis: use \"simulation\", \"working\" or \"processing\""));
                    None
                }
            },
        };
        let time_between_failures = match fields.get("time_between_failures") {
            None => Some(None),
            Some(value) => self.time_between_failures(value, &format!("{pointer}/time_between_failures"), name).map(Some),
        };
        let given_whole = matches!(time_between_failures, Some(Some(crate::TimeBetweenFailures::Given(_))));
        let availability = match (fields.contains_key("availability"), given_whole) {
            (true, true) => {
                self.problem(
                    pointer.to_owned(),
                    name,
                    "give either `availability` or the time between failures whole with its mean, not both: a whole one sets the availability",
                );
                None
            }
            (false, true) => Some(None),
            (true, false) => self.number(&Type::Share, fields, "availability", pointer, name).map(Some),
            (false, false) => {
                if time_between_failures.is_some() {
                    self.problem(
                        pointer.to_owned(),
                        name,
                        "`availability` is missing: give it, or the time between failures whole with its mean, such as \"time_between_failures\": {\"exponential\": {\"mean\": \"8h\"}}",
                    );
                }
                None
            }
        };
        let repair_time = match fields.get("repair_time") {
            None => {
                self.problem(pointer.to_owned(), name, "`repair_time` is missing");
                None
            }
            Some(value) => self.time_distribution(value, &format!("{pointer}/repair_time"), name, "a repair time"),
        };
        Some(Failures {
            name: profile_name?,
            stream: stream?,
            time_basis: time_basis?,
            availability: availability?,
            repair_time: repair_time?,
            time_between_failures: time_between_failures?,
        })
    }

    /// A shape, whose mean follows from the availability, or a distribution given whole.
    fn time_between_failures(&mut self, value: &Value, pointer: &str, name: Option<&str>) -> Option<crate::TimeBetweenFailures> {
        const NOT: &str = "is not a time between failures: write \"exponential\", \"constant\" or {\"erlang\": {\"k\": 2}} for its shape, its mean following from the availability, or a whole distribution with its mean, such as {\"exponential\": {\"mean\": \"8h\"}}, in place of the availability";
        match value {
            Value::String(shape) => match shape.as_str() {
                "exponential" => Some(crate::TimeBetweenFailures::Exponential),
                "constant" => Some(crate::TimeBetweenFailures::Constant),
                _ => {
                    self.problem(pointer.to_owned(), name, format!("{value} {NOT}"));
                    None
                }
            },
            Value::Object(fields)
                if fields.len() == 1 && fields.get("erlang").and_then(Value::as_object).is_some_and(|erlang| !erlang.contains_key("mean")) =>
            {
                let at = format!("{pointer}/erlang");
                let erlang = self.object(&fields["erlang"], &at, name, "an Erlang shape", &["k"])?;
                match erlang.get("k") {
                    None => {
                        self.problem(at, name, "`k` is missing");
                        None
                    }
                    Some(k) => self.count(k, &format!("{at}/k"), name).map(|k| crate::TimeBetweenFailures::Erlang { k }),
                }
            }
            Value::Object(_) => self.time_distribution(value, pointer, name, "a time between failures").map(crate::TimeBetweenFailures::Given),
            _ => {
                self.problem(pointer.to_owned(), name, format!("{value} {NOT}"));
                None
            }
        }
    }

    fn time_distribution(&mut self, value: &Value, pointer: &str, name: Option<&str>, what: &str) -> Option<TimeDistribution> {
        const KINDS: [&str; 5] = ["constant", "uniform", "normal", "erlang", "exponential"];
        let fields = self.object(value, pointer, name, what, &KINDS)?;
        let mut kinds = fields.iter().filter(|(key, _)| KINDS.contains(&key.as_str()));
        let (Some((kind, value)), None) = (kinds.next(), kinds.next()) else {
            self.problem(pointer.to_owned(), name, format!("{what} should be exactly one of `constant`, `uniform`, `normal`, `erlang` or `exponential`"));
            return None;
        };
        let at = format!("{pointer}/{kind}");
        match kind.as_str() {
            "constant" => self.time(value, &at, name).map(TimeDistribution::Constant),
            "exponential" => {
                let fields = self.object(value, &at, name, &format!("an exponential {}", without_article(what)), &["mean"])?;
                self.time_field(fields, "mean", &at, name).map(TimeDistribution::Exponential)
            }
            "uniform" => {
                let fields = self.object(value, &at, name, &format!("a uniform {}", without_article(what)), &["min", "max"])?;
                let min = self.time_field(fields, "min", &at, name);
                let max = self.time_field(fields, "max", &at, name);
                Some(TimeDistribution::Uniform { min: min?, max: max? })
            }
            "normal" => {
                let fields = self.object(value, &at, name, &format!("a normal {}", without_article(what)), &["mean", "std"])?;
                let mean = self.time_field(fields, "mean", &at, name);
                let std = self.time_field(fields, "std", &at, name);
                Some(TimeDistribution::Normal { mean: mean?, std: std? })
            }
            _ => {
                let fields = self.object(value, &at, name, &format!("an Erlang {}", without_article(what)), &["mean", "k"])?;
                let mean = self.time_field(fields, "mean", &at, name);
                let k = match fields.get("k") {
                    None => {
                        self.problem(at.clone(), name, "`k` is missing");
                        None
                    }
                    Some(value) => self.count(value, &format!("{at}/k"), name),
                };
                Some(TimeDistribution::Erlang { mean: mean?, k: k? })
            }
        }
    }

    fn time_field(&mut self, fields: &Map<String, Value>, key: &str, pointer: &str, name: Option<&str>) -> Option<SimTime> {
        match fields.get(key) {
            None => {
                self.problem(pointer.to_owned(), name, format!("`{key}` is missing"));
                None
            }
            Some(value) => self.time(value, &format!("{pointer}/{key}"), name),
        }
    }
}

/// Whether an attribute's name in a file is none of crabsim's, and so may be one of the user's own.
fn is_own(name: &str) -> bool {
    !ATTRIBUTES.contains(&name) && name != OLDER_NAME
}

/// "a repair time" as "repair time", to name a kind of it.
fn without_article(what: &str) -> &str {
    what.strip_prefix("a ").unwrap_or(what)
}

/// What to say about a class named like a built-in class that names a parent.
pub(crate) fn refinement_with_parent(name: &str) -> String {
    format!("a class named `{name}` is this model's own values for the built-in class, so it has no parent")
}
