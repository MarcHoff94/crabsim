//! The workspace: what the window works on. A models folder, reached only through the operation
//! catalogue as the user (`Source::Ui`), its model files, the model open and the seed runs use.
//! Until a model is chosen, or when the folder can't be opened or another window has it, no model
//! is open. Plain Rust with no Bevy types, so it is tested without a window. See spec issue 63.
//!
//! `check` is the one seam for noticing that the open model file changed, such as by an agent: it
//! compares the file's size and modified time, and only when they differ reads it again through
//! the catalogue and compares its hash. A file watcher could take its place later.
//!
//! Building a model is a set of actions here, each one call of a change operation, or several in
//! one through `Catalogue::call_together` (spec issue 353, PR E7), which is the unit undo steps
//! through (spec issues 87 and 107). The window offers them only with no run in progress, and
//! picks up what they saved through `check`, as it does an agent's change.

use crate::editing::{ActRefusal, EditAction, Editors};
pub use crate::flaws::Issue;
use crate::flaws::Flaws;
use crate::history::{Entry, History};
use crate::attributes::Names;
use crate::entry_rows::OwnField;
use crate::orders;
use crate::pick::{Entries, Entry as Offered};
use crate::view::{Change, Shape, DEFAULT_MEASURING_PERIOD};
use crate::shared_libraries::{AcceptedWith, ImportOutcome, Installed, Meeting, ModulePublishing, RequestChoices};
use crate::behind::{Answer, Behind};
use crate::code_window::BuildRefused;
use crate::playing::{known_as, Playing, Run};
use crate::saving::Saving;
use crate::scenarios::ScenarioEdit;
use crate::layout_rules::RuleEdit;
use crate::status::{LineEdit, RunGiven, Status, Syntax};
use crate::table_lookup::Readable;
use crate::tables::{Opened, TableChange};
pub use crabsim_top_view::{exit_lists_of, lay_out, shapes_of};
use crabsim::{Clock, Dimensions, LiveSession, ModelDescription, ObjectKind, Position, Side, SimTime};
use crabsim_catalogue::{Catalogue, ErrorKind, Settings, Source};
use crate::agents::ChatAgent;
use crabsim_chat::install::{Fetch, Home, Plan};
use crabsim_chat::login::Terminal;
use crabsim_chat::{AgentCommand, Chat, Operations, Project, Setup, Waker};
use crabsim_model::tables::{rows_json, Columns};
use crabsim_model::{Stamp, TreeFolder};
use crabsim_model::{built_in_parent, own_name, Attribute, Attributes, AttributeTable, ClashChoice, LibraryRefused, MeetingChoice, Model, OwnResolved, OwnValue, RequestState, Type, UseLibrary, VersionsMeeting, BUILT_IN_CLASSES, BUILT_IN_MU_CLASS, ORDER_LIST};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// How long the window waits before it reads a file again that isn't JSON, which it may have read
/// while something was writing it.
const READ_AGAIN: std::time::Duration = std::time::Duration::from_millis(20);

/// How often the window looks whether the code of a model with problems changed.
const CODE_LOOKED_AT: std::time::Duration = std::time::Duration::from_secs(1);

/// Where the window saves a model's code log, in the models folder.
pub const LOGS_FOLDER: &str = "logs";

/// The demo model, saved in a models folder made on a first start. Built in, so a downloaded
/// program has it without the repository.
pub(crate) const DEMO: &str = include_str!("../../../models/demo.json");

/// One class of the model, with where it is in the tree by inheritance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassEntry {
    pub name: String,
    /// The class it derives from, none for a built-in class.
    pub parent: Option<String>,
    /// 0 for a built-in class, 1 for one derived from it, and so on.
    pub depth: usize,
    pub built_in: bool,
    /// An MU class, which a Source makes MUs of and which isn't placed (ADR 0021).
    pub mu: bool,
}

/// Which of a connection's two places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Its place among the connections out of its object.
    Exit,
    /// Its place among the connections into its successor.
    Entrance,
}

/// A connection as the inspector shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionView {
    pub from: String,
    pub to: String,
    pub exit: u64,
    /// How many connections leave `from`.
    pub exits: u64,
    pub entrance: u64,
    /// How many connections lead into `to`.
    pub entrances: u64,
    pub description: Option<String>,
    /// Where `from` is a cross conveyor: the side it leaves by, and the sides it could leave by
    /// instead, those with no connection.
    pub from_side: Option<SideChoice>,
    /// Where `to` is a cross conveyor: the side it comes in by, and the free ones.
    pub to_side: Option<SideChoice>,
}

/// A cross conveyor's side at one end of a connection, and the sides free to move it to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideChoice {
    pub side: Side,
    pub free: Vec<Side>,
}

impl ConnectionView {
    /// Such as "2nd of Station A's 3 exits".
    pub fn exit_text(&self) -> String {
        format!("{} of {}'s {} exit{}", ordinal(self.exit), self.from, self.exits, if self.exits == 1 { "" } else { "s" })
    }

    /// Such as "1st of Station B's 2 entrances".
    pub fn entrance_text(&self) -> String {
        format!("{} of {}'s {} entrance{}", ordinal(self.entrance), self.to, self.entrances, if self.entrances == 1 { "" } else { "s" })
    }
}

/// 1st, 2nd, 3rd, 4th, 11th, 21st and so on.
pub fn ordinal(n: u64) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// What removing a class takes with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dependents {
    /// The classes deriving from it, at any depth.
    pub classes: Vec<String>,
    /// The instances of it or of those classes.
    pub instances: Vec<String>,
}

impl Dependents {
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.instances.is_empty()
    }
}

/// One model file in the folder, as the list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelEntry {
    /// Relative to the models folder, such as `plant/line.json`.
    pub path: String,
    /// How many problems it has: one that has any can't run.
    pub problems: usize,
}

/// A model file that can't be read at all, such as one that was deleted, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Unread {
    pub path: String,
    pub why: String,
}

/// A model file as the window read it: laid out to draw, as its file has it, and what is wrong
/// with it when it has problems, `description` then being only for drawing, never to be run.
struct Loaded {
    description: ModelDescription,
    model: Model,
    flaws: Option<Flaws>,
}

/// The open model read again away from the drawing thread, once its code was built.
pub(crate) struct ReadAgain {
    loaded: Loaded,
    read: Read,
}

/// What the code a run needs is built for, or was last.
struct BuiltFor {
    /// Which question it is, whose answer alone counts.
    asked: u64,
    path: String,
    what: Vec<String>,
    /// Rust is installed for it first.
    installs_rust: bool,
    going: bool,
}

/// Why code wasn't built, as the window says it.
fn refused_to_build(error: crabsim_catalogue::OperationError) -> BuildRefused {
    match error.kind {
        ErrorKind::NotAllowed => BuildRefused::RustNotAllowed,
        ErrorKind::Installing => BuildRefused::Said(format!("{}. Try again in a minute", error.message.split(": call build_code again").next().unwrap_or(&error.message))),
        // What an agent is told to do about it is the user's to press again.
        _ => BuildRefused::Said(error.message.trim_end_matches(". build_code tries again when called").to_string()),
    }
}

/// What changed in the open model file since it was last read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelChange {
    /// It is a different model now, which may have problems, waiting to be used: see
    /// `apply_pending`.
    Changed,
    /// It can't be read any more, such as when it was deleted, and the model in use stays.
    CantBeRead,
}

/// Where an instance's value of an attribute comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueFrom {
    /// Set on the instance itself, which cuts its inheritance.
    Instance,
    /// Inherited from this class, the nearest that sets it.
    Class(String),
    /// The built-in class's default.
    BuiltIn,
    /// Set nowhere, and with no default.
    NotSet,
}

/// One attribute of an instance, as the inspector shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeView {
    /// Its name in a model file, such as `process_time`.
    pub attribute: String,
    /// As a model file writes it, if it has one.
    pub value: Option<Value>,
    pub from: ValueFrom,
}

/// Why a change to the model file was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// An agent holds the file: the message names it, its goal and what it's doing. A take-over for the
    /// one change goes through, and the agent keeps its right.
    NotEditor(String),
    /// The file was written outside crabsim, so it must be adopted first.
    ChangedOutside(String),
    /// The value doesn't fit the model file's rules, with their message.
    Invalid(String),
    /// No model file is open.
    NoModel,
    /// The model file's history holds nothing to undo, or nothing to redo.
    Nothing(String),
    /// Someone locked the library, so nothing is published to it (ADR 0049).
    Locked(String),
    /// Someone else published the library's next version meanwhile.
    PublishedMeanwhile(String),
}

/// Why a change to a draft was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum DraftRefusal {
    /// Its agent revised it since the window read it: its text now.
    Revised(String),
    Refused(Refusal),
}

/// The files the model at `path`'s drafts of the libraries it names have, or would have once one
/// is made: each one's `library.json` and built module, by their paths in the project.
fn draft_files(catalogue: &Catalogue, path: &str, model: &Model) -> Vec<String> {
    let files = |(library, _): &(String, u32)| {
        let folder = catalogue.folder().name_of(&catalogue.draft_folder(path, library));
        [format!("{folder}/{}", crabsim_model::LIBRARY_FILE), format!("{folder}/{library}.wasm")]
    };
    model.libraries.iter().flat_map(files).collect()
}

/// The most problems a refusal names one by one.
const PROBLEMS_NAMED: usize = 4;

/// The problems a change would have made, by what they are about: where in the file each is, and the
/// operation that says how to write it right, are an agent's.
fn would_be_problems(problems: &[crabsim_catalogue::ModelProblem]) -> String {
    let mut said = match problems.len() {
        1 => "it would give the model a problem.".to_string(),
        count => format!("it would give the model {count} problems."),
    };
    for problem in problems.iter().take(PROBLEMS_NAMED) {
        let mut about = match (&problem.count, &problem.name) {
            (Some(count), _) if *count > problem.names.len() => vec![format!("{} and {} more", problem.names.join(", "), count - problem.names.len())],
            (Some(_), _) => vec![problem.names.join(", ")],
            (None, name) => name.iter().cloned().collect(),
        };
        // Which attribute it is only stands in the problem's place in the file.
        let attribute = problem.pointer.split('/').skip_while(|part| !part.ends_with("attributes")).nth(1);
        about.extend(attribute.filter(|name| !problem.message.contains(name)).map(str::to_string));
        let about = if about.is_empty() { String::new() } else { format!("{}: ", about.join(", ")) };
        said += &format!("\n{about}{}", problem.message.replace(" → ", " to "));
    }
    if problems.len() > PROBLEMS_NAMED {
        said += &format!("\nand {} more", problems.len() - PROBLEMS_NAMED);
    }
    said
}

/// A refusal of the catalogue's in the window's words.
fn refusal_of(error: crabsim_catalogue::OperationError) -> Refusal {
    match error.kind {
        ErrorKind::NotEditor => Refusal::NotEditor(error.message.clone()),
        ErrorKind::ChangedOutside => Refusal::ChangedOutside(error.message.clone()),
        ErrorKind::Locked => Refusal::Locked(error.message.clone()),
        ErrorKind::OnlyLooking => Refusal::Invalid("this file is only open to look at, so nothing in it can be changed. Work on a copy of it instead".into()),
        ErrorKind::InvalidModel if !error.problems.is_empty() => Refusal::Invalid(would_be_problems(&error.problems)),
        // The window's font has no arrow, so a connection's name reads "In to Mill" there.
        _ => Refusal::Invalid(error.to_string().replace(" → ", " to ")),
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NotEditor(message) | Refusal::ChangedOutside(message) | Refusal::Invalid(message) | Refusal::Nothing(message) | Refusal::Locked(message) | Refusal::PublishedMeanwhile(message) => write!(f, "{message}"),
            Refusal::NoModel => write!(f, "no model file is open"),
        }
    }
}

/// What became of the open model's libraries through a change that names no class itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibrariesChanged {
    /// Classes a published draft has elsewhere than the draft had them, each by its path in the
    /// model before and after (issue 380).
    pub moved: Vec<(String, String)>,
    /// The libraries whose draft was thrown away.
    pub discarded: Vec<String>,
    /// The libraries whose draft became a library of its own, by its name before and after.
    pub renamed: Vec<(String, String)>,
    /// What to say of a version published last.
    pub published: Option<String>,
}

/// What a step of undo or redo did.
#[derive(Debug, Clone, PartialEq)]
pub struct Stepped {
    /// The changes taken back, newest first, or brought back, oldest first.
    pub entries: Vec<Entry>,
    /// The instances the step touched, by name, as they are in the model now, for selecting them.
    pub touched: Vec<String>,
}

/// The stamp of the model file at `path` in the project, if it is there.
fn model_stamp(catalogue: &Catalogue, path: &str) -> Option<Stamp> {
    let folder = catalogue.folder();
    folder.tree().stamp(&folder.name_of(&folder.model_file(path).ok()?))
}

/// How long a crabsim file must have kept its stamp before what is in it counts as unchanged with
/// it: two saves within one tick of the disk's clock may give it the same.
const SETTLED: std::time::Duration = std::time::Duration::from_secs(1);

/// SQLite's log of a crabsim file, beside it while it is open.
fn log_of(file: &Path) -> PathBuf {
    let mut log = file.as_os_str().to_owned();
    log.push("-wal");
    PathBuf::from(log)
}

pub(crate) fn on_disk_stamp(file: &Path) -> Option<Stamp> {
    std::fs::metadata(file).ok().map(|about| Stamp { size: about.len(), modified: about.modified().ok() })
}

/// The stamps of a crabsim file and its log, which change with every save.
pub(crate) fn stamps_of(file: &Path) -> [Option<Stamp>; 2] {
    [on_disk_stamp(file), on_disk_stamp(&log_of(file))]
}

/// The crabsim file on the disk as last looked at: while it stays as it is, so does everything in
/// it, which saves asking the file itself every frame.
struct FileSeen {
    stamps: [Option<Stamp>; 2],
    since: std::time::Instant,
    /// What was asked of it since `SETTLED` was over.
    settled: bool,
}

/// A call of a change operation, its input without the model file's path.
type Call = (&'static str, Value);

/// How far over a Source a new order list for it is placed, in metres.
const ORDERS_ABOVE: f64 = 2.0;

/// set_instance_values' and set_class_values' input: each name's attribute with its value, `null`
/// restoring inheritance.
fn values_of<'v>(values: impl IntoIterator<Item = (&'v str, &'v str, Value)>) -> Value {
    let values: Vec<Value> = values.into_iter().map(|(name, attribute, value)| json!({ "name": name, "attribute": attribute, "value": value })).collect();
    json!({ "values": values })
}

/// The calls that make `instances` ones of the new class `added`, called `name`: the values it
/// takes over, `moved`, come off them.
fn made_a_class(added: Value, name: &str, instances: Vec<&str>, moved: &[&str]) -> Vec<Call> {
    let mut calls = vec![("add_classes", json!({ "classes": [added] }))];
    if !moved.is_empty() {
        let restored = instances.iter().flat_map(|instance| moved.iter().map(|attribute| (*instance, *attribute, Value::Null)));
        calls.push(("set_instance_values", values_of(restored)));
    }
    let classes: Vec<Value> = instances.iter().map(|instance| json!({ "name": instance, "class": name })).collect();
    calls.push(("change_class", json!({ "instances": classes })));
    calls
}

/// The attributes set on an instance itself, by name, those of one's own included.
fn set_on(instance: &crabsim_model::Instance) -> Vec<&str> {
    let own = instance.attributes.own_values.iter().map(|(name, _)| name.as_str());
    Attribute::ALL.into_iter().filter(|&attribute| instance.attributes.is_set(attribute)).map(|attribute| attribute.name()).chain(own).collect()
}

/// An enum's words as a list offers them.
fn words_of(words: &[String]) -> Entries {
    Arc::new(words.iter().map(|word| Offered::from(word.as_str())).collect())
}

/// What the workspace knows about the open model file as it last read it.
#[derive(Clone)]
struct Read {
    stamp: Option<Stamp>,
    hash: String,
    /// The canonical model's hash, as runs of it record it.
    model_hash: Option<String>,
    changed_outside: bool,
    /// The size and time of the files its drafts of libraries have, or would have: a model
    /// changes with its drafts, though its own file may not (ADR 0040).
    drafts: Vec<Option<Stamp>>,
}

pub struct Workspace {
    /// Absent without a folder, or when it couldn't be opened.
    catalogue: Option<std::sync::Arc<Catalogue>>,
    /// Why there is no folder when one was asked for.
    banner: Option<String>,
    models: Vec<ModelEntry>,
    /// The model the window draws and, without problems, runs, laid out. Empty until one is
    /// opened.
    description: ModelDescription,
    /// The same model as its file has it, with its classes and connections, for building.
    model: Model,
    /// What is wrong with it, for a model with problems, which isn't run (ADR 0041).
    flaws: Option<Flaws>,
    /// The stamp of the open model's code its problems were read with (`code_stamp`), and when
    /// it was last looked at: building a module can mend a problem without the file changing.
    code_read: Option<(u64, std::time::Instant)>,
    /// What the code a run needs was last built for.
    built_for: Option<BuiltFor>,
    /// The lines the last rename couldn't be carried into, until the window says so.
    not_renamed: Vec<String>,
    /// A change was saved that can't be undone, until the window says so.
    cant_be_undone: bool,
    /// What answered requests and drafts thrown away did to its libraries, until the window
    /// follows it.
    libraries_changed: LibrariesChanged,
    /// Rows changed by hand during a run, which has them too: by object and attribute, as the model
    /// was given them.
    given_to_run: HashMap<(String, String), crate::tables::Rows>,
    /// The names its decisions are worded with (ADR 0030's decision record), worked out the first
    /// time an MU's decisions are shown.
    decision_names: std::sync::OnceLock<crabsim_model::DecisionNames>,
    /// The same for its attributes of one's own (`attribute_table`).
    attribute_table: std::sync::OnceLock<AttributeTable>,
    /// Its path, until one is opened none.
    opened: Option<String>,
    /// The open file as last read.
    read: Option<Read>,
    /// The open file's model since it changed, not used yet.
    pending: Option<Loaded>,
    unread: Option<Unread>,
    /// The scenario runs play, none for the model as it is.
    playing: Option<Playing>,
    seed: u64,
    /// How long the measuring periods of runs are, a setting of runs rather than of the model.
    measuring_period: SimTime,
    /// The chat's conversation with the agent (ADR 0031), started when the chat is first opened.
    chat: Option<Chat>,
    /// How the agent starts, and the agent chosen and installed (spec issue 174, PR 3).
    agent: ChatAgent,
    /// The agent profile the chat starts its agent with (ADR 0035, spec issue 254, PR 3).
    profile: String,
    /// Why the chat's agent didn't start with that profile, if it didn't.
    profile_refused: Option<String>,
    /// An agent's wish for the Rust that builds code, as last read, and whether the user said
    /// not now (spec issue 156, PR 3b-2).
    rust_wish: RustWish,
    /// How the runs the chat's agent started stand, by id, for their progress bars (spec issue
    /// 174, PR 6).
    runs: std::collections::HashMap<String, RunProgress>,
    /// The crabsim file as `check` last saw it.
    file_seen: Option<FileSeen>,
    /// The CSV files the runs on the canvas read as the crabsim file kept them.
    kept_read: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// What is asked of the catalogue away from the drawing thread.
    behind: Behind,
    /// The changes being saved away from it.
    pub(crate) saving: Saving,
}

/// The user's answer to the request on a card in the chat.
#[derive(Debug, Clone)]
pub struct CardAnswer {
    pub at: usize,
    pub path: String,
    pub request: String,
    answer: crabsim_chat::Answer,
    pub comment: Option<String>,
}

/// What came of a question asked away from the drawing thread.
#[derive(Debug)]
pub enum Came {
    /// Where the open model stands.
    Status(Result<Status, String>),
    /// What a press on Run gave, and where the open model stands after it, or why it was refused.
    Ran(Result<(RunGiven, Status), String>),
    /// The code a run needs is built and the model read again, waiting for `apply_pending`, or it
    /// isn't, and why.
    Built(Result<(), BuildRefused>),
    /// What is wrong with the open model, as `Workspace::validate` gives it.
    Validated(Result<Vec<Issue>, String>),
    /// What `Workspace::read_behind` read.
    Read(crate::saving::Answer),
    /// What came of something asked about the MCP servers in Settings.
    Servers(crate::mcp_servers::Answered),
}

#[derive(Default)]
struct RustWish {
    wanted: Option<String>,
    read_at: Option<std::time::Instant>,
    not_now: bool,
}

/// How often the window looks for an agent's wish for Rust.
const RUST_WISH_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// How a run stands, as `run_status` read from the results store says, for a progress bar under the
/// tool call that started it (spec issue 174, PR 6).
#[derive(Debug, Clone, PartialEq)]
pub struct RunProgress {
    /// queued, running, done, failed, cancelled or interrupted.
    pub state: String,
    pub observations: u32,
    /// How many observations have ended.
    pub ended: u32,
    /// When it was read.
    pub read: std::time::Instant,
}

impl RunProgress {
    /// It won't change any more.
    pub fn finished(&self) -> bool {
        !matches!(self.state.as_str(), "queued" | "running" | UNKNOWN)
    }

    /// How far it has got, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.state == "done" {
            1.0
        } else if self.observations == 0 {
            0.0
        } else {
            self.ended as f32 / self.observations as f32
        }
    }

    /// Such as "run-3: 2 of 5 observations" or "run-3 done".
    pub fn text(&self, run: &str) -> String {
        match self.state.as_str() {
            "queued" => format!("{run} waits for a free thread"),
            "running" => format!("{run}: {} of {} observation{} ended", self.ended, self.observations, if self.observations == 1 { "" } else { "s" }),
            state => format!("{run} {state}"),
        }
    }
}

/// The state of a run the results store doesn't know.
const UNKNOWN: &str = "unknown";

/// How often a run's progress is read again while it goes on.
pub const RUN_READ_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

pub use crate::agents::Starter;

/// The agent profile `name` on the catalogue's folder, or why the chat can't use it.
fn usable_profile(catalogue: &Catalogue, name: &str) -> Result<crabsim_catalogue::Profile, String> {
    match catalogue.profile(name) {
        Some(profile) if profile.problems.is_empty() => Ok(profile),
        Some(profile) => Err(format!("The agent profile {} can't be used: {}. Put that right, or choose another profile.", profile.name, profile.problems.join("; "))),
        None => Err(format!("There is no agent profile {name} any more: choose another.")),
    }
}

/// The project's model files, each with how many problems it has: checking them takes seconds
/// where they are large.
pub(crate) fn list_models(catalogue: &Catalogue) -> Result<Vec<ModelEntry>, String> {
    let listed = catalogue.call("list_models", json!({ "with_problems": true })).map_err(|error| error.to_string())?;
    let entry = |entry: &Value| ModelEntry { path: entry["path"].as_str().unwrap_or_default().to_string(), problems: entry["problems"].as_u64().unwrap_or_default() as usize };
    Ok(listed["problems"].as_array().into_iter().flatten().map(entry).collect())
}

/// The files code reads in the window's runs, noting which came from what the crabsim file kept of
/// them rather than from beside it.
struct Noting {
    files: Arc<dyn crabsim::ModelFiles>,
    kept: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
}

impl crabsim::ModelFiles for Noting {
    fn place(&self, name: &str) -> Result<Arc<str>, String> {
        self.files.place(name)
    }

    fn read(&self, file: &str) -> Result<Option<crabsim::FileFound>, String> {
        let content = crabsim::FileContent { file: file.into(), found: self.files.read(file) };
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if crabsim_catalogue::is_kept(&content) {
            kept.insert(file.to_string());
        } else {
            kept.remove(file);
        }
        content.found
    }
}

impl Workspace {
    /// The workspace on `models`, a models folder, with no model open yet. A folder another window
    /// has, or that can't be opened, leaves the workspace empty, with a banner saying why.
    pub fn open(models: &Path) -> Workspace {
        Workspace::open_with(Settings::new(models, Source::Ui))
    }

    /// As `open`, with the catalogue's settings given, such as another crabsim home for tests.
    pub fn open_with(settings: Settings) -> Workspace {
        let models = settings.models.clone();
        let mut workspace = Workspace::empty();
        match Workspace::try_open(settings) {
            Ok(open) => workspace = open,
            Err(error) if error.kind == ErrorKind::FolderInUse => {
                workspace.banner = Some("Another crabsim window has this models folder open. Open a copy of the folder to work on a variant.".into());
            }
            Err(error) => workspace.banner = Some(format!("The models folder {} can't be opened: {error}", models.display())),
        }
        workspace
    }

    /// The workspace on the project `settings` names, or why it can't be opened.
    pub fn try_open(settings: Settings) -> Result<Workspace, crabsim_catalogue::OperationError> {
        let catalogue = Some(std::sync::Arc::new(Catalogue::open(settings)?));
        let mut workspace = Workspace { catalogue, ..Workspace::empty() };
        workspace.refresh();
        Ok(workspace)
    }

    /// A workspace on no project, as the window starts.
    pub fn empty() -> Workspace {
        Workspace {
            catalogue: None,
            banner: None,
            models: Vec::new(),
            description: ModelDescription::new(),
            model: Model::default(),
            flaws: None,
            code_read: None,
            built_for: None,
            not_renamed: Vec::new(),
            cant_be_undone: false,
            libraries_changed: LibrariesChanged::default(),
            given_to_run: HashMap::new(),
            decision_names: std::sync::OnceLock::new(),
            attribute_table: std::sync::OnceLock::new(),
            opened: None,
            read: None,
            pending: None,
            unread: None,
            playing: None,
            seed: 0,
            measuring_period: DEFAULT_MEASURING_PERIOD,
            chat: None,
            agent: ChatAgent::default(),
            profile: crabsim_catalogue::DEFAULT_PROFILE.to_string(),
            profile_refused: None,
            rust_wish: RustWish::default(),
            runs: std::collections::HashMap::new(),
            kept_read: Arc::default(),
            file_seen: None,
            behind: Behind::default(),
            saving: Saving::default(),
        }
    }

    /// A workspace of its own for one change to the open model, on the same folder and with the
    /// model as the file has it now, to be made away from the drawing thread (`save_behind`).
    pub(crate) fn desk(&self) -> Workspace {
        let (description, model, flaws) = match &self.pending {
            Some(loaded) => (&loaded.description, &loaded.model, &loaded.flaws),
            None => (&self.description, &self.model, &self.flaws),
        };
        Workspace {
            catalogue: self.catalogue.clone(),
            description: description.clone(),
            model: model.clone(),
            flaws: flaws.clone(),
            opened: self.opened.clone(),
            read: self.read.clone(),
            ..Workspace::empty()
        }
    }

    /// Has the open file from now on as `desk` read it after its change.
    pub(crate) fn take_from(&mut self, desk: Workspace) {
        self.read = desk.read;
        self.unread = desk.unread;
        self.pending = desk.pending.or(self.pending.take());
        self.not_renamed.extend(desk.not_renamed);
        self.cant_be_undone |= desk.cant_be_undone;
        self.libraries_changed.moved.extend(desk.libraries_changed.moved);
        self.libraries_changed.discarded.extend(desk.libraries_changed.discarded);
        self.libraries_changed.renamed.extend(desk.libraries_changed.renamed);
        self.libraries_changed.published = desk.libraries_changed.published.or(self.libraries_changed.published.take());
    }

    pub(crate) fn waker(&self) -> Option<Waker> {
        self.behind.waker.clone()
    }

    /// Why the window has no models folder, when one was asked for.
    pub fn banner(&self) -> Option<&str> {
        self.banner.as_deref()
    }

    pub fn has_folder(&self) -> bool {
        self.catalogue.is_some()
    }

    /// Leaves what is the user's rather than a project's, how the chat's agent starts and what wakes
    /// the window, to `next`, the workspace on another project.
    pub(crate) fn hand_over_to(&mut self, next: &mut Workspace) {
        std::mem::swap(&mut self.agent, &mut next.agent);
        next.behind.waker = self.behind.waker.clone();
    }

    /// Why the crabsim file is only looked at, if it is.
    pub fn looking(&self) -> Option<&crabsim_catalogue::Looking> {
        self.catalogue.as_ref()?.looking()
    }

    /// The CSV files the last run on the canvas read as the crabsim file kept them, since they
    /// weren't read beside it.
    pub fn kept_read(&self) -> Vec<String> {
        self.kept_read.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().cloned().collect()
    }

    /// The catalogue on the project, for work away from the drawing thread.
    pub(crate) fn shared_catalogue(&self) -> Option<Arc<Catalogue>> {
        self.catalogue.clone()
    }

    /// The folder's model files, sorted, each with how many problems it has.
    pub fn models(&self) -> &[ModelEntry] {
        &self.models
    }

    /// Lists the folder's model files again.
    pub fn refresh(&mut self) {
        let Some(catalogue) = &self.catalogue else { return };
        let listed = list_models(catalogue);
        self.models_listed(listed);
    }

    /// The model files as `list_models` found them.
    pub(crate) fn models_listed(&mut self, listed: Result<Vec<ModelEntry>, String>) {
        match listed {
            Ok(models) => self.models = models,
            Err(why) => self.banner = Some(format!("The model files can't be listed: {why}")),
        }
    }

    /// Opens the model at `path`, laid out. One with problems opens too, drawn as far as it can be
    /// read, and can be edited but not run (`flaws`). A file that can't be read at all isn't
    /// opened: why is kept for the window to show, and the model open before stays. Returns
    /// whether it opened.
    pub fn open_model(&mut self, path: &str) -> bool {
        self.finish_saving();
        let Some((loaded, read)) = self.load(path) else { return false };
        self.opened = Some(path.to_string());
        self.read = Some(read);
        self.pending = None;
        self.change_taken_in();
        self.unread = None;
        self.playing = None;
        self.use_loaded(loaded);
        // The scenarios that run by themselves do so as the model opens, those that haven't run as
        // they are now (ADR 0043).
        let judges = !self.model.expectations.is_empty() || self.model.requests.iter().any(|request| !request.drafts.is_empty());
        if self.flaws.is_none() && judges {
            self.ask_status_by(|catalogue, path| {
                let read = read_status(catalogue, path)?;
                let due = Status::from_json(&read).to_run_by_themselves();
                if due.is_empty() {
                    return Ok(read);
                }
                // Refused, they wait for a press on Run, which says why.
                Ok(run_scenarios(catalogue, path, &due).map(|ran| ran["status"].clone()).unwrap_or(read))
            });
        }
        true
    }

    fn use_loaded(&mut self, loaded: Loaded) {
        self.given_to_run.clear();
        // The scenario played goes on being played as the model has it now, and one that is gone
        // leaves the model as it is.
        let playing = self.playing.as_ref().and_then(|playing| known_as(&playing.name, &self.model, &loaded.model));
        self.description = loaded.description;
        self.model = loaded.model;
        self.flaws = loaded.flaws;
        self.decision_names = std::sync::OnceLock::new();
        self.attribute_table = std::sync::OnceLock::new();
        self.play(playing.as_deref());
    }

    // ---------- A scenario on the canvas (ADR 0043) ----------

    /// Every run from now on plays the model's scenario called `name`, or the model as it is.
    pub fn play(&mut self, name: Option<&str>) {
        self.playing = name.and_then(|name| {
            let scenario = self.model.scenarios.iter().find(|scenario| scenario.name == name)?;
            // A model with problems isn't run in any scenario.
            let run = if self.flaws.is_some() { Err("the model has problems".to_string()) } else { self.in_scenario(name)?.map(|(inside, description)| Box::new(Run::new(description, inside, scenario.changes.clone()))) };
            Some(Playing { name: name.to_string(), run })
        });
    }

    /// The model as the scenario called `name` runs it, laid out, or why it can't run.
    fn in_scenario(&self, name: &str) -> Option<Result<(crabsim_model::scenario::InScenario, ModelDescription), String>> {
        let first = |problems: Vec<crabsim_model::Problem>| problems.into_iter().next().map_or_else(|| "it can't be read".to_string(), |problem| problem.message);
        let inside = match self.model.in_scenario(name)? {
            Ok(inside) => inside,
            Err(problems) => return Some(Err(first(problems))),
        };
        let project = self.catalogue.as_ref()?.folder().tree();
        Some(match inside.model.to_description_in(project, self.opened.as_deref(), crabsim_model::crabsim_code::Options::default()) {
            Ok(mut description) => {
                lay_out(&mut description);
                Ok((inside, description))
            }
            Err(problems) => Err(first(problems)),
        })
    }

    // ---------- Building the code a run needs (issue 339, question 3) ----------

    /// The library versions whose code a run of the open model builds first, in words: they aren't
    /// built, or were by an older crabsim whose build doesn't serve what the model calls of them.
    /// Until then nothing can run it (`build_to_run`), also in a scenario, whose rows add no code.
    pub fn builds_first(&self) -> &[String] {
        self.flaws.as_ref().map_or(&[], |flaws| &flaws.builds)
    }

    /// Builds them away from the drawing thread, with the Rust it installs first where the user
    /// allowed it, and reads the model again. Answered by `Came::Built`, for the model open
    /// then alone. Asked again while it builds, it goes on.
    pub fn build_to_run(&mut self) {
        let (Some(catalogue), Some(path)) = (self.catalogue.clone(), self.opened.clone()) else { return };
        if self.building().is_some() {
            return;
        }
        let mut desk = self.desk();
        let asked = self.built_for.as_ref().map_or(0, |before| before.asked) + 1;
        self.built_for = Some(BuiltFor { asked, path: path.clone(), what: self.builds_first().to_vec(), installs_rust: catalogue.build_installs_rust(), going: true });
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        self.behind.ask_long(&catalogue, cancel, move |catalogue| {
            let built = catalogue.build_libraries_to_run(&path, &desk.model, &|| cancelled.load(Ordering::Relaxed)).map_err(refused_to_build);
            let read = |desk: &mut Workspace| desk.load(&path).ok_or_else(|| BuildRefused::Said("the model file can't be read any more".to_string()));
            Answer::Built { asked, built: built.and_then(|()| read(&mut desk)).map(|(loaded, read)| Box::new(ReadAgain { loaded, read })) }
        });
    }

    /// What is being built for a run of the open model, in words.
    pub fn building(&self) -> Option<&[String]> {
        self.built_for.as_ref().filter(|built| built.going && self.opened.as_ref() == Some(&built.path)).map(|built| built.what.as_slice())
    }

    /// Whether Rust is installed first for what is being built, which takes minutes.
    pub fn installing_rust_to_build(&self) -> bool {
        self.building().is_some() && self.built_for.as_ref().is_some_and(|built| built.installs_rust)
    }

    /// Takes the model read again once its code is built, to be used by `apply_pending`: what a run
    /// can't start for is said otherwise.
    fn take_built(&mut self, built: Result<Box<ReadAgain>, BuildRefused>) -> Result<(), BuildRefused> {
        let ReadAgain { loaded, read } = *built?;
        if self.pending.is_some() || self.being_saved() || self.read.as_ref().is_none_or(|known| known.hash != read.hash || known.drafts != read.drafts) {
            // What was read is older than what the window has: its code is looked at anew.
            self.code_read = self.code_read.map(|(_, at)| (0, at));
            return Err(BuildRefused::Said("the model changed meanwhile. Start it again".to_string()));
        }
        let count = loaded.flaws.as_ref().map_or(0, |flaws| flaws.issues.len());
        if let Some(entry) = self.models.iter_mut().find(|entry| self.opened.as_deref() == Some(&entry.path)) {
            entry.problems = count;
        }
        self.read = Some(read);
        self.pending = Some(loaded);
        Ok(())
    }

    /// How large the window draws an instance of `class`, from one the model has, or as
    /// a class of its kind starts.
    pub fn size_drawn(&self, class: &str) -> Dimensions {
        let like = self.model.instances.iter().position(|instance| instance.class == class);
        match like.map(|id| id as u32).filter(|&id| id < self.description.object_count()) {
            Some(id) => self.description.dimensions(id),
            None => Dimensions::default_for(self.built_in_of(class).and_then(crate::help::kind_of).unwrap_or(ObjectKind::Station)),
        }
    }

    /// The scenario runs play, none for the model as it is.
    pub fn playing(&self) -> Option<&Playing> {
        self.playing.as_ref()
    }

    /// Why nothing runs, for a scenario chosen that can't run in a model that could.
    pub fn cannot_play(&self) -> Option<String> {
        let playing = self.playing.as_ref().filter(|_| self.flaws.is_none())?;
        let why = playing.run.as_ref().err()?;
        Some(format!("\"{}\" can't run: {why}", playing.name))
    }

    /// What Results shows of the scenario played, beside its last check: `state` is the run's last
    /// full state, with `results` worked out from it.
    pub fn beside_the_last_check(&self, state: Option<&crabsim::RunState>, results: Option<&crate::view::Results>, status: Option<&Status>) -> Option<crate::playing::Beside> {
        let playing = self.playing.as_ref()?;
        // During a run the file may have it under another name by now, which `status` knows it by.
        let name = known_as(&playing.name, &self.model, self.latest()).unwrap_or_else(|| playing.name.clone());
        Some(playing.beside(&name, state, results, status))
    }

    /// What the scenario played changes about object `index` in the run, each value in words.
    pub fn changed_in_play(&self, index: usize) -> Vec<String> {
        let playing = self.playing.as_ref();
        playing.and_then(|playing| Some(playing.run.as_ref().ok()?.changes_to(&playing.name, &self.model, index))).unwrap_or_default()
    }

    /// What is wrong with the model the window draws, `None` for one that can run.
    pub fn flaws(&self) -> Option<&Flaws> {
        self.flaws.as_ref()
    }

    /// How many problems the open model file has as it is now, which during a run may be a later
    /// one than the run's.
    pub fn problem_count(&self) -> usize {
        self.latest_flaws().map_or(0, |flaws| flaws.issues.len())
    }

    /// The open file's flaws as it is now, waiting to be used or in use.
    fn latest_flaws(&self) -> Option<&Flaws> {
        self.pending.as_ref().map_or(self.flaws.as_ref(), |loaded| loaded.flaws.as_ref())
    }

    /// The open file's model as it is now, waiting to be used or in use.
    pub fn latest(&self) -> &Model {
        self.pending.as_ref().map_or(&self.model, |loaded| &loaded.model)
    }

    /// The lines the last rename couldn't be carried into, since crabsim can't read them, once.
    pub fn take_not_renamed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.not_renamed)
    }

    /// Whether a change was saved that can't be undone, since the change history couldn't be
    /// written (ADR 0048), once.
    pub fn take_cant_be_undone(&mut self) -> bool {
        std::mem::take(&mut self.cant_be_undone)
    }

    /// Notes what the answer to a change says of undoing it.
    fn note_undo(&mut self, answered: &Value) {
        self.cant_be_undone |= answered["cant_be_undone"].is_string();
    }

    /// What became of the open model's libraries since this was last asked, for what the window
    /// shows of them to follow.
    pub fn take_libraries_changed(&mut self) -> LibrariesChanged {
        std::mem::take(&mut self.libraries_changed)
    }

    /// Keeps what an answer to a request of the open model did to its libraries, as
    /// `answer_request` gives it.
    fn note_libraries(&mut self, answered: &Value) {
        let published = &answered["published"];
        if let Some(library) = published["library"].as_str() {
            let in_model = |path: &Value| path.as_str().map(|path| format!("{library}{}{path}", crabsim_model::PATH_SEPARATOR));
            self.libraries_changed.moved.extend(published["moved"].as_array().into_iter().flatten().filter_map(|moved| Some((in_model(&moved["from"])?, in_model(&moved["to"])?))));
            self.libraries_changed.renamed.extend(published["was"].as_str().map(|was| (was.to_string(), library.to_string())));
        }
        self.libraries_changed.discarded.extend(answered["draft_discarded"].as_str().map(str::to_string));
        self.libraries_changed.published = crate::shared_libraries::published_words(answered).or(self.libraries_changed.published.take());
    }

    // ---------- Scenarios and agreeing (ADR 0030, ADR 0043) ----------

    /// Where the open model stands: its scenarios, requests, expectations and next step.
    pub fn status(&self) -> Result<Status, String> {
        let path = self.opened.as_deref().ok_or("no model file is open")?;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        Ok(self.status_of(&read_status(catalogue, path)?))
    }

    /// `get_status`'s answer for the open model, with what a waiting request about a library lets
    /// the user choose, worked out from the model.
    fn status_of(&self, read: &Value) -> Status {
        let mut status = Status::from_json(read);
        for (line, request) in status.requests.iter_mut().zip(read["requests"].as_array().into_iter().flatten()) {
            if line.awaits_user() {
                line.choices = RequestChoices::of(request, |library, version| self.versions_meeting(library, version, &BTreeMap::new()));
            }
        }
        status
    }

    /// Judges the open model's layout rules as its file has them now, for a workspace of
    /// `read_behind`: overlaps on a very large model take some tenths of a second.
    pub fn judge_rules(&self, question: crate::layout_rules::Question) -> crate::layout_rules::Answer {
        question.judge(self.latest(), self.catalogue.as_ref().map(|catalogue| catalogue.folder().tree()))
    }

    /// Runs these scenarios of the open model, by name, in the background (`run_scenarios`): one
    /// already checked as it is, or being run, gives that run rather than a new one. None run if
    /// one of them can't.
    pub fn run_scenarios(&self, names: &[String]) -> Result<RunGiven, String> {
        let path = self.opened.as_deref().ok_or("no model file is open")?;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        run_scenarios(catalogue, path, names).map(|ran| RunGiven::from_json(&ran))
    }

    // ---------- Asked away from the drawing thread ----------

    /// How the window is woken for a frame once an answer came.
    pub fn set_waker(&mut self, waker: Waker) {
        self.behind.waker = Some(waker);
    }

    /// Asks where the open model stands, answered by `came` some frames later: on a very large
    /// model it takes seconds the first time after a change. While it is being worked out it is
    /// worked out once more after, so what comes last is of the model as it is.
    pub fn ask_status(&mut self) {
        self.ask_status_by(read_status);
    }

    fn ask_status_by(&mut self, read: impl FnOnce(&Catalogue, &str) -> Result<Value, String> + Send + 'static) {
        if let (Some(path), Some(catalogue)) = (self.opened.clone(), &self.catalogue) {
            self.behind.ask_status(catalogue, &path.clone(), move |catalogue| read(catalogue, &path));
        }
    }

    /// How long where the open model stands has been worked out for, if it is.
    pub fn status_asked_for(&self) -> Option<std::time::Duration> {
        self.behind.reading_for(self.opened.as_deref()?)
    }

    /// As `run_scenarios`, away from the drawing thread, answered by `came`.
    pub fn ask_to_run(&mut self, names: &[String]) {
        if let (Some(path), Some(catalogue)) = (self.opened.clone(), &self.catalogue) {
            let names = names.to_vec();
            self.behind.ask(catalogue, move |catalogue| {
                let ran = run_scenarios(catalogue, &path, &names);
                Answer::Ran { path, ran }
            });
        }
    }

    /// What came of the questions about the open model since the last call.
    pub fn came(&mut self) -> Vec<Came> {
        let mut came = Vec::new();
        for answer in self.behind.take() {
            match answer {
                Answer::Status { asked, read } => {
                    if let Some(again) = self.behind.answered(asked) {
                        came.push(Came::Status(read.map(|read| self.status_of(&read))));
                        if again {
                            self.ask_status();
                        }
                    }
                }
                Answer::Ran { path, ran } if self.opened.as_deref() == Some(&path) => {
                    came.push(Came::Ran(ran.map(|ran| (RunGiven::from_json(&ran), self.status_of(&ran["status"])))));
                }
                Answer::Ran { .. } => {}
                Answer::Validated { asked, found } => {
                    if self.behind.validating.take_if(|validating| *validating == asked).is_some() {
                        came.push(Came::Validated(found.map(|found| self.issues_of(&found))));
                    }
                }
                Answer::Built { asked, built } => {
                    // One for a model not open any more starts nothing.
                    let Some(built_for) = self.built_for.as_mut().filter(|built_for| built_for.asked == asked) else { continue };
                    built_for.going = false;
                    if self.opened.as_ref() == Some(&built_for.path) {
                        came.push(Came::Built(self.take_built(built)));
                    }
                }
                Answer::Read(read) => came.push(Came::Read(read)),
                Answer::Servers(answered) => {
                    self.tell_of_servers(&answered.read);
                    came.push(Came::Servers(answered));
                }
                Answer::Requests(read) => {
                    self.behind.requests = false;
                    if let Some(chat) = self.chat.as_mut() {
                        for (path, status) in &read {
                            chat.conversation_mut().read_requests(path, status);
                        }
                    }
                }
            }
        }
        came
    }

    /// Whether the requests of the chat's agent are being read.
    pub fn reading_requests(&self) -> bool {
        self.behind.requests
    }

    /// Answers the waiting request `request` of the open model: `accept` it, its drafts then
    /// agreed; `ask_for_changes`, saying which in `comment`; or `decline` it, saying why. It goes
    /// through an agent's claim, which the agent keeps, and isn't a change to the model, so the
    /// agent isn't refused for it and a check of the model stays current.
    pub fn answer(&mut self, request: &str, answer: &str, comment: Option<&str>) -> Result<(), Refusal> {
        self.answer_with(request, answer, comment, &AcceptedWith::default())
    }

    /// As `answer`, accepting a request about a library with the user's own choices, where they
    /// changed what its agent proposed (ADR 0040).
    pub fn answer_with(&mut self, request: &str, answer: &str, comment: Option<&str>, with: &AcceptedWith) -> Result<(), Refusal> {
        let path = self.opened.clone().ok_or(Refusal::NoModel)?;
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        let mut input = json!({ "path": path, "request": request, "answer": answer });
        if let Some(comment) = comment.map(str::trim).filter(|comment| !comment.is_empty()) {
            input["comment"] = json!(comment);
        }
        if let Some(versions) = &with.versions {
            input["versions"] = json!(versions);
        }
        if let Some(clashes) = &with.clashes {
            input["clashes"] = json!(clashes);
        }
        if let Some(name) = &with.publish_as {
            input["publish_as"] = json!(name);
        }
        let answered = catalogue.call("answer_request", input).map_err(|error| match error.kind {
            ErrorKind::Locked => Refusal::Locked(error.message),
            ErrorKind::Conflict => Refusal::PublishedMeanwhile(error.message),
            _ => Refusal::Invalid(error.to_string().replace(" → ", " to ")),
        })?;
        self.note_libraries(&answered);
        self.note_undo(&answered);
        self.tell_the_chat();
        Ok(())
    }

    /// Changes the draft `id` of the waiting request `request` to `text`, from `was`, its text as
    /// the window read it (spec issue 172, PR 4). Part of answering, it goes through an agent's
    /// claim, which the agent keeps, and doesn't refuse the agent's next change; the agent is told
    /// through the request's thread. Refused with the agent's new text if it revised the draft
    /// since.
    pub fn change_draft(&mut self, request: &str, id: &str, was: &str, text: &str) -> Result<(), DraftRefusal> {
        self.draft_change(request, id, "set_draft", json!({ "request": request, "id": id, "draft": { "text": text }, "was": was }))
    }

    /// Removes the draft `id` of the waiting request `request`, as `change_draft` changes one.
    pub fn remove_draft(&mut self, request: &str, id: &str, was: &str) -> Result<(), DraftRefusal> {
        self.draft_change(request, id, "remove_draft", json!({ "request": request, "id": id, "was": was }))
    }

    /// Takes the scenario called `name` out of the waiting request `request`: one it proposes, or
    /// one of the model's it would remove.
    pub fn remove_scenario_draft(&mut self, request: &str, name: &str) -> Result<(), DraftRefusal> {
        self.draft_change(request, name, "remove_draft", json!({ "request": request, "scenario": name }))
    }

    fn draft_change(&mut self, request: &str, id: &str, operation: &str, mut input: Value) -> Result<(), DraftRefusal> {
        let path = self.opened.clone().ok_or(DraftRefusal::Refused(Refusal::NoModel))?;
        let catalogue = self.catalogue.as_ref().ok_or(DraftRefusal::Refused(Refusal::NoModel))?;
        input["path"] = json!(path);
        match catalogue.call(operation, input) {
            Ok(changed) => self.note_undo(&changed),
            Err(error) if error.kind == ErrorKind::Conflict => {
                let now = self.status().ok().and_then(|status| status.request(request)?.drafts.iter().find(|draft| draft.id == id).map(|draft| draft.text.clone()));
                return Err(match now {
                    Some(now) => DraftRefusal::Revised(now),
                    None => DraftRefusal::Refused(Refusal::Invalid(error.message)),
                });
            }
            Err(error) => return Err(DraftRefusal::Refused(refusal_of(error))),
        }
        self.tell_the_chat();
        Ok(())
    }

    /// Has the chat show a request of the open model answered or revised in the window, and give
    /// it to its agent if it hosts it. An answer saved away from the drawing thread doesn't
    /// reach the chat by itself, so the window says it here.
    pub fn tell_the_chat(&mut self) {
        if let (Some(chat), Some(path)) = (self.chat.as_mut(), self.opened.as_deref()) {
            chat.conversation_mut().answered_elsewhere(path);
        }
    }

    /// Adds a line of the user's own, agreed at once (`add_expectations`). `take_over` makes the
    /// change while an agent holds the model, which keeps its claim.
    pub fn add_line(&mut self, line: &LineEdit, take_over: bool) -> Result<(), Refusal> {
        let mut added = json!({ "text": line.text.trim(), "scenarios": line.scenarios });
        for (key, value) in [("source", &line.source), ("assumptions", &line.assumptions)] {
            if !value.trim().is_empty() {
                added[key] = json!(value.trim());
            }
        }
        self.change("add_expectations", json!({ "expectations": [added] }), take_over)
    }

    /// Changes the agreed line `id` to what `line` gives, its empty fields taking out what it had
    /// (`set_expectation`).
    pub fn change_line(&mut self, id: &str, line: &LineEdit, take_over: bool) -> Result<(), Refusal> {
        let change = json!({ "id": id, "text": line.text.trim(), "scenarios": line.scenarios, "source": line.source.trim(), "assumptions": line.assumptions.trim() });
        self.change("set_expectation", change, take_over)
    }

    /// Adds a layout rule of the user's own, agreed at once. It counts in no scenario.
    pub fn add_rule(&mut self, rule: &RuleEdit, take_over: bool) -> Result<(), Refusal> {
        self.add_line(&line_of(rule), take_over)
    }

    /// Changes the agreed layout rule `id` to what `rule` gives, as `change_line` does a line.
    pub fn change_rule(&mut self, id: &str, rule: &RuleEdit, take_over: bool) -> Result<(), Refusal> {
        self.change_line(id, &line_of(rule), take_over)
    }

    /// Removes the agreed line `id` (`remove_expectations`).
    pub fn remove_line(&mut self, id: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("remove_expectations", json!({ "ids": [id] }), take_over)
    }

    /// Adds a scenario, as the model is until it has changed values (`add_scenario`).
    pub fn add_scenario(&mut self, edit: &ScenarioEdit, take_over: bool) -> Result<(), Refusal> {
        let mut added = edit.checked().map_err(Refusal::Invalid)?;
        added["name"] = json!(edit.name.trim());
        self.change("add_scenario", added, take_over)
    }

    /// Changes the scenario called `name`: its name, with the expectations that count in it, and
    /// its settings (`set_scenario`).
    pub fn change_scenario(&mut self, name: &str, edit: &ScenarioEdit, take_over: bool) -> Result<(), Refusal> {
        let mut change = edit.checked().map_err(Refusal::Invalid)?;
        change["name"] = json!(name);
        if edit.name.trim() != name {
            change["to"] = json!(edit.name.trim());
        }
        self.change("set_scenario", change, take_over)
    }

    /// Gives the scenario called `name` this many runs.
    pub fn set_scenario_runs(&mut self, name: &str, runs: u32, take_over: bool) -> Result<(), Refusal> {
        self.change("set_scenario", json!({ "name": name, "observations": runs }), take_over)
    }

    /// Gives the scenario called `name` these changed values in place of those it has.
    pub fn set_scenario_rows(&mut self, name: &str, rows: &[crabsim_model::ChangedValue], take_over: bool) -> Result<(), Refusal> {
        let rows: Vec<Value> = rows.iter().map(crate::scenarios::row_json).collect();
        self.change("set_scenario", json!({ "name": name, "changes": rows }), take_over)
    }

    /// Makes a change to the scenario's table: refused where it adds a problem to the scenario.
    pub fn change_scenario_table(&mut self, name: &str, change: &crate::scenario_table::Change, take_over: bool) -> Result<(), Refusal> {
        let rows = change.on(self.latest(), name).map_err(Refusal::Invalid)?;
        if self.latest().scenario(name).is_some_and(|scenario| scenario.changes == rows) {
            return Ok(());
        }
        self.set_scenario_rows(name, &rows, take_over)
    }

    /// Removes the scenario called `name` (`remove_scenario`): refused while an expectation counts
    /// in it alone.
    pub fn remove_scenario(&mut self, name: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("remove_scenario", json!({ "name": name }), take_over)
    }

    /// Removes requests, in one change: a request that stands leaves its agreed lines to the user
    /// as their own (`withdraw_request`).
    pub fn remove_requests(&mut self, ids: &[String], take_over: bool) -> Result<(), Refusal> {
        self.together(ids.iter().map(|id| ("withdraw_request", json!({ "id": id }))).collect(), take_over)
    }

    /// The forms of an expectation and of a line about each entering MU, with examples, as the
    /// `syntax` operation gives them.
    pub fn syntax(&self) -> Result<Vec<Syntax>, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        ["expectation", "entering_mu"].iter().map(|kind| catalogue.call("syntax", json!({ "kind": kind })).map(|syntax| Syntax::from_json(&syntax)).map_err(|error| error.to_string())).collect()
    }

    /// The mix the open model sends to the Stations of a needed line, by its id and text, in
    /// words (spec issue 255), worked out without a run through `query_model`'s `mix`.
    pub fn check_mix(&self, id: &str, text: &str) -> Result<Vec<String>, String> {
        let check = crabsim_model::expect::Check::parse(text).map_err(|error| error.to_string())?;
        let to = check.named().ok_or("the line names no class")?;
        let answer = self.query(json!({ "kind": "mix", "to": to }))?;
        Ok(crate::status::mix_words(&answer, id))
    }

    /// How many of the open model's requests wait for the user's answer, from the model file as
    /// the window last read it, so the top bar says so without reading the status.
    pub fn waiting_for_user(&self) -> usize {
        self.latest().requests.iter().filter(|request| request.waiting_for() == Some(crabsim_model::WaitingFor::User)).count()
    }

    /// Waits for the checks and runs this window started, for tests.
    pub fn wait_for_runs(&self) {
        self.behind.wait();
        if let Some(catalogue) = &self.catalogue {
            catalogue.wait_for_runs();
        }
    }

    /// The model file at `path`, laid out, with what is wrong with it, and what was read. None if it
    /// can't be read at all, why being kept.
    fn load(&mut self, path: &str) -> Option<(Loaded, Read)> {
        let catalogue = self.catalogue.as_ref()?;
        let stamped = model_stamp(catalogue, path);
        let read = catalogue.call("read_model", json!({ "path": path }));
        self.load_read(path, stamped, read)
    }

    /// `load`, of what `read_model` gave once the file had the stamp `stamped`.
    fn load_read(&mut self, path: &str, mut stamped: Option<Stamp>, mut read: Result<Value, crabsim_catalogue::OperationError>) -> Option<(Loaded, Read)> {
        let catalogue = self.catalogue.as_ref()?;
        let stamp = || model_stamp(catalogue, path);
        // Only a valid model, so JSON, has a hash of its own.
        let is_json = |read: &Value| read["model_hash"].is_string() || serde_json::from_str::<Value>(read["text"].as_str().unwrap_or_default()).is_ok();
        // A file read while something writes it isn't JSON for that moment: it gets one more look.
        if read.as_ref().is_ok_and(|read| !is_json(read)) {
            std::thread::sleep(READ_AGAIN);
            stamped = stamp();
            read = catalogue.call("read_model", json!({ "path": path }));
        }
        let read = match read {
            Ok(read) => read,
            Err(error) => {
                self.unread = Some(Unread { path: path.to_string(), why: error.to_string() });
                return None;
            }
        };
        let text = read["text"].as_str().unwrap_or_default();
        let mut known = Read {
            drafts: Vec::new(),
            stamp: stamped,
            hash: read["file_hash"].as_str().unwrap_or_default().to_string(),
            model_hash: read["model_hash"].as_str().map(str::to_owned),
            changed_outside: read["changed_outside"] == true,
        };
        // A model runs with its code, from the folder's `code/` (ADR 0029): a module that can't be
        // loaded, or a hook that doesn't fit its function, is a problem like any other.
        let tree = catalogue.folder().tree();
        let what_was_read = catalogue.read_text(path, text);
        let (model, mut problems) = (what_was_read.model.clone(), what_was_read.problems.clone());
        known.drafts = draft_files(catalogue, path, &model).iter().map(|file| tree.stamp(file)).collect();
        let not_json = !is_json(&read);
        // Folders never reach a run, so the description stays as it was when only they changed.
        // One with code is built again, since a module may have been rebuilt meanwhile.
        let mut builds = Vec::new();
        let mut built = (self.opened.as_deref() == Some(path) && problems.is_empty() && !model.has_code()).then(|| self.built_already(&model)).flatten();
        if built.is_none() && problems.is_empty() {
            match model.to_description_in(tree, Some(path), crabsim_model::crabsim_code::Options::default()) {
                Ok(description) => built = Some(description),
                Err(found) => {
                    builds = catalogue.libraries_to_build(path, &model);
                    problems = found;
                }
            }
        }
        let (mut description, flaws) = match built {
            Some(description) => (description, None),
            None => {
                let sketch = model.sketch();
                (sketch.description, Some(Flaws { not_json, builds, ..Flaws::new(&problems, &model, sketch.placeholders, sketch.connections) }))
            }
        };
        lay_out(&mut description);
        // The list says the same as the model open, without counting every file again.
        let count = flaws.as_ref().map_or(0, |flaws| flaws.issues.len());
        if let Some(entry) = self.models.iter_mut().find(|entry| entry.path == path) {
            entry.problems = count;
        }
        Some((Loaded { description, model, flaws }, known))
    }

    /// The description of the open model as last read, when `model` differs from it in its folders
    /// at most.
    fn built_already(&self, model: &Model) -> Option<ModelDescription> {
        let (was, description) = match &self.pending {
            Some(loaded) => (&loaded.model, &loaded.description),
            None => (&self.model, &self.description),
        };
        let same = self.latest_flaws().is_none() && Model { folders: model.folders.clone(), ..was.clone() } == *model;
        same.then(|| description.clone())
    }

    /// Whether the open model file changed since it was last read: cheap when it didn't, since it
    /// compares the file's size and modified time first. A different model, which may have
    /// problems, waits in `pending` until the window uses it with `apply_pending`. Each change is
    /// reported once. While a change is being saved the file isn't looked at: what it did to it
    /// is reported once it was taken in (`saved`).
    pub fn check(&mut self) -> Option<ModelChange> {
        if let Some(change) = self.change_taken_in() {
            return Some(change);
        }
        if self.being_saved() {
            return None;
        }
        let path = self.opened.clone()?;
        // A model with problems may be mended by code outside the file, in crabsim's own folder.
        if self.file_unchanged() && self.latest_flaws().is_none() {
            return None;
        }
        let catalogue = self.catalogue.clone()?;
        let stamp = model_stamp(&catalogue, &path);
        let code_changed = self.its_code_changed();
        let drafts: Vec<Option<Stamp>> = self.draft_files().iter().map(|file| catalogue.folder().tree().stamp(file)).collect();
        let drafts_changed = self.read.as_ref().is_some_and(|read| read.drafts != drafts);
        let read = self.read.as_mut()?;
        // A file gone, said once, waits to come back.
        if (stamp.is_some() || read.hash.is_empty()) && read.stamp == stamp && !code_changed && !drafts_changed {
            return None;
        }
        read.stamp = stamp;
        read.drafts = drafts;
        let now = self.catalogue.as_ref()?.call("read_model", json!({ "path": path }));
        let hash = now.as_ref().ok().and_then(|now| now["file_hash"].as_str());
        if !code_changed && !drafts_changed && hash == Some(self.read.as_ref()?.hash.as_str()) {
            return None;
        }
        match self.load_read(&path, stamp, now) {
            Some((loaded, read)) => {
                // Its code changed but not what is wrong with it: there is nothing new to draw.
                let same = code_changed && !drafts_changed && self.read.as_ref().is_some_and(|known| known.hash == read.hash) && self.latest_flaws() == loaded.flaws.as_ref();
                self.read = Some(read);
                self.unread = None;
                if same {
                    return None;
                }
                self.pending = Some(loaded);
                Some(ModelChange::Changed)
            }
            None => {
                self.read.as_mut()?.hash = String::new();
                Some(ModelChange::CantBeRead)
            }
        }
    }

    /// Whether the project is a crabsim file that is on the disk as it was when it was last looked
    /// into, so nothing in it changed.
    fn file_unchanged(&mut self) -> bool {
        let Some(file) = self.catalogue.as_ref().and_then(|catalogue| catalogue.folder().crabsim_file()) else { return false };
        let stamps = stamps_of(file);
        match &mut self.file_seen {
            Some(seen) if seen.stamps == stamps => {
                let settled = seen.settled;
                seen.settled = seen.since.elapsed() >= SETTLED;
                settled
            }
            _ => {
                self.file_seen = Some(FileSeen { stamps, since: std::time::Instant::now(), settled: false });
                false
            }
        }
    }

    /// Whether the code of an open model with problems changed since it was last read, looked at
    /// once a second: a module built mends a problem without the model file changing.
    fn its_code_changed(&mut self) -> bool {
        // What is built for a run is read with it (`build_to_run`).
        if self.latest_flaws().is_none() || self.building().is_some() {
            self.code_read = None;
            return false;
        }
        let known = match &self.code_read {
            Some((_, at)) if at.elapsed() < CODE_LOOKED_AT => return false,
            Some((known, _)) => Some(*known),
            None => None,
        };
        let now = self.code_stamp();
        self.code_read = Some((now, std::time::Instant::now()));
        known.is_some_and(|known| known != now)
    }

    /// The files this model's drafts of libraries have, or would have.
    fn draft_files(&self) -> Vec<String> {
        let (Some(catalogue), Some(opened)) = (self.catalogue.as_ref(), self.opened.as_deref()) else { return Vec::new() };
        draft_files(catalogue, opened, self.latest())
    }

    /// What the window watches beside the model file: the files of its drafts of libraries and,
    /// while it has problems, the folders of its code, where a module built can mend one. Of a
    /// crabsim file, all of which changes with everything in it, its log.
    pub fn watched_beside(&self) -> Vec<PathBuf> {
        let Some(catalogue) = &self.catalogue else { return Vec::new() };
        if let Some(file) = catalogue.folder().crabsim_file() {
            return vec![log_of(file)];
        }
        let mut watched: Vec<PathBuf> = self.draft_files().iter().map(|file| catalogue.folder().tree().place_of(file)).collect();
        watched.extend(self.watched_code());
        watched
    }

    fn watched_code(&self) -> Vec<PathBuf> {
        let (Some(catalogue), Some(opened), Some(_)) = (self.catalogue.as_ref(), self.opened.as_deref(), self.latest_flaws()) else { return Vec::new() };
        let root = catalogue.folder().root();
        vec![root.join(crabsim_model::CODE_FOLDER), root.join(crabsim_model::model_code_folder(opened))]
    }

    /// The open model file's hash as last read, which changes with every change to it.
    pub fn file_hash(&self) -> Option<&str> {
        self.read.as_ref().map(|read| read.hash.as_str())
    }

    /// The open model's canonical hash as last read, as runs of it record it, to tell a run of an
    /// older version of it.
    pub fn model_hash(&self) -> Option<&str> {
        self.read.as_ref().and_then(|read| read.model_hash.as_deref())
    }

    /// Whether the open file's model changed and the window hasn't used it yet.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Whether a run of the changed model would differ from one of the model the window uses. What
    /// is expected of it, the requests and the texts that only describe it don't reach a run.
    pub fn pending_runs_differently(&self) -> bool {
        let Some(loaded) = &self.pending else { return false };
        let new = &loaded.model;
        let Model { schema: _, description: _, layout: _, enums, classes, folders: _, instances, connections, hooks, libraries, expectations: _, requests: _, scenarios, linked, version_choices, meetings, texts_replaced: _ } = &self.model;
        let same_instances = instances.len() == new.instances.len() && instances.iter().zip(&new.instances).all(|(before, after)| before == after || self.runs_alike(before, after));
        !same_instances
            || (enums, classes, connections, hooks, scenarios) != (&new.enums, &new.classes, &new.connections, &new.hooks, &new.scenarios)
            || (libraries, linked, version_choices, meetings) != (&new.libraries, &new.linked, &new.version_choices, &new.meetings)
    }

    /// Whether an object that changed is the same to the run: rows changed by hand are in both, and
    /// which CSV file a table remembers is nothing to a run.
    fn runs_alike(&self, before: &crabsim_model::Instance, after: &crabsim_model::Instance) -> bool {
        let (mut before, mut after) = (before.clone(), after.clone());
        for ((_, attribute), given) in self.given_to_run.iter().filter(|((object, _), _)| *object == after.name) {
            if attribute == crabsim_model::Attribute::Rows.name() {
                if after.attributes.rows.as_ref() == Some(given) {
                    (before.attributes.rows, after.attributes.rows) = (None, None);
                }
            } else if after.attributes.own_values.iter().any(|(name, value)| name == attribute && matches!(value, OwnValue::List(rows) if rows == given)) {
                before.attributes.own_values.retain(|(name, _)| name != attribute);
                after.attributes.own_values.retain(|(name, _)| name != attribute);
            }
        }
        (before.attributes.csv_file, after.attributes.csv_file) = (None, None);
        before == after
    }

    /// Notes that the run that goes on has the rows the model has of `table` now, both changed by
    /// hand.
    pub fn given_to_run(&mut self, table: &str) {
        let Ok(open) = self.latest().open_table(table) else { return };
        if open.instance {
            self.given_to_run.insert((open.owner, open.attribute), open.whole);
        }
    }

    /// Uses the changed model: `description` and `session` give it from now on. Gives the
    /// instances the change touched, by name, which the window lights up (spec issue 174, PR 2).
    pub fn apply_pending(&mut self) -> Vec<String> {
        let Some(loaded) = self.pending.take() else { return Vec::new() };
        let touched = crate::history::touched(&self.model, &loaded.model);
        self.use_loaded(loaded);
        touched
    }

    /// Every attribute the instance's built-in class has, with its value and where it comes
    /// from, as `get_attributes` gives them, then those of one's own its classes declare.
    pub fn attributes(&self, instance: &str) -> Result<Vec<AttributeView>, String> {
        let mut values = self.attributes_of(json!({ "instance": instance }))?;
        // Attributes of one's own are declared on classes alone (ADR 0044).
        values.retain(|view| view.attribute != crabsim_model::Attribute::OwnAttributes.name());
        Ok(values)
    }

    /// Every attribute a class gives its instances, with its value and where it comes from: the
    /// class itself, a class it derives from, or built in. `class` may be a built-in class. Of the
    /// attributes of one's own, `own_attributes` has those the class declares, each with the value
    /// it gives there, and those of the classes it derives from stand on their own.
    pub fn class_attributes(&self, class: &str) -> Result<Vec<AttributeView>, String> {
        let declares: Vec<&str> = self.declares(class);
        let mut values = self.attributes_of(json!({ "class": class }))?;
        values.retain(|view| !declares.contains(&view.attribute.as_str()));
        for view in values.iter_mut().filter(|view| view.attribute == Attribute::OwnAttributes.name()) {
            if let Some(Value::Object(declared)) = view.value.as_mut() {
                declared.retain(|name, _| declares.contains(&name.as_str()));
            }
            view.value.take_if(|_| declares.is_empty());
            view.from = if declares.is_empty() { ValueFrom::NotSet } else { ValueFrom::Instance };
        }
        // What the class sets itself is set here, as on an instance.
        for view in &mut values {
            if view.from == ValueFrom::Class(class.to_string()) {
                view.from = ValueFrom::Instance;
            }
        }
        Ok(values)
    }

    /// Sets an attribute on a class of the model's own, which every instance following it and
    /// not setting it itself then takes.
    pub fn set_class_attribute(&mut self, class: &str, attribute: &str, value: Value, take_over: bool) -> Result<(), Refusal> {
        let found = self.latest().class(class);
        let gone = found.map_or_else(Vec::new, |class| self.given_up(&class.attributes, &class.parent, attribute, &value));
        let (library, class) = self.placed(class);
        let values = gone.into_iter().chain([(attribute, value)]).map(|(attribute, value)| (class.as_str(), attribute, value));
        self.change_in(library, "set_class_values", values_of(values), take_over)
    }

    /// Takes an attribute set on a class back to what its parent gives.
    pub fn restore_class_attribute(&mut self, class: &str, attribute: &str, take_over: bool) -> Result<(), Refusal> {
        self.set_class_attribute(class, attribute, Value::Null, take_over)
    }

    /// The attributes of one's own that `class` declares itself, by name.
    fn declares(&self, class: &str) -> Vec<&str> {
        let class = self.latest().classes.iter().find(|known| known.name == class);
        class.and_then(|class| class.attributes.own_attributes.as_ref()).into_iter().flatten().map(|own| own.name.as_str()).collect()
    }

    fn attributes_of(&self, target: Value) -> Result<Vec<AttributeView>, String> {
        let path = self.opened.as_deref().ok_or("no model file is open")?;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let mut got = catalogue.call("get_attributes", json!({ "path": path, "target": target, "all": true })).map_err(|error| error.to_string())?;
        // The attributes of one's own after the built-in ones, whose names none of them can have.
        let mut own: Vec<Value> = got["own"].as_array_mut().map(std::mem::take).unwrap_or_default();
        let mut built_in: Vec<Value> = got["attributes"].as_array_mut().map(std::mem::take).unwrap_or_default();
        Ok(built_in
            .iter_mut()
            .chain(own.iter_mut())
            .map(|attribute| AttributeView {
                attribute: attribute["attribute"].as_str().unwrap_or_default().to_string(),
                // Taken rather than copied: a work plan may have thousands of steps.
                value: attribute.get_mut("value").map(Value::take),
                from: match attribute["from"].as_str() {
                    Some("instance") => ValueFrom::Instance,
                    Some("class") => ValueFrom::Class(attribute["class"].as_str().unwrap_or_default().to_string()),
                    // One of one's own has its type's plain value from the class that declares it.
                    Some("built_in") => attribute["declared_by"].as_str().map_or(ValueFrom::BuiltIn, |class| ValueFrom::Class(class.to_string())),
                    _ => ValueFrom::NotSet,
                },
            })
            .collect())
    }

    /// Sets an attribute on the instance, which cuts its inheritance, saving the model file.
    /// `take_over` makes the one change while an agent holds the editor right, which it keeps.
    /// The window picks up the saved file through `check`.
    pub fn set_attribute(&mut self, instance: &str, attribute: &str, value: Value, take_over: bool) -> Result<(), Refusal> {
        self.set_attribute_on_all(&[instance.to_string()], attribute, value, take_over)
    }

    /// Saves values changed during the run to the model file, as Reset keeping changes does: each
    /// set on its instance, all in one change, so either all are saved or none is. `take_over`
    /// makes the change while an agent holds the editor right, which it keeps. Nothing to keep
    /// saves nothing.
    pub fn keep_changes(&mut self, changes: &[Change], take_over: bool) -> Result<(), Refusal> {
        if changes.is_empty() {
            return Ok(());
        }
        let values: Vec<(&str, &str, Value)> = changes
            .iter()
            .map(|change| {
                // A Station's process time by lines or a function keeps them: the run changed its
                // own time.
                let given = (change.attribute == "process_time")
                    .then(|| self.model.instances.iter().position(|instance| instance.name == change.name).and_then(|index| self.model.resolve(index)))
                    .flatten()
                    .and_then(|resolved| resolved.attributes.to_json().get("process_time").cloned())
                    .filter(Value::is_object);
                let value = match given {
                    Some(mut given) => {
                        given["default"] = change.value.clone();
                        given
                    }
                    None => change.value.clone(),
                };
                (change.name.as_str(), change.attribute.as_str(), value)
            })
            .collect();
        self.change("set_instance_values", values_of(values), take_over)
    }

    /// Takes one attribute set on the instance back to what its class gives, saving the model
    /// file. The instance's other attributes stay as they are.
    pub fn restore(&mut self, instance: &str, attribute: &str, take_over: bool) -> Result<(), Refusal> {
        self.set_attribute(instance, attribute, Value::Null, take_over)
    }

    /// The neighbours the instance `name` can be attached to (spec issue 141), in the order of
    /// its entrances, then its exits: those connected to it where one of the two is a conveyor
    /// and the neighbour is placed.
    pub fn attachable(&self, name: &str) -> Vec<String> {
        let Some(index) = self.model.instances.iter().position(|instance| instance.name == name) else { return Vec::new() };
        let mut found: Vec<String> = Vec::new();
        for neighbour in self.model.predecessors(name).into_iter().chain(self.model.successors(name)) {
            let Some(other) = self.model.instances.iter().position(|instance| instance.name == neighbour) else { continue };
            if !found.iter().any(|known| known == neighbour) && self.model.attach_placement(index, other).is_ok() {
                found.push(neighbour.to_string());
            }
        }
        found
    }

    /// Each conveyor's path as the view draws it (spec issue 141): `shapes_of` the open model.
    pub fn shapes(&self) -> Vec<(u32, Shape)> {
        shapes_of(&self.model)
    }

    /// How each conveyor's ends sit against its neighbours (issue 242), by id, as its object
    /// window says: the model's own geometry, which `validate_model` warns of too.
    pub fn end_fits(&self) -> Vec<(u32, Vec<crabsim_model::EndFit>)> {
        (0..self.model.instances.len()).map(|index| (index as u32, self.model.end_fits(index))).filter(|(_, fits)| !fits.is_empty()).collect()
    }

    /// Each cross conveyor's exits as the view labels them (spec issue 148): `exit_lists_of` the open
    /// model.
    pub fn exit_lists(&self) -> Vec<(u32, Vec<(Side, Vec<String>)>)> {
        exit_lists_of(&self.model)
    }

    /// Moves the instance to `to`, saving the model file, with every position rounded to the
    /// centimetre so the file stays readable. Instances the file leaves unplaced are saved where
    /// the window draws them too, in the same change, so moving one doesn't send the rest
    /// elsewhere. Refused as a conflict if the file changed since the window read it. `take_over`
    /// makes the one move while an agent holds the editor right.
    pub fn move_instance(&mut self, instance: &str, to: Position, take_over: bool) -> Result<(), Refusal> {
        self.move_instances(&[(instance.to_string(), to)], take_over)
    }

    /// Moves each instance to its position, all in one change, as `move_instance` does one.
    pub fn move_instances(&mut self, moves: &[(String, Position)], take_over: bool) -> Result<(), Refusal> {
        let path = self.opened.clone().ok_or(Refusal::NoModel)?;
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        let read = catalogue.call("read_model", json!({ "path": path })).map_err(|error| Refusal::Invalid(error.to_string()))?;
        // As far as it can be read: a model with problems is moved about as any other.
        let read = catalogue.read_text(&path, read["text"].as_str().unwrap_or_default());
        let model = &read.model;
        let in_file = model.sketch().description;
        // The window draws a conveyor from its centre, and a file places it where its path starts.
        let move_to = |name: &str, to: Position| {
            let placed = model.instances.iter().position(|instance| instance.name == name).map_or(to, |index| model.position_drawn_at(index, to));
            json!({ "name": name, "position": position_json(placed) })
        };
        let moved = |name: &str| moves.iter().any(|(moved, _)| moved == name);
        let mut moving: Vec<Value> = (0..in_file.object_count())
            .filter(|&id| in_file.position(id).is_none())
            .filter_map(|id| Some((self.description.name(id)?, self.description.position(id)?)))
            .filter(|(name, _)| !moved(name))
            .map(|(name, drawn)| move_to(name, drawn))
            .collect();
        moving.extend(moves.iter().map(|(name, to)| move_to(name, *to)));
        let expected = self.read.as_ref().map(|read| read.hash.clone());
        self.change("move_instances", json!({ "moves": moving, "expected_hash": expected }), take_over)
    }

    // ---------- Building ----------

    /// Makes an empty model file at `path`, `.json` added if it lacks it, saved by crabsim so it can
    /// be built on at once, lists it and opens it. Returns its path. A file already there is
    /// refused.
    pub fn new_model(&mut self, path: &str) -> Result<String, Refusal> {
        let path = self.write_new_model(path)?;
        self.refresh();
        self.open_model(&path);
        Ok(path)
    }

    /// Writes the file of a new model, without listing or opening it.
    pub fn write_new_model(&self, path: &str) -> Result<String, Refusal> {
        let path = with_json(path);
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        catalogue
            .call("write_model", json!({ "path": path, "text": NEW_MODEL }))
            .map_err(|error| Refusal::Invalid(error.to_string()))?;
        Ok(path)
    }

    /// Copies the model file at `from` to `to`, `.json` added if it lacks it, and lists it. The
    /// model open stays open. Returns the copy's path. A file already there is refused.
    pub fn duplicate_model(&mut self, from: &str, to: &str) -> Result<String, Refusal> {
        self.finish_saving();
        let to = with_json(to);
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        catalogue.call("copy_model", json!({ "from": from, "to": to })).map_err(|error| Refusal::Invalid(error.to_string()))?;
        self.refresh();
        Ok(to)
    }

    /// The classes, as a tree by inheritance: each built-in class, which stands for the model's
    /// own values for it, followed by the model's classes derived from it, depth first, in file
    /// order. The MU classes come last, from the built-in MU.
    pub fn classes(&self) -> Vec<ClassEntry> {
        fn below(model: &Model, parent: &str, depth: usize, into: &mut Vec<ClassEntry>) {
            for class in model.classes.iter().filter(|class| class.parent == parent && !class.refines_built_in()) {
                let mu = model.is_mu_class(&class.name);
                into.push(ClassEntry { name: class.name.clone(), parent: Some(parent.to_string()), depth, built_in: false, mu });
                below(model, &class.name, depth + 1, into);
            }
        }
        fn built_in(model: &Model, class: &str, depth: usize, into: &mut Vec<ClassEntry>) {
            let parent = built_in_parent(class).map(str::to_string);
            into.push(ClassEntry { name: class.to_string(), parent, depth, built_in: true, mu: class == BUILT_IN_MU_CLASS });
            for derived in BUILT_IN_CLASSES.into_iter().filter(|derived| built_in_parent(derived) == Some(class)) {
                built_in(model, derived, depth + 1, into);
            }
            below(model, class, depth + 1, into);
        }
        let mut entries = Vec::new();
        for class in BUILT_IN_CLASSES.into_iter().filter(|class| built_in_parent(class).is_none()) {
            built_in(&self.model, class, 0, &mut entries);
        }
        entries
    }

    /// Checks the open model file through `validate_model`: every problem, then every warning,
    /// each with the instance or class it points into.
    pub fn validate(&self) -> Result<Vec<Issue>, String> {
        let path = self.opened.as_deref().ok_or("no model file is open")?;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        Ok(self.issues_of(&validate(catalogue, path)?))
    }

    /// As `validate`, away from the drawing thread, answered by `came`: on a large model it takes
    /// a few hundred milliseconds, after each change while its window is open.
    pub fn ask_validation(&mut self) {
        if let (Some(path), Some(catalogue)) = (self.opened.clone(), &self.catalogue) {
            self.behind.ask_validation(catalogue, move |catalogue| validate(catalogue, &path));
        }
    }

    /// Reads something of the open model by `work` away from the drawing thread, answered by
    /// `came`. `work` is given a workspace of its own with the model as the file has it now.
    /// Unlike a change (`save_behind`) it waits for nothing, and nothing waits for it.
    pub fn read_behind(&mut self, work: impl FnOnce(&Workspace) -> crate::saving::Answer + Send + 'static) {
        let Some(catalogue) = &self.catalogue else { return };
        let desk = self.desk();
        self.behind.ask(catalogue, move |_| Answer::Read(work(&desk)));
    }

    /// Reads something of the results store by `work` away from the drawing thread, answered by
    /// `came`, without the open model (`read_behind`).
    pub fn read_results_behind(&mut self, work: impl FnOnce(&Catalogue) -> crate::saving::Answer + Send + 'static) {
        let Some(catalogue) = &self.catalogue else { return };
        self.behind.ask(catalogue, move |catalogue| Answer::Read(work(catalogue)));
    }

    /// Asks the next thing about the MCP servers in Settings (spec issue 417) away from the
    /// drawing thread, answered by `came`: a change waits for the list's lock and its disk, and
    /// trying a server takes up to minutes.
    pub fn ask_servers(&mut self, next: crate::mcp_servers::Next) {
        use crate::mcp_servers::{only_read, try_it, Next};
        let Some(catalogue) = &self.catalogue else { return };
        let profile = self.profile.clone();
        match next {
            Next::Read => self.behind.ask(catalogue, move |catalogue| Answer::Servers(only_read(catalogue, &profile))),
            Next::Make(change) => self.behind.ask(catalogue, move |catalogue| Answer::Servers(change.make(catalogue, &profile))),
            Next::Try(server, cancel) => self.behind.ask_long(catalogue, cancel.clone(), move |catalogue| Answer::Servers(try_it(catalogue, server, &profile, &cancel))),
        }
    }

    /// Gives the chat the MCP servers its profile gets now, so an open conversation says that it
    /// keeps the tools it has. A profile that can't be used any more changes nothing: Settings
    /// says so, and a new conversation is refused.
    fn tell_of_servers(&mut self, read: &crate::mcp_servers::Read) {
        // One read for the profile the chat had before is of no use to this one, which was given
        // its servers as it was chosen.
        if let (Some(chat), Some(given)) = (self.chat.as_mut(), &read.given)
            && read.profile == self.profile
        {
            chat.set_other_servers(given.clone());
        }
    }

    fn issues_of(&self, validated: &Value) -> Vec<Issue> {
        let issues = |key: &str, warning: bool| -> Vec<Issue> {
            let found = validated[key].as_array().into_iter().flatten();
            found.map(|found| Issue::new(warning, found["pointer"].as_str().unwrap_or_default(), found["name"].as_str(), found["message"].as_str().unwrap_or_default(), self.latest())).collect()
        };
        let mut found = issues("problems", false);
        // What keeps a scenario from running, which the model itself runs with.
        found.extend(issues("scenario_problems", false));
        found.extend(issues("warnings", true));
        // During a run the file may be a later model than the one drawn, whose ids are others.
        if let Some(pending) = &self.pending {
            for issue in &mut found {
                let drawn = |id: u32| self.model.instances.iter().position(|instance| instance.name == pending.model.instances[id as usize].name).map(|index| index as u32);
                issue.instance = issue.instance.and_then(drawn);
                issue.connection = issue.connection.and_then(|(from, to)| Some((drawn(from)?, drawn(to)?)));
            }
        }
        found
    }

    /// The macros in the models folder, through `list_macros`.
    pub fn macros(&self) -> Result<Vec<crabsim_catalogue::macros::Macro>, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let listed = catalogue.call("list_macros", json!({})).map_err(|error| error.to_string())?;
        serde_json::from_value(listed["macros"].clone()).map_err(|error| error.to_string())
    }

    /// Does one of the macro operations, such as `remove_macro`, as the user.
    pub fn macro_operation(&self, operation: &str, input: Value) -> Result<(), String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        catalogue.call(operation, input).map(|_| ()).map_err(|error| error.to_string())
    }

    /// The stamp of the project's macros file, to notice when it changes.
    pub fn macros_stamp(&self) -> Option<Stamp> {
        self.catalogue.as_ref()?.folder().tree().stamp(crabsim_catalogue::macros::MACROS_FILE)
    }

    /// The open model as its file gives it.
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The names the open model's decisions are worded with, as the run it builds knows them by
    /// id.
    pub fn decision_names(&self) -> &crabsim_model::DecisionNames {
        self.decision_names.get_or_init(|| self.model.decision_names())
    }

    /// Asks `query_model` a question about the open model file, such as `{"kind": "paths", ...}`.
    pub fn query(&self, query: Value) -> Result<Value, String> {
        let path = self.opened.as_deref().ok_or("no model file is open")?;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        catalogue.call("query_model", json!({ "path": path, "query": query })).map_err(|error| error.to_string().replace(" → ", " to "))
    }

    /// The folder's runs for the Runs tab, newest first, each experiment's variants under it
    /// (spec issue 255, PR 3).
    pub fn runs(&self) -> Result<Vec<crate::runs::RunRow>, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let answer = catalogue.call("query_results", json!({ "sql": crate::runs::runs_query() })).map_err(|error| error.to_string())?;
        Ok(crate::runs::grouped(&answer))
    }

    /// A run's results for the Runs tab, read with `run_results` by default, for its verdicts and
    /// likely bottleneck, and for every built-in class, for every object's figures, and with
    /// `find_bottleneck` for what comes close to the bottleneck. `ended` is how many of its
    /// observations the list counted as ended.
    pub fn run_results(&self, run: &str, ended: u64) -> Result<crate::stored::StoredRun, String> {
        crate::stored::StoredRun::read(self.catalogue.as_ref().ok_or("no project is open")?, run, ended)
    }

    /// What each line a run judged is about, by line id, from `run_results`, for the verdict badges.
    pub fn judged(&self, run: &str) -> Result<std::collections::HashMap<String, crate::badges::Judged>, String> {
        crate::badges::read_judged(self.catalogue.as_ref().ok_or("no project is open")?, run)
    }

    /// Labels a run, or takes its label off with `None`, through `label_run`.
    pub fn label_run(&self, run: &str, label: Option<&str>) -> Result<(), String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let input = match label {
            Some(label) => json!({ "run": run, "label": label }),
            None => json!({ "run": run }),
        };
        catalogue.call("label_run", input).map(|_| ()).map_err(|error| error.to_string())
    }

    /// Cancels a run through `cancel_run`: refused for a run another crabsim process started.
    pub fn cancel_run(&self, run: &str) -> Result<(), String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        catalogue.call("cancel_run", json!({ "run": run })).map(|_| ()).map_err(|error| error.to_string())
    }

    /// Deletes a run and its results for good through `forget_run`.
    pub fn forget_run(&self, run: &str) -> Result<(), String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        catalogue.call("forget_run", json!({ "run": run })).map(|_| ()).map_err(|error| error.to_string())
    }

    /// An experiment's table, by its base run's id, as `experiment_table` gives it.
    pub fn experiment_table(&self, run: &str) -> Result<crate::runs::Table, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let answer = catalogue.call("experiment_table", json!({ "run": run })).map_err(|error| error.to_string())?;
        Ok(crate::runs::table(&answer))
    }

    /// The names of the open model's Drains, in file order.
    pub fn drains(&self) -> Vec<String> {
        // Asked of each class once: its chain is walked for every instance otherwise.
        let mut kinds = std::collections::HashMap::new();
        let mut drains = Vec::new();
        for instance in &self.model.instances {
            if *kinds.entry(instance.class.as_str()).or_insert_with(|| self.built_in_of(&instance.class) == Some("Drain")) {
                drains.push(instance.name.clone());
            }
        }
        drains
    }

    /// The open model's MU classes, the built-in MU first: what a Source can make.
    pub fn mu_classes(&self) -> Vec<String> {
        self.model.mu_classes().into_iter().map(str::to_owned).collect()
    }

    /// Every name a destination can be in the open model (ADR 0025): its own object classes, each
    /// standing for its instances, then its instances, in file order.
    pub fn destinations(&self) -> Vec<String> {
        self.object_classes().map(|(class, _)| class.to_string()).chain(self.model.instances.iter().map(|instance| instance.name.clone())).collect()
    }

    /// The model's own object classes that stand for objects, each with which, by index.
    fn object_classes(&self) -> impl Iterator<Item = (&str, Vec<usize>)> {
        self.model.classes.iter().filter_map(|class| Some((class.name.as_str(), self.model.destination_members(&class.name)?)))
    }

    /// The open model's instances, each with its class.
    pub fn instance_entries(&self) -> Vec<Offered> {
        self.model.instances.iter().map(|instance| Offered::new(instance.name.clone(), own_name(&instance.class))).collect()
    }

    /// The open model's MU classes, each shown by its own name, or as much of its path as tells it
    /// apart.
    pub fn mu_class_entries(&self) -> Vec<Offered> {
        let classes = self.mu_classes();
        let apart = self.names_apart(&classes);
        classes.into_iter().zip(apart).map(|(class, name)| Offered::shown(class, name, "")).collect()
    }

    /// The names forms offer, for no object or class in particular: Drains, MU classes,
    /// destinations, instances and functions.
    pub fn names(&self) -> Names {
        let instances = self.instance_entries();
        let object_classes: Vec<(String, Entries)> =
            self.object_classes().map(|(class, objects)| (class.to_string(), Arc::new(objects.into_iter().map(|index| instances[index].clone()).collect()))).collect();
        let classes = object_classes.iter().map(|(class, objects)| Offered::new(class, format!("class, {} object{}", objects.len(), if objects.len() == 1 { "" } else { "s" })));
        let destinations = classes.chain(instances.iter().cloned()).collect();
        let mut known: Vec<OwnField> = Vec::new();
        for class in self.model.mu_classes() {
            let fresh: Vec<OwnField> = self.mu_fields(class).into_iter().filter(|field| !known.iter().any(|known| known.name == field.name)).collect();
            known.extend(fresh);
        }
        let instances = Arc::new(instances);
        Names {
            built_in: String::new(),
            order_lists: Arc::new(self.order_lists()),
            orders: None,
            drains: self.drains(),
            mu_classes: Arc::new(self.mu_class_entries()),
            destinations: Arc::new(destinations),
            functions: self.code_functions(),
            successors: instances.clone(),
            instances,
            mu_attributes: Vec::new(),
            own: Arc::default(),
            known_attributes: Arc::new(known),
            enums: Arc::new(self.model.enums.iter().map(|own| (own.name.clone(), words_of(&own.words))).collect()),
            object_classes: Arc::new(object_classes),
            tables: Arc::new(self.readable_tables()),
        }
    }

    /// The model's tables a time can be looked up in.
    fn readable_tables(&self) -> Vec<Readable> {
        // Asked of each class once: its chain is walked for every instance otherwise.
        let mut kinds = std::collections::HashMap::new();
        let tables = self.model.instances.iter().filter(|instance| *kinds.entry(instance.class.as_str()).or_insert_with(|| self.model.is_table_class(&instance.class)));
        tables.filter_map(|instance| Readable::of(instance.name.clone(), Opened::read(&self.model, &instance.name).ok()?)).collect()
    }

    /// `names` with the tables in the attributes `own` of `owner`, which its lookups read as
    /// `this.<attribute>`, in place of those of its class.
    fn with_own_tables(&self, names: Names, owner: &str, own: &[OwnResolved]) -> Names {
        let own: Vec<Readable> = own
            .iter()
            .filter(|own| matches!(own.kind, Type::Table | Type::List(_)))
            .filter_map(|own| Readable::of(format!("this.{}", own.name), Opened::read(&self.model, &format!("{owner}.{}", own.name)).ok()?))
            .collect();
        if own.is_empty() {
            return names;
        }
        let of_the_model = names.tables.iter().filter(|table| !table.name.starts_with("this.")).cloned();
        Names { tables: Arc::new(of_the_model.chain(own).collect()), ..names }
    }

    /// The names an instance's fields offer: a rule only what it passes MUs to, and a Source the
    /// attributes of the MUs it makes.
    pub fn names_of_instance(&self, name: &str) -> Names {
        let names = self.class_of(name).map_or_else(|| self.names(), |class| self.names_of_class(class));
        let passes_to = self.model.successors(name);
        // One not connected yet is offered every instance, as its class is.
        let successors = if passes_to.is_empty() { names.successors.clone() } else { Arc::new(passes_to.iter().filter_map(|to| names.instances.iter().find(|entry| entry.name == **to).cloned()).collect()) };
        let resolved = self.model.instances.iter().position(|instance| instance.name == name).and_then(|index| self.model.resolve(index));
        let names = resolved.iter().fold(names, |names, resolved| self.with_own_tables(names, name, &resolved.own));
        let Some(resolved) = resolved else { return Names { successors, own: Arc::default(), ..names } };
        let own = Arc::new(self.own_fields(&resolved.own, &names));
        Names { successors, own, mu_attributes: self.fields_of_what_it_makes(&resolved.attributes), orders: resolved.attributes.orders, ..names }
    }

    /// The names a class's fields offer, an MU class's too: a rule every instance.
    pub fn names_of_class(&self, class: &str) -> Names {
        let resolved = self.model.resolve_class(class);
        let names = resolved.iter().fold(self.names(), |names, resolved| self.with_own_tables(names, class, &resolved.own));
        let built_in = self.built_in_of(class).unwrap_or_default().to_string();
        let Some(resolved) = resolved else { return Names { built_in, own: Arc::default(), ..names } };
        let inherited: Vec<OwnResolved> = resolved.own.into_iter().filter(|own| own.declared_by != class).collect();
        let own = Arc::new(self.own_fields(&inherited, &names));
        Names { built_in, own, mu_attributes: self.fields_of_what_it_makes(&resolved.attributes), orders: resolved.attributes.orders, ..names }
    }

    /// Attributes of one's own as fields for their values, one of type Object offering the objects
    /// it can be.
    fn own_fields(&self, own: &[OwnResolved], names: &Names) -> Vec<OwnField> {
        let offers = |kind: &Type| match kind {
            Type::Enum(name) => words_of(&self.model.enum_words(name).unwrap_or_default()),
            Type::Object(None) => names.instances.clone(),
            Type::Object(Some(class)) => match names.object_classes.iter().find(|(known, _)| known == class) {
                Some((_, objects)) => objects.clone(),
                // A built-in class, which the model gives no values of its own.
                None => Arc::new(self.model.destination_members(class).into_iter().flatten().filter_map(|index| names.instances.get(index).cloned()).collect()),
            },
            _ => Entries::default(),
        };
        // A table's rows, which may be thousands, are its window's to show.
        let default = |own: &OwnResolved| if matches!(own.kind, Type::Table | Type::List(_)) { String::new() } else { own.value.written() };
        own.iter().map(|own| OwnField { name: own.name.clone(), kind: own.kind.clone(), offers: offers(&own.kind), default: default(own), declared_by: own.declared_by.clone() }).collect()
    }

    /// The attributes of the MUs a Source with these attributes makes, as fields for their values: of
    /// its MU class, or of every class its orders can be of.
    fn fields_of_what_it_makes(&self, source: &Attributes) -> Vec<OwnField> {
        let Some(orders) = &source.orders else { return source.mu_class.as_ref().map_or_else(Vec::new, |class| self.mu_fields(class)) };
        let mut fields: Vec<OwnField> = Vec::new();
        for class in orders::products(&self.model, orders) {
            let fresh: Vec<OwnField> = self.mu_fields(&class).into_iter().filter(|field| !fields.iter().any(|known| known.name == field.name)).collect();
            fields.extend(fresh);
        }
        fields
    }

    /// The model's order lists, which a Source works off, each with how many orders it has.
    fn order_lists(&self) -> Vec<Offered> {
        // Asked of each class once, as `readable_tables` does.
        let mut kinds = HashMap::new();
        let lists = (0..self.model.instances.len()).filter(|&index| *kinds.entry(self.model.instances[index].class.as_str()).or_insert_with_key(|class| self.model.is_order_list(class)));
        let count = |index| self.model.resolve(index).and_then(|resolved| resolved.attributes.rows).map_or(0, |rows| rows.len());
        lists.map(|index| (index, count(index))).map(|(index, count)| Offered::new(self.model.instances[index].name.clone(), format!("{count} order{}", if count == 1 { "" } else { "s" }))).collect()
    }

    /// The attributes MUs of an MU class have, as fields for their values.
    fn mu_fields(&self, class: &str) -> Vec<OwnField> {
        let own = self.model.resolve_class(class).filter(|resolved| resolved.built_in == BUILT_IN_MU_CLASS).map(|resolved| resolved.own).unwrap_or_default();
        self.own_fields(&own, &Names { instances: self.objects_offered(&own), ..Names::default() })
    }

    /// The model's instances where one of `own` is an object, which offers them. Making the list
    /// for nothing would cost a large model time.
    fn objects_offered(&self, own: &[OwnResolved]) -> Entries {
        if own.iter().any(|own| matches!(own.kind, Type::Object(_))) { Arc::new(self.instance_entries()) } else { Entries::default() }
    }

    /// The ids a run gives the open model's attributes of one's own, and the texts and objects they
    /// can be, worked out once for each model.
    pub fn attribute_table(&self) -> &AttributeTable {
        self.attribute_table.get_or_init(|| self.model.attribute_table())
    }

    /// Writes the code's log lines to `logs/<model>.log` in the models folder, one a line as the
    /// CLI's `--code-log` writes them, with each line's object by `name` (spec issue 156, PR 4b).
    /// Returns the file's path relative to the folder.
    /// The agent that asked for the Rust that builds code, while the user hasn't allowed it or
    /// said not now, read again every few seconds.
    pub fn rust_wanted(&mut self) -> Option<String> {
        let catalogue = self.catalogue.as_ref()?;
        if self.rust_wish.read_at.is_none_or(|at| at.elapsed() >= RUST_WISH_EVERY) {
            self.rust_wish.wanted = catalogue.rust_wanted();
            self.rust_wish.read_at = Some(std::time::Instant::now());
        }
        if self.rust_wish.not_now {
            return None;
        }
        self.rust_wish.wanted.clone()
    }

    /// Allows the Rust that builds code, for this folder or for good: the agent's next build_code
    /// installs it.
    pub fn allow_rust(&mut self, for_good: bool) -> Result<(), String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        catalogue.call("allow_rust", serde_json::json!({ "for_good": for_good })).map_err(|error| error.message)?;
        self.rust_wish = RustWish::default();
        Ok(())
    }

    /// Hides the card asking for Rust until crabsim starts again.
    pub fn rust_not_now(&mut self) {
        self.rust_wish.not_now = true;
    }

    pub fn save_log<'a>(&self, lines: impl Iterator<Item = &'a crabsim::LoggedLine>, name: impl Fn(Option<u32>) -> String) -> Result<String, String> {
        use std::io::Write;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let opened = self.opened.as_deref().ok_or("no model file is open")?;
        let stem = Path::new(opened).with_extension("log");
        let relative = Path::new(LOGS_FOLDER).join(stem);
        let path = catalogue.folder().root().join(&relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("{} can't be made: {error}", parent.display()))?;
        }
        let file = std::fs::File::create(&path).map_err(|error| format!("{} can't be written: {error}", path.display()))?;
        let mut out = std::io::BufWriter::new(file);
        for line in lines {
            writeln!(out, "{}  {}  {}: {}", crabsim::time::format_time_exact(line.time), name(line.object), line.function, line.message)
                .map_err(|error| format!("{} can't be written: {error}", path.display()))?;
        }
        out.flush().map_err(|error| format!("{} can't be written: {error}", path.display()))?;
        Ok(relative.to_string_lossy().replace('\\', "/"))
    }

    /// The hook functions the code modules in the models folder's `code/` declare, through
    /// `get_code`, for the hook fields to choose from (spec issue 156, PR 4b). None while no
    /// folder is open or it has no code.
    pub fn code_functions(&self) -> Vec<crate::attributes::CodeFunction> {
        let Some(catalogue) = self.catalogue.as_ref() else { return Vec::new() };
        let input = self.opened.as_deref().map_or_else(|| json!({}), |path| json!({ "path": path }));
        let Ok(got) = catalogue.call("get_code", input) else { return Vec::new() };
        got["modules"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|module| module["functions"].as_array().cloned().unwrap_or_default())
            .map(|function| {
                let parameters: Vec<String> = function["parameters"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
                crate::attributes::CodeFunction::from_listed(function["function"].as_str().unwrap_or_default(), &parameters).observing(function["observes"].as_str()).giving(function["gives"].as_str())
            })
            .collect()
    }

    /// The code modules the code window can show (spec issue 339, F2), through `get_code`: the
    /// open model's own first, then those shared in `code/`, then the libraries. None while no
    /// folder is open; refused, saying why, when `get_code` refuses.
    pub fn code_listing(&self) -> Result<Vec<crate::code_window::Listed>, String> {
        let Some(catalogue) = self.catalogue.as_ref() else { return Ok(Vec::new()) };
        let input = self.opened.as_deref().map_or_else(|| json!({}), |path| json!({ "path": path }));
        let got = catalogue.call("get_code", input).map_err(|error| error.message)?;
        Ok(crate::code_window::Listed::from_answer(&got))
    }

    /// A stamp of the code folders that changes when a module or a source file is added, taken
    /// away, changed or built: the files of `code/`, of the open model's own code folder, of each
    /// module's folder and of its `src/`. Cheap enough to look at every second, where reading the
    /// listing loads every module.
    pub fn code_stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let Some(catalogue) = self.catalogue.as_ref() else { return 0 };
        let tree = catalogue.folder().tree();
        let code = tree.folder(crabsim_model::CODE_FOLDER);
        let libraries = code.folder(crabsim_model::LIBRARIES);
        let mut folders = vec![code, libraries.clone()];
        folders.extend(self.opened.as_ref().map(|model| tree.folder(&crabsim_model::model_code_folder(model))));
        folders.extend(libraries.folders().iter().map(|library| libraries.folder(library)));
        // The copies of the libraries the model uses, each with its code in a folder of its name.
        folders.extend(self.model.linked.iter().map(|linked| linked.files.clone()));
        for folder in folders {
            let modules: Vec<_> = folder.folders().iter().flat_map(|module| [folder.folder(module), folder.folder(&format!("{module}/src"))]).collect();
            for folder in std::iter::once(folder).chain(modules) {
                folder.place().hash(&mut hasher);
                for file in folder.files() {
                    let stamp = folder.stamp(&file).map(|stamp| (stamp.size, stamp.modified));
                    (file, stamp).hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }

    /// A source file's whole text, through `get_code`, which gives it 64 KB at a time.
    pub fn code_text(&self, key: &crate::code_window::CodeKey) -> Result<String, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let mut text = String::new();
        let mut from_line = 1;
        loop {
            let mut input = json!({ "module": key.module, "file": key.file, "from_line": from_line });
            // Without the model, `get_code` knows neither its own code nor the libraries it uses.
            if key.own || key.version.is_some() {
                input["path"] = json!(self.opened.as_deref().ok_or("the model whose code it is isn't open")?);
            }
            if let Some(version) = key.version {
                input["version"] = json!(version);
            }
            let got = catalogue.call("get_code", input).map_err(|error| error.message)?;
            text.push_str(got["source"]["text"].as_str().unwrap_or_default());
            match got["source"]["next_line"].as_u64() {
                Some(next) if next as usize > from_line => from_line = next as usize,
                _ => return Ok(text),
            }
        }
    }

    /// Where a source file is: a library's in the version the model has loaded, which may be its
    /// draft.
    fn code_at(&self, key: &crate::code_window::CodeKey) -> Option<(TreeFolder, String)> {
        let catalogue = self.catalogue.as_ref()?;
        let linked = self.model.linked.iter().find(|linked| linked.library.name == key.module && Some(linked.library.version) == key.version);
        if let Some(linked) = linked.filter(|linked| linked.files.has_file(crabsim_model::LIBRARY_FILE)) {
            return Some((linked.files.clone(), format!("{}/{}", key.module, key.file)));
        }
        let tree = catalogue.folder().tree();
        Some((tree.clone(), crate::code_window::path_in(tree, key, self.opened.as_deref())?))
    }

    /// Where a source file is on disk, to open it in the user's editor and to notice it changing.
    /// None for one in a crabsim file.
    pub fn code_path(&self, key: &crate::code_window::CodeKey) -> Option<PathBuf> {
        let (folder, file) = self.code_at(key)?;
        let place = folder.place_of(&file);
        let inside = self.crabsim_file().is_some_and(|project| place.starts_with(project));
        (!inside).then_some(place)
    }

    /// The stamp of a source file, to notice it changing.
    pub fn code_file_stamp(&self, key: &crate::code_window::CodeKey) -> Option<Stamp> {
        let (folder, file) = self.code_at(key)?;
        folder.stamp(&file)
    }

    /// Builds `module` of the open model's own code through `build_code` on a thread of its own,
    /// since a build takes seconds and installing Rust minutes; `done` is given the answer for
    /// that module, or why it was refused. Refused at once while no model is open.
    pub fn build_code(&self, module: &str, done: impl FnOnce(Result<crate::code_window::Built, crate::code_window::BuildRefused>) + Send + 'static) -> Result<(), String> {
        use crate::code_window::Built;
        let catalogue = self.catalogue.clone().ok_or("no project is open")?;
        let path = self.opened.clone().ok_or("no model file is open")?;
        let module = module.to_string();
        std::thread::Builder::new()
            .name("build code".into())
            .spawn(move || {
                let built = catalogue
                    .call("build_code", json!({ "path": path, "module": module }))
                    .map_err(refused_to_build)
                    .and_then(|answer| {
                        answer["modules"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|built| built["module"].as_str() == Some(module.as_str()))
                            .map(Built::from_answer)
                            .ok_or_else(|| BuildRefused::Said(format!("build_code said nothing about `{module}`")))
                    });
                done(built);
            })
            .map(|_| ())
            .map_err(|error| format!("the build couldn't start: {error}"))
    }

    /// Gives an observer's table among `forms` its rows and what a row can observe (ADR 0038
    /// amended): every row that applies to the instance or class `target` names (`{"instance":
    /// …}` or `{"class": …}`), as `get_attributes` gives them with where each comes from, each
    /// checked against `class` as the model file reads it, and the attributes an instance of
    /// `class`, or MU class `class`, can observe, with the `Change<T>` each gives.
    pub fn observe(&self, forms: &mut std::collections::HashMap<String, crate::attributes::Form>, target: Value, class: &str) {
        let Some(table) = forms.get_mut("on_change").and_then(|form| form.observer.as_mut()) else { return };
        table.observable = self
            .model
            .observable_attributes(class)
            .into_iter()
            .map(|(attribute, change)| crate::observer::Observable { attribute, change: crabsim_model::observe::change_type_written(&change) })
            .collect();
        let rows = self.observer_rows(target);
        table.set_rows(
            rows.iter()
                .map(|row| {
                    let mut row = crate::observer::TableRow::read(row);
                    row.problem = self.model.observer_row_problem(class, &row.attribute);
                    row
                })
                .collect(),
        );
    }

    /// The rows of the observer on `target`, as `get_attributes` gives them in `on_change`.
    fn observer_rows(&self, target: Value) -> Vec<Value> {
        let (Some(path), Some(catalogue)) = (self.opened.as_deref(), self.catalogue.as_ref()) else { return Vec::new() };
        catalogue.call("get_attributes", json!({ "path": path, "target": target })).ok().and_then(|got| got["on_change"].as_array().cloned()).unwrap_or_default()
    }

    /// The class instance `name` is of, if there is one so named.
    pub fn class_of(&self, name: &str) -> Option<&str> {
        self.model.instances.iter().find(|instance| instance.name == name).map(|instance| instance.class.as_str())
    }

    /// The built-in class at the root of `class`'s chain, if it has a sound one: `Order list` for
    /// one made from that, which crabsim derives from its Table.
    pub fn built_in_of(&self, class: &str) -> Option<&'static str> {
        let (_, built_in) = self.model.chain(class)?;
        Some(if built_in == "Table" && self.model.is_order_list(class) { ORDER_LIST } else { built_in })
    }

    /// The name an instance of `class` gets when placed: the class's own name, without its
    /// folders (ADR 0040), and one more than the highest number any instance called that way has,
    /// such as "Station 6".
    pub fn next_name(&self, class: &str) -> String {
        let class = crabsim_model::own_name(class);
        let prefix = format!("{class} ");
        let highest = self
            .model
            .instances
            .iter()
            .filter_map(|instance| instance.name.strip_prefix(&prefix)?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        format!("{class} {}", highest + 1)
    }

    /// Places an instance of `class` at `at`, to the centimetre, named by `next_name`, with
    /// nothing set on it, so it inherits every value. Its stream is given when the file is saved.
    /// Returns its name.
    pub fn add_instance(&mut self, class: &str, at: Position, take_over: bool) -> Result<String, Refusal> {
        if self.model.is_mu_class(class) {
            return Err(Refusal::Invalid(format!("`{class}` is an MU class, which isn't placed: a Source makes its MUs once its MU class is set to it")));
        }
        let name = self.next_name(class);
        // A conveyor is placed where its path starts, so it is drawn centred where it is dropped.
        let placed = self.model.position_drawn_at_for_class(class, at);
        let mut added = json!({ "name": name, "class": class, "position": position_json(placed) });
        let (mut calls, values) = self.starting_values(class);
        if let Some(values) = values {
            added["attributes"] = values;
        }
        calls.push(("add_instances", json!({ "instances": [added] })));
        self.together(calls, take_over)?;
        Ok(name)
    }

    /// Places an order list beside the Source called `source` and has the Source work it off, in one
    /// change. Its first order is what the Source makes now. Returns the list's name.
    pub fn add_orders(&mut self, source: &str, take_over: bool) -> Result<String, Refusal> {
        let name = self.next_name(ORDER_LIST);
        let index = self.model.instances.iter().position(|instance| instance.name == source).ok_or_else(|| Refusal::Invalid(format!("no instance is called `{source}`")))?;
        let resolved = self.model.resolve(index).ok_or_else(|| Refusal::Invalid(format!("the class of `{source}` can't be worked out")))?;
        let at = self.model.instances[index].position.unwrap_or(Position { x: 0.0, y: 0.0, z: 0.0 });
        // Over the Source, clear of what stands in line with it and of the lists already there.
        let taken = |y: f64| self.model.instances.iter().filter_map(|instance| instance.position).any(|other| (other.x - at.x).abs() < 0.5 && (other.y - y).abs() < 0.5);
        let y = (1..=20).map(|up| at.y + ORDERS_ABOVE * f64::from(up)).find(|&y| !taken(y)).unwrap_or(at.y + ORDERS_ABOVE);
        let position = Position { y, ..at };
        let first = rows_json(&[orders::first_order(&resolved.attributes)]);
        let added = json!({ "name": name, "class": ORDER_LIST, "position": position_json(position), "attributes": { "rows": first } });
        let instance = &self.model.instances[index];
        let values = self.given_up(&instance.attributes, &instance.class, "orders", &json!(name)).into_iter().chain([("orders", json!(name))]);
        let values = values_of(values.map(|(attribute, value)| (source, attribute, value)));
        self.together(vec![("add_instances", json!({ "instances": [added] })), ("set_instance_values", values)], take_over)?;
        Ok(name)
    }

    /// What building on `class` starts with, as the calls to make first and the values to set
    /// on what is built. A Station works 10 s on each MU to start with: the model's own Station
    /// gets it, where nothing in the model is built on Station yet, so every Station placed
    /// later inherits it and changing it there changes them all. A model that already has
    /// Stations without it keeps their values, and what is built gets it set on itself.
    fn starting_values(&self, class: &str) -> (Vec<Call>, Option<Value>) {
        let (first, values) = crabsim_catalogue::commands::starting_values(&self.model, class);
        let first = first.map(|(built_in, values)| {
            let values = values.as_object().into_iter().flatten().map(|(attribute, value)| (built_in, attribute.as_str(), value.clone()));
            ("set_class_values", values_of(values))
        });
        (first.into_iter().collect(), values)
    }

    /// Carries out a line of model changes through `run_commands`, as one batch: `selected` is
    /// what `add` places beside, and `at` where it places with nothing to place beside. Gives the
    /// instances placed.
    pub fn run_commands(&mut self, line: &str, selected: Option<&str>, at: (f64, f64), take_over: bool) -> Result<Vec<String>, Refusal> {
        let path = self.opened.clone().ok_or(Refusal::NoModel)?;
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        let input = json!({ "path": path, "commands": line, "selected": selected, "at": [at.0, at.1] });
        catalogue.set_take_over(take_over);
        let ran = catalogue.call("run_commands", input);
        catalogue.set_take_over(false);
        match ran {
            Ok(ran) => {
                self.note_undo(&ran);
                Ok(strings(&ran["placed"]))
            }
            Err(error) => Err(match error.kind {
                ErrorKind::NotEditor => Refusal::NotEditor(error.message.clone()),
                ErrorKind::ChangedOutside => Refusal::ChangedOutside(error.message.clone()),
                // The window's font has no arrow, so a connection's name reads "In to Mill" there.
                _ => Refusal::Invalid(error.to_string().replace(" \u{2192} ", " to ")),
            }),
        }
    }

    /// Connects `from` to `to`, as `from`'s last exit and `to`'s last entrance. One the file's
    /// rules refuse, such as out of a Drain, is refused with their message.
    pub fn connect(&mut self, from: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("connect", json!({ "connections": [{ "from": from, "to": to }] }), take_over)
    }

    /// Removes the connection from `from` to `to`, closing up the places of the others.
    pub fn disconnect(&mut self, from: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("disconnect", json!({ "connections": [{ "from": from, "to": to }] }), take_over)
    }

    /// Moves the connection from `from` to `to` to `place` among its object's exits, or its
    /// successor's entrances, the others moving to make room.
    pub fn move_connection(&mut self, from: &str, to: &str, end: End, place: u64, take_over: bool) -> Result<(), Refusal> {
        let field = match end {
            End::Exit => "exit",
            End::Entrance => "entrance",
        };
        let mut change = json!({ "from": from, "to": to });
        change[field] = json!(place);
        self.change("set_connection", change, take_over)
    }

    /// Sets the connection's description, or removes it when `description` is empty.
    pub fn describe_connection(&mut self, from: &str, to: &str, description: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("set_connection", json!({ "from": from, "to": to, "description": description }), take_over)
    }

    /// The connection from `from` to `to` as the inspector shows it, with its places and how many
    /// there are at each end.
    pub fn connection(&self, from: &str, to: &str) -> Option<ConnectionView> {
        let connection = self.model.connections.iter().find(|connection| connection.from == from && connection.to == to)?;
        Some(ConnectionView {
            from: from.to_string(),
            to: to.to_string(),
            exit: connection.exit,
            exits: self.model.connections_out(from).len() as u64,
            entrance: connection.entrance,
            entrances: self.model.connections_in(to).len() as u64,
            description: connection.description.clone(),
            from_side: connection.from_side.map(|side| SideChoice { side, free: self.free_sides(from) }),
            to_side: connection.to_side.map(|side| SideChoice { side, free: self.free_sides(to) }),
        })
    }

    /// The sides of the cross conveyor called `name` with no connection, in `Side::ALL`'s order.
    /// None for anything else.
    pub fn free_sides(&self, name: &str) -> Vec<Side> {
        let taken = |side: Side| {
            self.model.connections.iter().any(|connection| (connection.from == name && connection.from_side == Some(side)) || (connection.to == name && connection.to_side == Some(side)))
        };
        let is_cross = self.model.instances.iter().position(|instance| instance.name == name).and_then(|index| self.model.resolve(index)).is_some_and(|resolved| resolved.built_in == "CrossConveyor");
        if !is_cross {
            return Vec::new();
        }
        Side::ALL.into_iter().filter(|&side| !taken(side)).collect()
    }

    /// Connects `from` to `to` as `connect` does, at `from_side` of `from` and `to_side` of `to`,
    /// given where that end is a cross conveyor.
    pub fn connect_at(&mut self, from: &str, from_side: Option<Side>, to: &str, to_side: Option<Side>, take_over: bool) -> Result<(), Refusal> {
        let mut connection = json!({ "from": from, "to": to });
        if let Some(side) = from_side {
            connection["from_side"] = json!(side.name());
        }
        if let Some(side) = to_side {
            connection["to_side"] = json!(side.name());
        }
        self.change("connect", json!({ "connections": [connection] }), take_over)
    }

    /// Moves the connection from `from` to `to` to another side of the cross conveyor at one end:
    /// `from`'s when `at_from`, otherwise `to`'s.
    pub fn set_connection_side(&mut self, from: &str, to: &str, at_from: bool, side: Side, take_over: bool) -> Result<(), Refusal> {
        let key = if at_from { "from_side" } else { "to_side" };
        let mut change = json!({ "from": from, "to": to });
        change[key] = json!(side.name());
        self.change("set_connection", change, take_over)
    }

    /// Every connection to and from the instance called `name`, as (from, to), which removing it
    /// takes with it, in the order the file lists them.
    pub fn instance_connections(&self, name: &str) -> Vec<(String, String)> {
        self.model
            .connections
            .iter()
            .filter(|connection| connection.from == name || connection.to == name)
            .map(|connection| (connection.from.clone(), connection.to.clone()))
            .collect()
    }

    /// Removes the instance and its connections, closing up the places of the instances they
    /// joined it to.
    pub fn remove_instance(&mut self, name: &str, take_over: bool) -> Result<(), Refusal> {
        self.remove_instances(&[name.to_string()], take_over)
    }

    /// Removes these instances and all their connections in one change.
    pub fn remove_instances(&mut self, names: &[String], take_over: bool) -> Result<(), Refusal> {
        self.change("remove_instances", json!({ "names": names }), take_over)
    }

    /// Sets an attribute on each of these instances, in one change, taking off what it takes the
    /// place of ([`orders::given_up`]).
    pub fn set_attribute_on_all(&mut self, names: &[String], attribute: &str, value: Value, take_over: bool) -> Result<(), Refusal> {
        let mut values = Vec::with_capacity(names.len());
        if orders::takes_others(attribute) {
            let known: HashMap<&str, &crabsim_model::Instance> = self.latest().instances.iter().map(|instance| (instance.name.as_str(), instance)).collect();
            for instance in names.iter().filter_map(|name| known.get(name.as_str())) {
                values.extend(self.given_up(&instance.attributes, &instance.class, attribute, &value).into_iter().map(|(gone, value)| (instance.name.clone(), gone, value)));
            }
        }
        values.extend(names.iter().map(|name| (name.clone(), attribute, value.clone())));
        self.change("set_instance_values", values_of(values.iter().map(|(name, attribute, value)| (name.as_str(), *attribute, value.clone()))), take_over)
    }

    /// What of an object's or class's `own` attributes comes off as `attribute` is given `value`, or
    /// taken off with `null`, as changes to it. `above` is the class it follows.
    fn given_up(&self, own: &Attributes, above: &str, attribute: &str, value: &Value) -> Vec<(&'static str, Value)> {
        let gives = || self.latest().resolve_class(above).is_some_and(|class| class.attributes.orders.is_some());
        orders::given_up(attribute, value.is_null(), own, gives).into_iter().map(|gone| (gone.name(), Value::Null)).collect()
    }

    /// Makes a class called `name` from several instances of one class: derived from it, with the
    /// values every one of them sets alike, which then come off them as they all follow the new
    /// class. Values they set differently stay on each. One change. Instances of different
    /// classes are refused.
    pub fn make_class_from_all(&mut self, names: &[String], name: &str, take_over: bool) -> Result<(), Refusal> {
        let found: Vec<&crabsim_model::Instance> = names
            .iter()
            .map(|wanted| self.model.instances.iter().find(|instance| &instance.name == wanted).ok_or_else(|| Refusal::Invalid(format!("no instance is called `{wanted}`"))))
            .collect::<Result<_, _>>()?;
        let Some(first) = found.first() else { return Ok(()) };
        if found.iter().any(|instance| instance.class != first.class) {
            return Err(Refusal::Invalid("a class can only be made from instances of one class, so it can derive from it".into()));
        }
        let written: Vec<Value> = found.iter().map(|instance| instance.attributes.to_json()).collect();
        let shared: Vec<&str> = set_on(first).into_iter().filter(|&attribute| written.iter().all(|values| values.get(attribute) == written[0].get(attribute))).collect();
        let class_values: serde_json::Map<String, Value> = shared.iter().filter_map(|attribute| Some((attribute.to_string(), written[0].get(*attribute)?.clone()))).collect();
        let added = json!({ "name": name, "parent": first.class, "attributes": class_values });
        let calls = made_a_class(added, name, found.iter().map(|instance| instance.name.as_str()).collect(), &shared);
        self.together(calls, take_over)
    }

    /// Makes the instance one of `class`, such as one whose own class doesn't exist, its own values
    /// staying as they are.
    pub fn set_class(&mut self, instance: &str, class: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("change_class", json!({ "instances": [{ "name": instance, "class": class }] }), take_over)
    }

    /// Derives the class from another one, such as one whose own parent doesn't exist, its own
    /// values staying as they are.
    pub fn set_parent(&mut self, class: &str, parent: &str, take_over: bool) -> Result<(), Refusal> {
        let (library, class) = self.placed(class);
        self.change_in(library, "set_parent", json!({ "classes": [{ "name": class, "parent": parent }] }), take_over)
    }

    /// Renames the instance, and its connections with it.
    pub fn rename_instance(&mut self, name: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("rename_instance", json!({ "name": name, "to": to }), take_over)
    }

    /// Adds a class called `name` derived from `parent`, a built-in or another class, setting
    /// nothing, so it gives exactly what its parent gives.
    pub fn derive_class(&mut self, parent: &str, name: &str, take_over: bool) -> Result<(), Refusal> {
        let mut added = json!({ "name": name, "parent": parent });
        let (mut calls, values) = self.starting_values(parent);
        if let Some(values) = values {
            added["attributes"] = values;
        }
        calls.push(("add_classes", json!({ "classes": [added] })));
        self.together(calls, take_over)
    }

    /// Adds a copy of the class, with its parent and values, not linked to it.
    pub fn duplicate_class(&mut self, name: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("add_classes", json!({ "classes": [{ "name": to, "copy_of": name }] }), take_over)
    }

    /// Renames the class, and every class and instance naming it.
    pub fn rename_class(&mut self, name: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        self.rename_path(name, to, take_over)
    }

    // ---------- Libraries and folders (ADR 0040, spec issue 339, F3) ----------

    /// Adds an empty folder for the model's own classes, by its path, which the file keeps.
    pub fn add_folder(&mut self, folder: &str, take_over: bool) -> Result<(), Refusal> {
        let (library, folder) = self.placed(folder);
        self.change_in(library, "add_folder", json!({ "folder": folder }), take_over)
    }

    /// Removes a folder of the model's own that nothing is in.
    pub fn remove_folder(&mut self, folder: &str, take_over: bool) -> Result<(), Refusal> {
        let (library, folder) = self.placed(folder);
        self.change_in(library, "remove_classes", json!({ "names": [folder] }), take_over)
    }

    /// Renames the class to the path `to`, as moving it to another folder is (ADR 0040): every
    /// line naming it follows, and the folder it left stays, though nothing may be in it now.
    pub fn move_class(&mut self, class: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        let library = self.placed(class).0;
        let Some(left) = crabsim_model::folder_of(class).filter(|left| library.as_deref() != Some(*left)) else {
            return self.rename_path(class, to, take_over);
        };
        let below = format!("{left}{}", crabsim_model::PATH_SEPARATOR);
        let alone = !self.model.classes.iter().any(|other| other.name != class && !other.refines_built_in() && other.name.starts_with(&below));
        let folders = match &library {
            None => self.model.folders(),
            Some(library) => self.model.linked.iter().find(|linked| linked.name_in_model == *library).map_or_else(Vec::new, |linked| linked.library.all_folders().iter().map(|folder| linked.library.path_in_model(folder)).collect()),
        };
        // A kept folder in it names it already.
        let named = folders.iter().any(|folder| folder.starts_with(&below)) || to.starts_with(&below);
        if !alone || named {
            return self.rename_path(class, to, take_over);
        }
        if library.is_some() {
            // A change to a draft goes alone, so the two are grouped into one step of undo.
            self.begin_group();
            let done = self.rename_path(class, to, take_over).and_then(|()| self.add_folder(left, take_over));
            self.end_group();
            return done;
        }
        self.together(vec![("rename_class", json!({ "name": class, "to": to })), ("add_folder", json!({ "folder": left }))], take_over)
    }

    /// Renames the folder to the path `to`, with every class and folder in it; the folder it was
    /// in stays.
    pub fn move_folder(&mut self, folder: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        self.rename_path(folder, to, take_over)
    }

    /// Copies a class of a library the model uses into the model, unlinked, with the classes of
    /// that library it derives from. Its path in the model is its path in the library.
    pub fn copy_into_model(&mut self, class: &str, take_over: bool) -> Result<(), Refusal> {
        let to = class.split_once(crabsim_model::PATH_SEPARATOR).map_or(class, |(_, path)| path);
        self.change("add_classes", json!({ "classes": [{ "name": to, "copy_of": class }] }), take_over)
    }

    // ---------- Library dialogs and drafts (ADR 0040, spec issue 339, F4) ----------

    /// The libraries installed in crabsim or copied into the models folder, by name.
    pub fn installed_libraries(&self) -> Result<Vec<Installed>, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let listed = catalogue.call("list_libraries", json!({})).map_err(|error| error.message)?;
        Ok(crate::shared_libraries::installed(&listed, |library| self.opened.as_ref().and_then(|_| self.latest().library_version(library))))
    }

    /// Where versions of a library would meet once the open model used `library` at `version`,
    /// `answers` answering some of them: tried on a copy of the model, nothing being saved. None
    /// where nothing meets, and where it can't be used at all, which using it says.
    fn versions_meeting(&self, library: &str, version: u32, answers: &BTreeMap<String, MeetingChoice>) -> Vec<VersionsMeeting> {
        let Some(catalogue) = self.catalogue.as_ref() else { return Vec::new() };
        let places = catalogue.library_places(None);
        let using = UseLibrary { library: library.to_string(), version, versions: answers.clone() };
        let mut tried = self.latest().clone();
        let done = if tried.library_version(library).is_some() { tried.upgrade(library, version, &using.answers(), &places) } else { tried.use_library(library, version, &using.answers(), &places) };
        match done {
            Err(LibraryRefused::Meetings(meetings)) => meetings,
            _ => Vec::new(),
        }
    }

    /// As `versions_meeting`, worded for the dialog, each answered as `answers` has it.
    pub fn meetings(&self, library: &str, version: u32, answers: &BTreeMap<String, MeetingChoice>) -> Vec<Meeting> {
        Meeting::of(&self.versions_meeting(library, version, answers), (library, version), answers)
    }

    /// Makes the model use a library at `version`, or upgrades it to that version, the moves the
    /// versions between recorded rewriting what it names; `versions` answers where versions of a
    /// library then meet.
    pub fn use_library(&mut self, library: &str, version: u32, versions: &BTreeMap<String, MeetingChoice>, take_over: bool) -> Result<(), Refusal> {
        self.change("use_library", json!({ "library": library, "version": version, "versions": versions }), take_over)
    }

    /// Deletes an installed version, saying what became of it: the models folder's copy stays
    /// while a model or a stored run uses it.
    pub fn delete_library(&self, library: &str, version: u32) -> Result<String, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let removed = catalogue.call("remove_library", json!({ "library": library, "version": version })).map_err(|error| error.message)?;
        let done = if removed["uninstalled"] == true { format!("{library} v{version} is deleted from crabsim.") } else { format!("{library} v{version} is deleted.") };
        Ok(match removed["kept"].as_str() {
            Some(why) => format!("{done} But {why}."),
            None => done,
        })
    }

    /// Where an export of this version goes unless the user says otherwise, in the models folder.
    pub fn export_file(&self, library: &str, version: u32) -> String {
        let root = self.catalogue.as_ref().map(|catalogue| catalogue.folder().root().to_path_buf()).unwrap_or_default();
        root.join(format!("{library}-v{version}.crablib")).display().to_string()
    }

    /// The file `file` names, as exporting and importing read it: absolute, or in the models folder.
    pub fn library_file(&self, file: &str) -> Option<PathBuf> {
        Some(self.catalogue.as_ref()?.folder().root().join(file.trim()))
    }

    /// Writes an installed version, with every version it builds on, as one `.crablib`.
    pub fn export_library(&self, library: &str, version: u32, file: &str) -> Result<String, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        crate::shared_libraries::export(catalogue, library, version, file)
    }

    /// Installs the libraries of a `.crablib` or a folder into crabsim, `clashes` answering for
    /// each version installed already with other files. With one unanswered nothing is imported.
    pub fn import_library(&self, file: &str, clashes: &[ClashChoice]) -> Result<ImportOutcome, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        crate::shared_libraries::import(catalogue, file, clashes)
    }

    /// The `.crablib` files at the top of the models folder, which the import dialog offers.
    pub fn crablib_files(&self) -> Vec<String> {
        self.files_ending(".crablib")
    }

    /// The files at the top of the models folder whose names end in `ending`, by name.
    pub(crate) fn files_ending(&self, ending: &str) -> Vec<String> {
        let Some(catalogue) = self.catalogue.as_ref() else { return Vec::new() };
        let Ok(entries) = std::fs::read_dir(catalogue.folder().root()) else { return Vec::new() };
        let mut files: Vec<String> = entries.flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| name.to_lowercase().ends_with(ending)).collect();
        files.sort();
        files
    }

    /// Whether agents may list the installed libraries, which the user switches (ADR 0040).
    pub fn agents_may_list(&self) -> bool {
        self.catalogue.as_ref().is_some_and(|catalogue| catalogue.switched_on("list_libraries"))
    }

    pub fn let_agents_list(&self, on: bool) -> Result<(), String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        catalogue.call("switch_operation", json!({ "operation": "list_libraries", "on": on })).map(|_| ()).map_err(|error| error.message)
    }

    /// The libraries the model the window draws has a draft of and uses it, by name.
    pub fn drafts(&self) -> BTreeSet<String> {
        let (Some(catalogue), Some(opened)) = (self.catalogue.as_ref(), self.opened.as_deref()) else { return BTreeSet::new() };
        self.model.linked.iter().filter(|linked| linked.files.place() == catalogue.draft_folder(opened, &linked.name_in_model)).map(|linked| linked.name_in_model.clone()).collect()
    }

    /// The version publishing the model's draft of `library` makes: the next after every one
    /// installed.
    pub fn next_version(&self, library: &str) -> u32 {
        let installed = self.installed_libraries().unwrap_or_default();
        installed.iter().find(|listed| listed.library == library).and_then(|listed| listed.versions.first().copied()).unwrap_or(0).max(self.model.library_version(library).unwrap_or(0)) + 1
    }

    /// The version its draft of `library` begins from and the newest installed, where that is a
    /// later one: publishing the draft has the classes the newer one moved where it has them, and
    /// leaves out what else it changed (issue 380). It lists the installed libraries, so not once
    /// a frame.
    pub fn overtaken(&self, library: &str) -> Option<(u32, u32)> {
        let from = self.model.library_version(library)?;
        let newest = self.next_version(library) - 1;
        (newest > from).then_some((from, newest))
    }

    /// Publishes the model's draft of `library` as `version`, which the model then uses: a request
    /// of the user's own, accepted at once, since publishing is what a request does. One step of
    /// undo.
    pub fn publish_draft(&mut self, library: &str, version: u32, take_over: bool) -> Result<(), Refusal> {
        self.publish(format!("Publish my changes to {library} as version {version}"), json!({ "library": library }), take_over)
    }

    /// Publishes the model's draft of `library` as `name`, a new library of its own, which the model
    /// then uses in `library`'s place (ADR 0049). One step of undo, which leaves the new library.
    pub fn publish_as_own(&mut self, library: &str, name: &str, take_over: bool) -> Result<(), Refusal> {
        self.publish(format!("Publish my changes to {library} as {name}, a library of my own"), json!({ "from": library, "library": name }), take_over)
    }

    /// The library whose draft the waiting request `request` asks to publish, if it asks that.
    pub fn asks_to_publish(&self, request: &str) -> Option<String> {
        let publish = self.latest().requests.iter().find(|waiting| waiting.id == request)?.publish.as_ref()?;
        publish.module.is_none().then(|| publish.from.clone().unwrap_or_else(|| publish.library.clone()))
    }

    /// Every library's name that is taken here, for a new one.
    pub fn library_names(&self) -> BTreeSet<String> {
        let installed = self.installed_libraries().unwrap_or_default();
        installed.into_iter().map(|installed| installed.library).chain(self.latest().libraries.iter().map(|(library, _)| library.clone())).collect()
    }

    /// What publishing the module `module` of the open model's own code as a library starts
    /// from. It lists the installed libraries, so not once a frame.
    pub fn module_publishing(&self, module: &str) -> ModulePublishing {
        let installed = self.installed_libraries().unwrap_or_default();
        let mut proposed = BTreeMap::new();
        for publish in self.latest().requests.iter().filter(|request| request.state == RequestState::Waiting).filter_map(|request| request.publish.as_ref()) {
            let version = proposed.entry(publish.library.clone()).or_insert(0);
            *version = publish.version.max(*version);
        }
        ModulePublishing {
            refused: None,
            module: module.to_string(),
            name: module.to_string(),
            newest: installed.into_iter().filter_map(|listed| Some((listed.library, *listed.versions.first()?))).collect(),
            proposed,
        }
    }

    /// Publishes the module `module` of the model's own code as `library`'s version `version`,
    /// as `publish_draft` does a draft. The model stays as it is, with its own module. Undo takes
    /// the request back, never the version.
    pub fn publish_module(&mut self, module: &str, library: &str, version: u32, take_over: bool) -> Result<(), Refusal> {
        self.publish(format!("Publish my module {module} as {library} version {version}"), json!({ "module": module, "library": library }), take_over)
    }

    /// Publishes what `publish` names, a request's publish entry, by a request in the user's
    /// `words` that is accepted at once, in one step of undo.
    fn publish(&mut self, words: String, publish: Value, take_over: bool) -> Result<(), Refusal> {
        self.begin_group();
        let published = self.request_and_accept(words, publish, take_over);
        self.end_group();
        published
    }

    fn request_and_accept(&mut self, words: String, publish: Value, take_over: bool) -> Result<(), Refusal> {
        let taken = |id: &String| self.latest().requests.iter().any(|request| request.id == *id);
        let request = (1..).map(|number| format!("r{number}")).find(|id| !taken(id)).expect("a number is free");
        self.change("add_request", json!({ "id": request, "words": words, "publish": publish }), take_over)?;
        let accepted = self.answer(&request, "accept", None);
        if accepted.is_err() {
            // It isn't left waiting for an answer nobody means to give.
            let _ = self.change("withdraw_request", json!({ "id": request }), take_over);
        }
        let without = |why: String| why.replace(". The request stays waiting", "");
        accepted.map_err(|refusal| match refusal {
            Refusal::Invalid(why) => Refusal::Invalid(without(why)),
            Refusal::Locked(why) => Refusal::Locked(without(why)),
            other => other,
        })
    }

    /// Throws away the model's draft of `library`, which then uses the version the draft was begun
    /// from again. One step of undo, which brings the draft back. Refused, naming what is in the
    /// way, while the model uses what only the draft has.
    pub fn discard_draft(&mut self, library: &str, take_over: bool) -> Result<(), Refusal> {
        self.change("discard_library_draft", json!({ "library": library }), take_over)?;
        self.libraries_changed.discarded.push(library.to_string());
        Ok(())
    }

    /// The library the model uses that a class or folder at `path` is in, or that `path` names.
    pub fn library_at(&self, path: &str) -> Option<String> {
        let first = path.split(crabsim_model::PATH_SEPARATOR).next()?;
        self.model.linked.iter().any(|linked| linked.name_in_model == first).then(|| first.to_string())
    }

    /// Where the class or folder at `path` in the model is changed: in this model's draft of the
    /// library it is of, by its path there, or in the model file.
    fn placed(&self, path: &str) -> (Option<String>, String) {
        match path.split_once(crabsim_model::PATH_SEPARATOR) {
            Some((library, inside)) if self.model.linked.iter().any(|linked| linked.name_in_model == library) => (Some(library.to_string()), inside.to_string()),
            _ => (None, path.to_string()),
        }
    }

    /// `change`, in this model's draft of `library` when there is one, which the first change
    /// makes from the version the model uses.
    fn change_in(&mut self, library: Option<String>, operation: &str, mut input: Value, take_over: bool) -> Result<(), Refusal> {
        if let Some(library) = library {
            input["library"] = json!(library);
        }
        self.change(operation, input, take_over)
    }

    /// Renames the class or folder at `from` to the path `to`, both in the model or both in one
    /// library.
    fn rename_path(&mut self, from: &str, to: &str, take_over: bool) -> Result<(), Refusal> {
        let ((library, from), (to_library, to)) = (self.placed(from), self.placed(to));
        if library != to_library {
            return Err(Refusal::Invalid("a class or folder moves only within this model or within its own library: to have a library's class here, copy it into this model".into()));
        }
        self.change_in(library, "rename_class", json!({ "name": from, "to": to }), take_over)
    }

    /// The newest version installed of each library the model itself names, through `get_library`.
    pub fn newest_libraries(&self) -> std::collections::HashMap<String, u32> {
        let (Some(path), Some(catalogue)) = (self.opened.as_deref(), self.catalogue.as_ref()) else { return Default::default() };
        let named: Vec<String> = self.model.libraries.iter().map(|(library, _)| library.clone()).collect();
        crate::libraries::newest(catalogue, path, &named)
    }

    /// The library a class comes from, as the window says it, such as "robots v2"; none for the
    /// model's own and the built-in classes.
    pub fn library_words(&self, class: &str) -> Option<String> {
        self.model.library_of(class).map(|linked| format!("{} v{}", linked.library.name, linked.library.version))
    }

    /// Each class of `paths` as the window names it where they appear together.
    pub fn names_apart(&self, paths: &[impl AsRef<str>]) -> Vec<String> {
        let paths: Vec<&str> = paths.iter().map(AsRef::as_ref).collect();
        crate::libraries::names_apart(&self.model, &paths)
    }

    /// What removing the class takes with it, as `remove_class` says: the classes deriving from
    /// it at any depth, and the instances of it or of them, each in file order.
    pub fn class_dependents(&self, name: &str) -> Dependents {
        if BUILT_IN_CLASSES.contains(&name) {
            return Dependents { classes: Vec::new(), instances: Vec::new() };
        }
        let mut family = vec![name.to_string()];
        let mut classes = Vec::new();
        loop {
            let more: Vec<String> = self
                .model
                .classes
                .iter()
                .filter(|class| family.contains(&class.parent) && !family.contains(&class.name))
                .map(|class| class.name.clone())
                .collect();
            if more.is_empty() {
                break;
            }
            family.extend(more.iter().cloned());
            classes.extend(more);
        }
        let order = |name: &String| self.model.classes.iter().position(|class| &class.name == name);
        classes.sort_by_key(order);
        let instances = self.model.instances.iter().filter(|instance| family.contains(&instance.class)).map(|instance| instance.name.clone()).collect();
        Dependents { classes, instances }
    }

    /// Removes the class with everything `class_dependents` names, and their connections, in one
    /// change. The window asks first, naming them.
    pub fn remove_class(&mut self, name: &str, take_over: bool) -> Result<(), Refusal> {
        let (library, name) = self.placed(name);
        self.change_in(library, "remove_classes", json!({ "names": [name], "delete_dependents": true }), take_over)
    }

    /// Makes a class of the instance's tuned values: a class called `name`, derived from the
    /// instance's class, with the values set on the instance, which then come off the instance as
    /// it becomes one of the new class. It behaves as before. One change, so a refusal changes
    /// nothing.
    pub fn make_class(&mut self, instance: &str, name: &str, take_over: bool) -> Result<(), Refusal> {
        let found = self.model.instances.iter().find(|candidate| candidate.name == instance).ok_or_else(|| Refusal::Invalid(format!("no instance is called `{instance}`")))?;
        let set = set_on(found);
        let added = json!({ "name": name, "parent": found.class, "attributes": found.attributes.to_json() });
        self.together(made_a_class(added, name, vec![instance], &set), take_over)
    }

    /// One call of a change operation on the open model file, `input` without its path.
    fn change(&mut self, operation: &str, mut input: Value, take_over: bool) -> Result<(), Refusal> {
        let path = self.opened.clone().ok_or(Refusal::NoModel)?;
        input["path"] = json!(path);
        self.changing(take_over, |catalogue| catalogue.call(operation, input))
    }

    /// Several calls of change operations on the open model file as one gesture: one write and one
    /// step of undo, all of them or none (`Catalogue::call_together`).
    fn together(&mut self, calls: Vec<Call>, take_over: bool) -> Result<(), Refusal> {
        let path = self.opened.clone().ok_or(Refusal::NoModel)?;
        let calls = calls
            .into_iter()
            .map(|(operation, mut input)| {
                input["path"] = json!(path);
                (operation.to_string(), input)
            })
            .collect();
        self.changing(take_over, |catalogue| catalogue.call_together(&path, calls))
    }

    /// Makes a change to the open model file by `call`, past an agent's claim with `take_over`,
    /// keeping the lines a rename couldn't be carried into for the window to say.
    fn changing(&mut self, take_over: bool, call: impl FnOnce(&Catalogue) -> Result<Value, crabsim_catalogue::OperationError>) -> Result<(), Refusal> {
        self.finish_saving();
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        catalogue.set_take_over(take_over);
        let changed = call(catalogue);
        catalogue.set_take_over(false);
        let changed = changed.map_err(refusal_of)?;
        self.note_undo(&changed);
        self.not_renamed = changed["not_renamed"].as_array().into_iter().flatten().filter_map(|line| line["text"].as_str().map(str::to_string)).collect();
        Ok(())
    }

    // ---------- Tables and lists ----------

    /// Makes a change to a table or list of the model, one step of undo. Gives how many rows of it
    /// the model hasn't, which only a run has, so the change isn't made there.
    pub fn change_table(&mut self, change: &TableChange, take_over: bool) -> Result<usize, Refusal> {
        self.finish_saving();
        let open = |workspace: &Workspace, table: &str| Opened::read(workspace.latest(), table).map_err(Refusal::Invalid);
        let mut missing = 0;
        let calls = match change {
            TableChange::Rows { table, edits, by_entry } => {
                let opened = open(self, table)?;
                let (mut calls, mut rows) = (Vec::new(), opened.rows.clone());
                let width = (!opened.is_list()).then_some(opened.columns.columns.len());
                for edit in edits {
                    let edit = match by_entry {
                        Some(seen) => {
                            let (edit, left_out) = edit.in_rows(&opened, seen, &rows);
                            missing += left_out;
                            edit
                        }
                        // Rows sorted go by the rows there are, which someone else may have changed.
                        None => match &edit.sorted {
                            Some(was) => match crate::tables::sorted(self.latest(), table, &rows, was.by).map_err(Refusal::Invalid)? {
                                Some(edit) => edit,
                                None => continue,
                            },
                            None => edit.clone(),
                        },
                    };
                    calls.extend(edit.calls(table, &opened, &rows));
                    rows = edit.made(&rows, width);
                }
                if calls.is_empty() {
                    return Ok(missing);
                }
                if let (Some(library), _) = self.placed(&opened.owner) {
                    return self.set_rows_in_library(library, table, &rows, take_over).map(|()| missing);
                }
                calls
            }
            TableChange::Replace { table, rows } => {
                let opened = open(self, table)?;
                if let (Some(library), _) = self.placed(&opened.owner) {
                    return self.set_rows_in_library(library, table, rows, take_over).map(|()| 0);
                }
                self.whole_rows(&opened, table, rows)
            }
            TableChange::Columns { table, columns, from, rows } => {
                let opened = open(self, table)?;
                // The first column finds rows unless it is said otherwise, as here it may be by a class.
                let first = columns.columns.first().map(|column| column.heading.text());
                let index = columns.row_index.as_deref().or(first.filter(|_| opened.columns.row_index.is_some()));
                if opened.nested {
                    return Err(Refusal::Invalid("its columns are given with the column it lies in".into()));
                }
                if opened.is_own() {
                    let now = Columns { columns: columns.columns.clone(), row_index: index.map(str::to_string) };
                    let names = crate::tables::Names::new(self.latest());
                    let carried = |rows: &[crate::tables::Row]| crate::tables::carry(rows, &opened.columns, &now, from, &names).rows.into();
                    let mut set = vec![("columns", crate::tables::columns_json(&now.columns))];
                    set.extend(index.map(|index| ("row_index", json!(index))));
                    let (library, calls) = self.declared_again(&opened, set, rows.as_deref(), &carried)?;
                    return self.in_library_or_together(library, calls, take_over).map(|()| 0);
                }
                let mut set = vec![("columns", crate::tables::columns_json(&columns.columns))];
                set.extend(index.map(|index| ("row_index", json!(index))));
                set.extend(rows.as_ref().map(|rows| ("rows", rows_json(rows))));
                return self.set_on_owner(&opened, set, take_over).map(|()| 0);
            }
            TableChange::Read { table, columns, rows, file } => {
                let opened = open(self, table)?;
                if opened.remembers_no_file() {
                    let (table, rows) = (table.clone(), rows.clone());
                    let change = match columns {
                        Some(columns) => TableChange::Columns { table, columns: columns.clone(), from: vec![None; columns.columns.len()], rows: Some(rows) },
                        None => TableChange::Replace { table, rows },
                    };
                    return self.change_table(&change, take_over);
                }
                let mut set = Vec::new();
                if let Some(columns) = columns {
                    set.push(("columns", crate::tables::columns_json(&columns.columns)));
                    set.extend(columns.row_index.as_ref().map(|index| ("row_index", json!(index))));
                }
                set.push(("rows", rows_json(rows)));
                // It belongs to the rows, so one of the class's doesn't last.
                set.push(("csv_file", json!(file)));
                return self.set_on_owner(&opened, set, take_over).map(|()| 0);
            }
            TableChange::File { table, file } => {
                let opened = open(self, table)?;
                if opened.remembers_no_file() || opened.file.as_ref() == Some(file) {
                    return Ok(0);
                }
                return self.set_on_owner(&opened, vec![("csv_file", json!(file))], take_over).map(|()| 0);
            }
            TableChange::ValueType { table, kind, rows } => {
                let opened = open(self, table)?;
                if opened.is_own() {
                    let before = opened.columns.columns[0].kind.clone();
                    let names = crate::tables::Names::new(self.latest());
                    let carried = |rows: &[crate::tables::Row]| crate::tables::values_as(rows, &before, kind, &names).0;
                    let set = vec![("type", json!(Type::List(Box::new(kind.clone())).to_string()))];
                    let (library, calls) = self.declared_again(&opened, set, rows.as_deref(), &carried)?;
                    return self.in_library_or_together(library, calls, take_over).map(|()| 0);
                }
                let mut set = vec![("value_type", json!(kind.to_string()))];
                set.extend(rows.as_ref().map(|rows| ("rows", rows_json(rows))));
                return self.set_on_owner(&opened, set, take_over).map(|()| 0);
            }
            TableChange::Keep { tables } => {
                let mut calls = Vec::new();
                for (table, rows) in tables {
                    calls.extend(self.whole_rows(&open(self, table)?, table, rows));
                }
                calls
            }
        };
        if calls.is_empty() {
            return Ok(missing);
        }
        self.together(calls, take_over).map(|()| missing)
    }

    /// The calls that give a table of the model's own other rows, every one of them.
    fn whole_rows(&self, opened: &Opened, table: &str, rows: &[crate::tables::Row]) -> Vec<Call> {
        if opened.nested {
            // One in a cell is changed by its rows alone.
            let gone: Vec<Value> = (1..=opened.rows.len()).map(|place| json!(format!("#{place}"))).collect();
            let mut calls = Vec::new();
            if rows.is_empty() && !gone.is_empty() {
                calls.push(("remove_rows", json!({ "table": table, "rows": gone })));
            } else if !rows.is_empty() {
                calls.push(("add_rows", json!({ "table": table, "rows": rows_json(rows), "replace": true })));
            }
            return calls;
        }
        let operation = if opened.instance { "set_instance_values" } else { "set_class_values" };
        vec![(operation, values_of([(opened.owner.as_str(), opened.attribute.as_str(), rows_json(rows))]))]
    }

    /// Sets attributes of the object or class a table is, a library's in its draft.
    fn set_on_owner(&mut self, opened: &Opened, set: Vec<(&str, Value)>, take_over: bool) -> Result<(), Refusal> {
        let (library, owner) = if opened.instance { (None, opened.owner.clone()) } else { self.placed(&opened.owner) };
        let operation = if opened.instance { "set_instance_values" } else { "set_class_values" };
        self.change_in(library, operation, values_of(set.into_iter().map(|(attribute, value)| (owner.as_str(), attribute, value))), take_over)
    }

    /// The calls that declare the table or list `opened`, an attribute of a class's own, with `set`
    /// changed and `rows` to start from, and the library whose class it is. The rows that classes and objects following it have of their own go
    /// along, `carried` to the new columns.
    fn declared_again(&self, opened: &Opened, set: Vec<(&str, Value)>, rows: Option<&[crate::tables::Row]>, carried: &dyn Fn(&[crate::tables::Row]) -> crate::tables::Rows) -> Result<(Option<String>, Vec<Call>), Refusal> {
        let model = self.latest();
        let (class, attribute) = (opened.owner.as_str(), opened.attribute.as_str());
        let declared = model.class(class).filter(|_| !opened.instance).and_then(|class| class.attributes.to_json().get_mut("own_attributes").map(Value::take));
        let Some(mut declared) = declared.filter(|declared| declared.get(attribute).is_some()) else {
            return Err(Refusal::Invalid("its columns are given where it is declared, on its class".into()));
        };
        for (key, value) in set {
            declared[attribute][key] = value;
        }
        if let Some(rows) = rows {
            declared[attribute]["default"] = rows_json(rows);
        }
        let (library, placed) = self.placed(class);
        let declares = values_of([(placed.as_str(), "own_attributes", declared)]);
        if library.is_some() {
            return Ok((library, vec![("set_class_values", declares)]));
        }
        let follows = |resolved: Option<crabsim_model::Resolved>| resolved.is_some_and(|resolved| resolved.own(attribute).is_some_and(|own| own.declared_by == class));
        let own = |attributes: &crabsim_model::Attributes| match attributes.own_values.iter().find(|(name, _)| name == attribute) {
            Some((_, OwnValue::List(rows))) => Some(rows_json(&carried(rows))),
            _ => None,
        };
        let classes = model.classes.iter().filter_map(|class| Some((class.name.as_str(), attribute, own(&class.attributes).filter(|_| follows(model.resolve_class(&class.name)))?)));
        let objects = model.instances.iter().enumerate().filter_map(|(index, instance)| Some((instance.name.as_str(), attribute, own(&instance.attributes).filter(|_| follows(model.resolve(index)))?)));
        let (classes, objects): (Vec<_>, Vec<_>) = (classes.collect(), objects.collect());
        let mut calls = vec![("set_class_values", declares)];
        calls.extend((!classes.is_empty()).then(|| ("set_class_values", values_of(classes))));
        calls.extend((!objects.is_empty()).then(|| ("set_instance_values", values_of(objects))));
        Ok((None, calls))
    }

    /// Makes `calls` as one step: in the model, or the one there is in this model's draft of a library.
    fn in_library_or_together(&mut self, library: Option<String>, mut calls: Vec<Call>, take_over: bool) -> Result<(), Refusal> {
        match library {
            Some(library) => calls.pop().map_or(Ok(()), |(operation, input)| self.change_in(Some(library), operation, input, take_over)),
            None => self.together(calls, take_over),
        }
    }

    /// The rows of a table of a library's class, which that library's draft takes whole.
    fn set_rows_in_library(&mut self, library: String, table: &str, rows: &[crate::tables::Row], take_over: bool) -> Result<(), Refusal> {
        let open = self.latest().open_table(table).map_err(Refusal::Invalid)?;
        let whole = crate::tables::with_inner(&open.whole, &open.within, rows);
        let (_, owner) = self.placed(&open.owner);
        self.change_in(Some(library), "set_class_values", values_of([(owner.as_str(), open.attribute.as_str(), rows_json(&whole))]), take_over)
    }

    // ---------- Layouts ----------

    /// Makes a change to a layout (ADR 0046), past an agent's claim with `take_over`.
    pub fn change_layout(&mut self, change: &crate::layouts::LayoutChange, take_over: bool) -> Result<(), Refusal> {
        self.changing(take_over, |catalogue| catalogue.call(change.operation, change.input.clone()))
    }

    /// Accepts a layout's file as it is, as `adopt` does the open model's.
    pub fn adopt_layout(&mut self, name: &str) -> Result<(), String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let adopted = catalogue.call("adopt_model", json!({ "path": crate::layouts::path_of(name) })).map_err(|error| error.to_string())?;
        self.note_undo(&adopted);
        Ok(())
    }

    /// Has the open model stand in a layout there, or in none.
    pub fn use_layout(&mut self, layout: Option<&crabsim_model::LayoutUse>, take_over: bool) -> Result<(), Refusal> {
        let input = match layout {
            Some(layout) => json!({
                "layout": layout.name,
                "position": { "x": layout.position.x, "y": layout.position.y },
                "rotation_degrees": layout.rotation_degrees,
            }),
            None => json!({ "layout": "" }),
        };
        self.change("use_layout", input, take_over)
    }

    /// The project's files: those of its crabsim file, or of the models folder.
    pub fn tree(&self) -> Option<&TreeFolder> {
        self.catalogue.as_ref().map(|catalogue| catalogue.folder().tree())
    }

    /// The crabsim file the project is, or none for a models folder.
    pub fn crabsim_file(&self) -> Option<&Path> {
        self.catalogue.as_ref()?.folder().crabsim_file()
    }

    // ---------- Undo and redo ----------

    /// The open model file's change history, newest first: who changed what, and when.
    pub fn history(&self) -> Result<History, String> {
        let path = self.opened.as_deref().ok_or("no model file is open")?;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let read = catalogue.call("get_history", json!({ "path": path, "limit": 200 })).map_err(|error| error.to_string())?;
        Ok(History::from_json(&read))
    }

    /// Takes back the open model file's latest `steps` steps, each one change or everything one
    /// command did: the file is again as it was before them. `take_over` makes the step while an
    /// agent holds the file, which keeps its right. The window picks up the saved file through
    /// `check`.
    pub fn undo(&mut self, steps: usize, take_over: bool) -> Result<Stepped, Refusal> {
        self.step("undo_model", "undone", steps, take_over)
    }

    /// Brings back the `steps` steps last undone.
    pub fn redo(&mut self, steps: usize, take_over: bool) -> Result<Stepped, Refusal> {
        self.step("redo_model", "redone", steps, take_over)
    }

    fn step(&mut self, operation: &str, field: &str, steps: usize, take_over: bool) -> Result<Stepped, Refusal> {
        self.finish_saving();
        let path = self.opened.clone().ok_or(Refusal::NoModel)?;
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        catalogue.set_take_over(take_over);
        let stepped = catalogue.call(operation, json!({ "path": path, "steps": steps }));
        catalogue.set_take_over(false);
        let stepped = stepped.map_err(|error| match error.kind {
            ErrorKind::NotEditor => Refusal::NotEditor(error.message.clone()),
            ErrorKind::ChangedOutside => Refusal::ChangedOutside(error.message.clone()),
            ErrorKind::NothingToUndo => Refusal::Nothing(error.message.clone()),
            _ => Refusal::Invalid(error.to_string()),
        })?;
        // What the window draws now, against the file as the step left it.
        let before = self.latest();
        let after = catalogue.call("read_model", json!({ "path": path })).ok().map(|read| catalogue.read_text(&path, read["text"].as_str().unwrap_or_default()));
        let touched = after.map_or_else(Vec::new, |after| crate::history::touched(before, &after.model));
        Ok(Stepped { entries: History::from_json(&json!({ "entries": stepped[field] })).entries, touched })
    }

    /// From now on, every change the window makes is one step of undo, until `end_group`: around
    /// one command carried out as several changes, such as a macro whose lines go one a frame.
    pub fn begin_group(&self) {
        if let Some(catalogue) = &self.catalogue {
            catalogue.begin_group();
        }
    }

    /// Ends the group begun with `begin_group`.
    pub fn end_group(&self) {
        if let Some(catalogue) = &self.catalogue {
            catalogue.end_group();
        }
    }

    /// Who holds each model file in the folder, and the blocked agents.
    pub fn editors(&self) -> Result<Editors, String> {
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let read = catalogue.call("get_editors", json!({})).map_err(|error| error.to_string())?;
        Ok(Editors::from_json(&read))
    }

    /// Does one of the user's controls, if who holds the model it acts on and the blocked agents are
    /// still as `shown`, which is what the user decided on. Otherwise nothing is done, and the
    /// refusal holds the state now and what changed. Gives the state after.
    pub fn act(&mut self, shown: &Editors, action: EditAction) -> Result<Editors, ActRefusal> {
        self.finish_saving();
        // Taking and releasing are for the open model. The rest need none open.
        let opened = self.opened.clone();
        let path = match &action {
            EditAction::Take | EditAction::Release => opened.clone().ok_or_else(|| ActRefusal::Refused("no model file is open".into()))?,
            EditAction::Revoke(path) => path.clone(),
            EditAction::Block(_) | EditAction::Unblock(_) => opened.clone().unwrap_or_default(),
        };
        let now = self.editors().map_err(ActRefusal::Refused)?;
        if let Some(what) = shown.changes_on(&path, opened.as_deref(), &now) {
            return Err(ActRefusal::Changed { now, what });
        }
        let (operation, input) = match &action {
            EditAction::Take => ("take_model", json!({ "path": path })),
            EditAction::Release => ("release_model", json!({ "path": path })),
            EditAction::Revoke(path) => ("revoke_claim", json!({ "path": path })),
            EditAction::Block(agent) => ("block_agent", json!({ "agent": agent })),
            EditAction::Unblock(agent) => ("unblock_agent", json!({ "agent": agent })),
        };
        let catalogue = self.catalogue.as_ref().ok_or_else(|| ActRefusal::Refused("no project is open".into()))?;
        catalogue.call(operation, input).map_err(|error| ActRefusal::Refused(error.to_string()))?;
        self.editors().map_err(ActRefusal::Refused)
    }

    /// The folder's edit state on disk, which the window may watch for changes to who holds what.
    pub fn editing_file(&self) -> Option<PathBuf> {
        Some(self.catalogue.as_ref()?.folder().crabsim_folder().join(crabsim_catalogue::EDITING_FILE))
    }

    /// The open model file on disk, which the window may watch for changes, or the crabsim file it
    /// is in.
    pub fn watched_file(&self) -> Option<PathBuf> {
        let folder = self.catalogue.as_ref()?.folder();
        folder.crabsim_file().map(Path::to_path_buf).or_else(|| folder.model_file(self.opened.as_deref()?).ok())
    }

    /// The open model's whole name on this computer, which no other project's model has.
    pub fn whole_name(&self) -> Option<PathBuf> {
        self.catalogue.as_ref()?.folder().model_file(self.opened.as_deref()?).ok()
    }

    /// Whether the open model file was written outside crabsim, or crabsim never saved it, so
    /// crabsim refuses to change it until it's adopted.
    pub fn changed_outside(&self) -> bool {
        self.read.as_ref().is_some_and(|read| read.changed_outside)
    }

    /// Accepts the open model file as it is, so crabsim and agents may change it again.
    pub fn adopt(&mut self) -> Result<(), String> {
        self.finish_saving();
        let path = self.opened.clone().ok_or("no model file is open")?;
        let catalogue = self.catalogue.as_ref().ok_or("no project is open")?;
        let adopted = catalogue.call("adopt_model", json!({ "path": path })).map_err(|error| error.to_string())?;
        self.note_undo(&adopted);
        if let Some(read) = self.read.as_mut() {
            read.changed_outside = false;
        }
        Ok(())
    }

    /// The path of the model open, or none until one is opened.
    pub fn opened(&self) -> Option<&str> {
        self.opened.as_deref()
    }

    /// The model file last chosen that couldn't be read, or the open one if it can't be read any
    /// more, once.
    pub fn take_unread(&mut self) -> Option<Unread> {
        self.unread.take()
    }

    /// The model the window runs, with every object placed, in the scenario played if one is.
    /// Empty until one is opened.
    pub fn description(&self) -> &ModelDescription {
        match self.playing.as_ref().map(|playing| &playing.run) {
            Some(Ok(run)) => &run.description,
            _ => &self.description,
        }
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The seed every run from now on uses. It stays for the window, whatever model is open.
    pub fn set_seed(&mut self, seed: u64) {
        self.seed = seed;
    }

    pub fn measuring_period(&self) -> SimTime {
        self.measuring_period
    }

    /// The measuring period every run from now on uses, whose figures each count as one sample
    /// for the statistics window's intervals. It stays for the window, whatever model is open.
    pub fn set_measuring_period(&mut self, length: SimTime) {
        self.measuring_period = length;
    }

    /// A live session on the model open, in the scenario played if one is, clearing its figures at
    /// the end of that one's warm-up, with the seed and measuring period, on `clock`. A model with
    /// problems is never run, nor is a scenario with some, so its session is on an empty one.
    pub fn session<C: Clock>(&self, clock: C) -> LiveSession {
        let runs = self.flaws.is_none() && self.cannot_play().is_none();
        let mut model = if runs { self.description().clone() } else { ModelDescription::new() };
        // What its code reads and writes are files beside the project, each read once until a Reset.
        if runs
            && self.model.has_code()
            && let Some(catalogue) = &self.catalogue
        {
            let files = catalogue.folder().files_for_code();
            model.set_files(crabsim::CodeFiles::new(Arc::new(Noting { files, kept: self.kept_read.clone() })));
        }
        let warm_up = self.playing.as_ref().and_then(|playing| playing.run.as_ref().ok()).map(|run| run.warm_up());
        let (seed, period) = (self.seed, self.measuring_period);
        LiveSession::new(
            move || {
                let mut run = model.build(seed);
                run.set_measuring_period(Some(period));
                run.set_warm_up(warm_up);
                run
            },
            clock,
        )
    }

    /// The folder of the model files, or the one their crabsim file lies in, where the files that
    /// code names are.
    pub fn models_folder(&self) -> Option<&Path> {
        Some(self.catalogue.as_ref()?.folder().root())
    }

    /// The catalogue on the folder, for what the window asks of it.
    pub fn catalogue(&self) -> Option<&Catalogue> {
        self.catalogue.as_deref()
    }
}

/// A new model file: the model's own Station with what a Station starts with, and nothing else.
const NEW_MODEL: &str = r#"{"format_version": 5, "classes": [{"name": "Station", "attributes": {"process_time": "00:00:10"}}], "instances": []}"#;

/// The values building on a built-in class starts with: a Station works 10 s on each MU, where
/// the built-in Station's default is 0. The catalogue holds the rule, so commands and agents
/// follow it too.
pub fn template(class: &str) -> Option<Value> {
    crabsim_catalogue::commands::template(class)
}

/// A position as a model file writes it, to the centimetre so the file stays readable.
/// Where the model file at `path` stands, whole.
fn read_status(catalogue: &Catalogue, path: &str) -> Result<Value, String> {
    catalogue.call("get_status", json!({ "path": path, "full": true })).map_err(|error| error.to_string())
}

/// A layout rule as the expectation it is saved as, naming no scenario.
fn line_of(rule: &RuleEdit) -> LineEdit {
    LineEdit { text: rule.text.clone(), source: rule.source.clone(), assumptions: rule.assumptions.clone(), ..LineEdit::default() }
}

/// What is wrong with the model file at `path`.
fn validate(catalogue: &Catalogue, path: &str) -> Result<Value, String> {
    catalogue.call("validate_model", json!({ "path": path })).map_err(|error| error.to_string())
}

/// Runs these scenarios of the model file at `path`, with where it stands then, whole.
fn run_scenarios(catalogue: &Catalogue, path: &str, names: &[String]) -> Result<Value, String> {
    catalogue.call("run_scenarios", json!({ "path": path, "names": names, "full": true })).map_err(|error| error.to_string())
}

fn position_json(at: Position) -> Value {
    let round = |metres: f64| (metres * 100.0).round() / 100.0;
    let mut position = json!({ "x": round(at.x), "y": round(at.y) });
    if at.z != 0.0 {
        position["z"] = json!(round(at.z));
    }
    position
}

/// `path` with `.json` at the end.
fn with_json(path: &str) -> String {
    let path = path.trim();
    if path.ends_with(".json") { path.to_string() } else { format!("{path}.json") }
}

fn strings(list: &Value) -> Vec<String> {
    list.as_array().into_iter().flatten().filter_map(|item| item.as_str().map(str::to_string)).collect()
}

/// The chat (ADR 0031, spec issue 174): the agent starts when the chat is first opened, works in
/// the models folder with `crabsim-mcp` on it under its own identity, and ends with the window, so
/// a window without a chat runs nothing more.
impl Workspace {
    /// The agent the chat starts, given as a command, and a file each session is recorded to if
    /// given. Without one, the chat starts the agent the user chose (spec issue 174, PR 3).
    pub fn set_agent(&mut self, command: AgentCommand, log: Option<PathBuf>) {
        self.agent.give(command);
        self.agent.record_to(log);
    }

    /// Records each session of the chat's agent to `log`.
    pub fn set_chat_log(&mut self, log: Option<PathBuf>) {
        self.agent.record_to(log);
    }

    /// The chat starts with `starter` instead of a command, such as a fake agent in tests.
    pub fn set_agent_starter(&mut self, line: &str, starter: Starter) {
        self.agent.set_starter(line, starter);
    }

    /// The `crabsim-mcp` the agent starts, when not the one beside crabsim.
    pub fn set_mcp(&mut self, mcp: PathBuf) {
        self.agent.mcp = mcp;
    }

    /// crabsim's own folder for the user's agents, and how the ACP registry and installs are
    /// fetched: the user chooses the chat's agent from the registry.
    pub fn set_agents(&mut self, home: Home, fetch: std::sync::Arc<dyn Fetch>) {
        self.agent.set_home(home, fetch);
    }

    /// How a terminal login opens its window: a console window of its own, a fake one in tests.
    pub fn set_terminal(&mut self, terminal: Box<dyn Terminal + Send + Sync>) {
        self.agent.set_terminal(terminal);
    }

    /// The chat's agent: how it starts, the picker, installs and updates.
    pub fn chat_agent(&self) -> &ChatAgent {
        &self.agent
    }

    pub fn chat_agent_mut(&mut self) -> &mut ChatAgent {
        &mut self.agent
    }

    /// What the chat's agent runs, for showing.
    pub fn agent_line(&self) -> &str {
        self.agent.line()
    }

    /// Opens the chat: the first time, the agent starts, or the picker shows when none is chosen.
    /// Whether an agent started now. With no models folder, nothing starts, nor with a profile
    /// that can't be used, which `profile_refused` says why.
    pub fn open_chat(&mut self, waker: Waker) -> bool {
        if self.chat.is_some() || self.agent.choosing().is_some() {
            return false;
        }
        let Some(catalogue) = self.catalogue.as_ref() else { return false };
        // crabsim's defaults to read and copy (ADR 0035). The chat works without them, as
        // `crabsim-mcp` writes them too.
        let _ = crabsim_catalogue::write_defaults(catalogue.folder());
        let profile = match usable_profile(catalogue, &self.profile) {
            Ok(profile) => profile,
            Err(why) => {
                self.profile_refused = Some(why);
                return false;
            }
        };
        self.profile_refused = None;
        let project = Project::of(catalogue.folder());
        // The profile's skills, copied where harnesses look for them in the agent's working
        // directory, as crabsim's copies, so the user's own folders there stay.
        let skills = profile.chosen_skills(&catalogue.skills());
        for folder in crabsim_catalogue::HARNESS_SKILL_FOLDERS {
            let _ = crabsim_catalogue::install_skills(&skills, &project.working_directory().join(folder));
        }
        let first_message = catalogue.first_message_of(&profile).in_full();
        let setup = Setup { project, mcp: self.agent.mcp.clone(), operations: Operations::crabsim(), first_message, profile: Some(profile) };
        self.chat = self.agent.start(setup, waker);
        self.chat.is_some()
    }

    /// Starts a new conversation with the same agent and the MCP servers of Settings as they are
    /// now (spec issue 417); refused, saying why and leaving the open one as it is, while the
    /// agent works or once its profile can't be used any more.
    pub fn new_conversation(&mut self) -> Result<(), String> {
        self.chat_with_servers_now()?.new_conversation()
    }

    /// Opens the earlier conversation `id`, with the MCP servers as `new_conversation` does.
    pub fn open_earlier(&mut self, id: &str) -> Result<(), String> {
        self.chat_with_servers_now()?.open_earlier(id)
    }

    /// The chat, given the MCP servers its profile has now for its next conversation.
    fn chat_with_servers_now(&mut self) -> Result<&mut Chat, String> {
        let (Some(catalogue), Some(chat)) = (self.catalogue.as_ref(), self.chat.as_mut()) else { return Err("The chat has no agent.".to_string()) };
        // While the agent works the chat itself refuses, and nothing is read.
        if chat.conversation().can_switch() {
            chat.set_other_servers(usable_profile(catalogue, &self.profile)?.mcp_servers);
        }
        Ok(chat)
    }

    /// The agent profiles on the models folder, crabsim's first (ADR 0035).
    pub fn profiles(&self) -> Vec<crabsim_catalogue::Profile> {
        self.catalogue.as_deref().map(Catalogue::profiles).unwrap_or_default()
    }

    /// The profile the chat's agent starts with.
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// Why the chat's agent didn't start with the profile chosen, if it didn't.
    pub fn profile_refused(&self) -> Option<&str> {
        self.profile_refused.as_deref()
    }

    /// Chooses the profile the chat's agent starts with, ending the conversation, which starts
    /// again with it; refused, saying why, for one that can't be used.
    pub fn set_profile(&mut self, name: &str, waker: Waker) -> Result<(), String> {
        let profile = self.profiles().into_iter().find(|profile| profile.name == name).ok_or_else(|| format!("There is no agent profile {name}"))?;
        if !profile.problems.is_empty() {
            return Err(format!("The agent profile {name} can't be used: {}", profile.problems.join("; ")));
        }
        self.profile = name.to_string();
        self.chat = None;
        self.open_chat(waker);
        Ok(())
    }

    /// Ends the agent and starts it again, on a new conversation.
    pub fn restart_chat(&mut self, waker: Waker) -> bool {
        self.chat = None;
        self.open_chat(waker)
    }

    /// Ends the conversation and shows the picker, to choose another agent.
    pub fn change_agent(&mut self) {
        self.chat = None;
        self.agent.change();
    }

    /// Installs the agent the user agreed to, ending the conversation, as for an update; the
    /// agent starts once installed.
    pub fn install_agent(&mut self, plan: Plan) {
        self.chat = None;
        self.agent.install(plan);
    }

    /// Chooses the agent installed from the registry as `id`, and starts it as it is installed.
    pub fn use_agent(&mut self, id: &str) -> Result<(), String> {
        self.agent.use_installed(id)?;
        self.chat = None;
        if let Some(waker) = self.agent.waker() {
            self.open_chat(waker);
        }
        Ok(())
    }

    /// Chooses an agent given as a command line, which the registry doesn't list, and starts it.
    pub fn run_agent_command(&mut self, line: &str) -> Result<(), String> {
        self.agent.choose_command(line)?;
        self.chat = None;
        if let Some(waker) = self.agent.waker() {
            self.open_chat(waker);
        }
        Ok(())
    }

    /// Starts the login `id` on the card at `at`: a terminal login in a window of its own.
    pub fn log_in(&mut self, at: usize, id: &str) -> Result<(), String> {
        let chat = self.chat.as_mut().ok_or("The chat has no agent.")?;
        chat.log_in(at, id, self.agent.terminal())
    }

    /// The user ran the login the card showed in a terminal of their own.
    pub fn logged_in(&mut self) {
        if let Some(chat) = self.chat.as_mut() {
            chat.logged_in();
        }
    }

    pub fn chat(&self) -> Option<&Chat> {
        self.chat.as_ref()
    }

    pub fn chat_mut(&mut self) -> Option<&mut Chat> {
        self.chat.as_mut()
    }

    /// Takes in what came from the agent, the registry and an install, an agent installed
    /// starting. Whether anything changed, so the window draws again.
    pub fn poll_chat(&mut self) -> bool {
        let (mut changed, installed) = self.agent.poll();
        if installed.is_some() {
            self.chat = None;
            if let Some(waker) = self.agent.waker() {
                changed |= self.open_chat(waker);
            }
        }
        changed | self.chat.as_mut().is_some_and(Chat::poll)
    }

    /// Keeps the chat's request cards and the agent's answers in step with the models folder
    /// (spec issue 174, PR 2): the agent's name, from who holds a file it claimed; its requests
    /// in the files it works on, as cards, read when a turn ends, a wait for an answer begins or
    /// the user answers, on a card or in the Status tab; and the user's answers it wasn't given,
    /// taken for it and sent as a turn of crabsim's own while it waits for the user. Only this
    /// window answers while it holds the folder, so nothing is read on a timer and an idle window
    /// stays idle. Whether anything was read or sent.
    pub fn sync_requests(&mut self) -> bool {
        // A change being saved holds the lock these reads would wait for. Its end wakes the window.
        if self.being_saved() {
            return false;
        }
        let (Some(catalogue), Some(chat)) = (self.catalogue.as_ref(), self.chat.as_mut()) else { return false };
        let conversation = chat.conversation_mut();
        for path in conversation.claims_to_read() {
            if let Ok(editors) = catalogue.call("get_editors", json!({ "path": path }))
                && let Some(client) = editors["files"][0]["claim"]["client"].as_str() {
                    conversation.learn_agent(client);
                }
        }
        if !conversation.may_have_requests() {
            return false;
        }
        let files = conversation.files().to_vec();
        let mut changed = false;
        if self.behind.requests && self.behind.nothing_comes() {
            self.behind.requests = false;
        }
        if !self.behind.requests && conversation.take_reading() {
            self.behind.requests = true;
            let files = files.clone();
            self.behind.ask(catalogue, move |catalogue| {
                Answer::Requests(files.into_iter().filter_map(|path| read_status(catalogue, &path).ok().map(|status| (path, status))).collect())
            });
            changed = true;
        }
        // Reading them may tell whose they are, so the answers wait for that.
        if !self.behind.requests && conversation.ready_for_answers() && conversation.take_delivery() {
            let agents = conversation.agents().to_vec();
            let taken: Vec<Value> = files.iter().flat_map(|path| agents.iter().map(move |agent| (path, agent))).filter_map(|(path, agent)| catalogue.call("take_answers", json!({ "path": path, "agent": agent })).ok()).collect();
            changed |= chat.tell(&taken);
        }
        changed
    }

    /// Reads again how the runs the chat's agent started stand, those that may still change and
    /// weren't read in the last `RUN_READ_EVERY`, from the results store through `run_status`
    /// (spec issue 174, PR 6). Whether any changed, and whether any still goes on, so the window
    /// draws again a second later.
    pub fn sync_runs(&mut self, now: std::time::Instant) -> (bool, bool) {
        let (Some(catalogue), Some(chat)) = (self.catalogue.as_ref(), self.chat.as_ref()) else { return (false, false) };
        let mut changed = false;
        let mut going = false;
        let runs: Vec<String> = chat.conversation().entries().iter().filter_map(|entry| if let crabsim_chat::Entry::Tool(call) = entry { Some(call.runs()) } else { None }).flatten().collect();
        for run in runs {
            let known = self.runs.get(&run);
            if known.is_some_and(RunProgress::finished) {
                continue;
            }
            // A run the store doesn't know, such as one the agent made up, is read again only on
            // frames drawn anyway, so it never keeps an idle window drawing.
            going |= known.is_none_or(|known| known.state != UNKNOWN);
            if known.is_some_and(|known| now.duration_since(known.read) < RUN_READ_EVERY) {
                continue;
            }
            let read = match catalogue.call("run_status", json!({ "run": run })) {
                Ok(status) => RunProgress {
                    state: status["state"].as_str().unwrap_or("running").to_string(),
                    observations: status["observations"].as_u64().unwrap_or(0) as u32,
                    ended: status["ended"].as_u64().unwrap_or(0) as u32,
                    read: now,
                },
                Err(_) => RunProgress { state: UNKNOWN.to_string(), observations: 0, ended: 0, read: now },
            };
            changed |= known.is_none_or(|known| (&known.state, known.observations, known.ended) != (&read.state, read.observations, read.ended));
            self.runs.insert(run, read);
        }
        (changed, going)
    }

    /// The size in bytes of crabsim's tool list and instructions as `crabsim-mcp` offers them to an
    /// agent: each operation but the user's own, its name, description and input schema, and the
    /// first message (spec issue 174, PR 6, ADR 0035). Worked out once.
    pub fn tool_list_bytes() -> usize {
        static BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        *BYTES.get_or_init(|| {
            let tools: usize = Catalogue::all_operations()
                .iter()
                .filter(|operation| !operation.user_only)
                .map(|operation| json!({ "name": operation.name, "description": operation.description, "inputSchema": operation.agent_input_schema }).to_string().len())
                .sum();
            tools + crabsim_catalogue::first_message().len()
        })
    }

    /// How the run `run` stood when last read, if the store knows it.
    pub fn run_progress(&self, run: &str) -> Option<&RunProgress> {
        self.runs.get(run).filter(|progress| progress.state != UNKNOWN)
    }

    /// Answers the request on the chat card at `at` as the user, through `answer_request`. The
    /// card shows the answer, which goes to the agent with the next `sync_requests`, or why
    /// crabsim refused it, the card still waiting.
    pub fn answer_card(&mut self, at: usize, answer: crabsim_chat::Answer, comment: Option<&str>) -> Result<(), String> {
        self.finish_saving();
        let answered = self.card_answer(at, answer, comment)?;
        let done = self.save_card_answer(&answered).map_err(|refusal| refusal.to_string());
        self.card_answered(&answered, done)
    }

    /// The user's answer on the chat card at `at`, for `save_card_answer`, also away from the
    /// drawing thread, and then `card_answered`.
    pub fn card_answer(&self, at: usize, answer: crabsim_chat::Answer, comment: Option<&str>) -> Result<CardAnswer, String> {
        let chat = self.chat.as_ref().ok_or("the chat isn't open")?;
        let card = chat.conversation().card(at).ok_or("there is no request there")?;
        let comment = comment.map(str::trim).filter(|comment| !comment.is_empty()).map(str::to_string);
        Ok(CardAnswer { at, path: card.path.clone(), request: card.id.clone(), answer, comment })
    }

    /// Answers the request in its model file.
    pub fn save_card_answer(&mut self, answered: &CardAnswer) -> Result<(), Refusal> {
        let catalogue = self.catalogue.as_ref().ok_or(Refusal::NoModel)?;
        let mut input = json!({ "path": answered.path, "request": answered.request, "answer": answered.answer.name() });
        if let Some(comment) = &answered.comment {
            input["comment"] = json!(comment);
        }
        let done = catalogue.call("answer_request", input).map_err(|error| match error.kind {
            ErrorKind::Locked => Refusal::Locked(error.message),
            _ => Refusal::Invalid(error.message),
        })?;
        self.note_undo(&done);
        if self.opened.as_ref() == Some(&answered.path) {
            self.note_libraries(&done);
        }
        Ok(())
    }

    /// Has the card show its answer, or why crabsim refused it.
    pub fn card_answered(&mut self, answered: &CardAnswer, done: Result<(), String>) -> Result<(), String> {
        let chat = self.chat.as_mut().ok_or("the chat isn't open")?;
        // The chat may have been started again meanwhile, with other cards.
        chat.conversation().card(answered.at).filter(|card| card.path == answered.path && card.id == answered.request).ok_or("there is no request there")?;
        match done {
            Ok(()) => chat.conversation_mut().card_answered(answered.at, answered.answer, answered.comment.clone()),
            Err(why) => {
                chat.conversation_mut().card_refused(answered.at, why.clone());
                Err(why)
            }
        }
    }
}

