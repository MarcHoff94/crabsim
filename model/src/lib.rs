//! crabsim's model files: a model as readable JSON that people, agents and scripts can write, with
//! classes and inheritance, validation that reports every problem at once, one canonical form for
//! saving, and building into the engine's `ModelDescription`. The format is described in
//! `docs/design/model-file.md`, and why it lives in its own crate in ADR 0009.
//!
//! ```no_run
//! let text = std::fs::read_to_string("models/demo.json").unwrap();
//! let model = crabsim_model::load(&text).expect("a valid model");
//! let mut run = model.to_description().build(7);
//! ```

mod bounds;
mod build;
mod carrying;
pub use carrying::AttributeTable;
mod check;
mod classes_first;
mod code;
pub mod ends;
pub use ends::EndFit;
pub use code::{library_folder, library_wasm, load_module, model_code_folder, values_as_read, CodeFiles, CodeUse, CODE_FOLDER, LIBRARIES, MODELS_CODE};
mod code_files;
pub mod decisions;
pub use decisions::{ChangeWords, DecisionNames, DecisionWords};
pub mod agree;
pub use agree::{Answer, ClashAnswer, ClashChoice, DiscardLibraryDraft, Draft, Grant, ImportLibrary, Line, LinePlace, Publish, Request, RequestState, RunSettings, Said, Settings, Standing, UseLibrary, WaitingFor};
pub mod expect;
mod form;
mod figures;
pub use figures::LayoutFigures;
mod footprint;
mod from_stages;
pub use from_stages::InStage;
pub use form::{fixed_form, fixed_layout_form, fixed_library_form, saved_with_folders};
pub use expect::Expectation;
mod find;
mod file_tree;
pub use file_tree::{FileTree, Stamp, TreeFolder};
pub mod hall;
pub use hall::{Hall, Misfit};
pub mod layout;
mod layout_rule;
pub use layout_rule::{LayoutFigure, LayoutJudgement, LayoutRule, LayoutUnit};
pub use layout::{is_layout, load_layout, load_layout_what_can_be_read, Drawing, Layout, LayoutUse, LAYOUTS_FOLDER};
pub use crabsim_code;
pub mod needed;
pub mod observe;
pub use observe::{AppliedRow, Applies, ChangeHook, ObserverRow, RowCall};
pub mod path;
mod read;
mod routes;
pub use routes::ClassExit;
pub use read::CONVERTED_REASON;
pub mod library;
mod rename;
pub use rename::{enum_attributes_in_file, rename_enum_in_file, rename_enum_word_in_file, rename_in_file, rename_in_file_with, NotRenamed, Renamed};
mod sketch;
pub use sketch::{NoKind, Placeholder, Sketch, SketchedConnection};
pub mod using;
pub use using::{kept_name, libraries_named, load_with_libraries, load_with_libraries_what_can_be_read, LibraryPlaces, LibraryRefused, LinkedLibrary, MeetingAnswer, MeetingChoice, MeetingVersion, VersionChoices, KEEP_ALL, VersionsMeeting, LIBRARIES_FOLDER};
pub use library::{hash_of_files, is_library_id, library_id, load_library, stated_id, version_hash, versions_in, Library, Move, LIBRARY_FILE, LIBRARY_FORMAT_VERSION};
pub mod rules;
pub mod scenario;
pub use scenario::{ChangedValue, Changeable, Except, InScenario, NewValue, Scenario, ScenarioDraft};
pub mod schema;
pub mod orders;
pub use orders::{Made, OrderColumns};
mod overlap;
mod suggest;
mod csv;
pub mod lookup;
pub use lookup::Lookup;
pub mod tables;
pub use csv::separator as csv_separator;
pub use tables::{cells_of_csv, csv_of_rows, rows_json, rows_of_csv, Columns, Heading, OpenTable, OwnTable, TableColumn};
mod shapes;
pub use shapes::{LibraryNames, Shapes};
pub mod types;
pub use types::{AttributeType, Enum, ValueType, Way, WrongType};
mod warn;
mod write;

pub use crabsim::{Capacity, CsvWrites, ExitStrategy, Side, StartMode};
pub use path::{Bend, DEFAULT_PATH, Direction, Segment, path_length};
use crabsim::{Dimensions, ObjectKind, Position, SimTime};
use serde::Serialize;
use std::collections::HashSet;
use std::fmt;

/// The format version this crabsim writes. Version 2 made connections a list of their own (ADR
/// 0014), and version 1 isn't read any more. Version 3 made requests hold their draft lines and
/// the user's answers, the expectations only what is agreed (ADR 0030, amended on 2026-11-28):
/// version 2 is still read, its requests and expectations converted. Version 4 made models
/// checked in scenarios (ADR 0043): version 3 is still read, its stages converted. Version 5 gave
/// every value a type (ADR 0044): a share is written `97%` rather than 0.97, a type by its name,
/// `String` rather than `text`, and `enums` came. Version 4 is still read, and needs no converting.
pub const FORMAT_VERSION: u64 = 5;

/// The older format versions this crabsim reads and saves as [`FORMAT_VERSION`]. In version 2,
/// expectations each had a `state`, `proposed` when left out, and requests listed them. In versions
/// 2 and 3, a model had stages.
pub const OLDER_VERSIONS: [u64; 3] = [4, 3, 2];

/// An exit strategy's name in a file.
pub fn exit_strategy_name(strategy: ExitStrategy) -> &'static str {
    match strategy {
        ExitStrategy::FirstInFirstOut => "first_in_first_out",
        ExitStrategy::LastInFirstOut => "last_in_first_out",
    }
}

pub fn exit_strategy_from_name(name: &str) -> Option<ExitStrategy> {
    [ExitStrategy::FirstInFirstOut, ExitStrategy::LastInFirstOut].into_iter().find(|&strategy| exit_strategy_name(strategy) == name)
}

/// Where a table's files written by code go (ADR 0047), as a file names it.
pub fn csv_writes_name(writes: CsvWrites) -> &'static str {
    match writes {
        CsvWrites::PerRun => "per_run",
        CsvWrites::Always => "always",
        CsvWrites::Never => "never",
    }
}

pub fn csv_writes_from_name(name: &str) -> Option<CsvWrites> {
    CSV_WRITES.into_iter().find(|&writes| csv_writes_name(writes) == name)
}

pub(crate) const CSV_WRITES: [CsvWrites; 3] = [CsvWrites::PerRun, CsvWrites::Always, CsvWrites::Never];

/// A Station's start mode's name in a file.
pub fn start_name(start: StartMode) -> &'static str {
    match start {
        StartMode::Individual => "individual",
        StartMode::Batch => "batch",
    }
}

pub fn start_from_name(name: &str) -> Option<StartMode> {
    [StartMode::Individual, StartMode::Batch].into_iter().find(|&start| start_name(start) == name)
}

/// The built-in classes every chain of classes ends in: the material-flow objects, the tables
/// (ADR 0044) and the built-in MU class (ADR 0021).
pub const BUILT_IN_CLASSES: [&str; 13] =
    ["Source", "Station", "Buffer", "Drain", "Conveyor", "CrossConveyor", "IndexingTable", "AssemblyStation", "DisassemblyStation", "Table", "List", ORDER_LIST, BUILT_IN_MU_CLASS];

/// The built-in classes of material-flow objects, which instances are made from.
pub const BUILT_IN_OBJECT_CLASSES: [&str; 9] = ["Source", "Station", "Buffer", "Drain", "Conveyor", "CrossConveyor", "IndexingTable", "AssemblyStation", "DisassemblyStation"];

/// The built-in classes of tables (ADR 0044): objects of the model that hold data, with no
/// connections, MUs, states or figures.
pub const BUILT_IN_TABLE_CLASSES: [&str; 3] = ["Table", "List", ORDER_LIST];

/// The built-in class of the tables a Source works off (ADR 0044), the one built-in class that
/// derives from another: a `Table` with columns of its own (`orders.rs`). A chain of classes goes
/// through it, so its tables are of the built-in class `Table` wherever that is asked.
pub const ORDER_LIST: &str = "Order list";

/// The built-in class that a built-in class derives from: `Table` for `Order list`, none for the rest.
pub fn built_in_parent(class: &str) -> Option<&'static str> {
    (class == ORDER_LIST).then_some("Table")
}

/// Whether a built-in class is a table's, a `Table`, a `List` or an `Order list`: whatever is about material flow, such
/// as connections, figures and states, leaves its objects out.
pub fn is_table(built_in: &str) -> bool {
    BUILT_IN_TABLE_CLASSES.contains(&built_in)
}

/// Whether a built-in class runs on the Station's code (ADR 0034, ADR 0036): a Station, an Indexing
/// table, an Assembly or a Disassembly station, each reported as a Station.
pub fn station_like(built_in: &str) -> bool {
    matches!(built_in, "Station" | "IndexingTable" | "AssemblyStation" | "DisassemblyStation")
}

/// Whether a built-in class loads or unloads MUs (ADR 0036): an Assembly or a Disassembly station.
pub fn joins(built_in: &str) -> bool {
    matches!(built_in, "AssemblyStation" | "DisassemblyStation")
}

/// The built-in classes whose geometry counts (ADR 0021): MUs must fit them.
pub fn geometry_aware(built_in: &str) -> bool {
    matches!(built_in, "Conveyor" | "CrossConveyor")
}

/// A cross conveyor's exit sides and the destinations each takes (spec issue 148), by side.
pub type Exits = std::collections::BTreeMap<Side, Vec<String>>;

/// The built-in MU class, which every MU class derives from (ADR 0021). A Source makes MUs of it
/// unless given another.
pub const BUILT_IN_MU_CLASS: &str = "MU";

/// What joins a class's folders and its own name in its path (ADR 0040): `Welding/Robot cell`.
/// No name of a class, MU class, folder, library or instance holds it otherwise.
pub const PATH_SEPARATOR: char = '/';

/// What names a version of a library kept beside another, as in `conveyors@3/Pallet` (ADR 0040,
/// spec issue 339, question 1): reserved in every name together with `/`, so no file that uses it
/// today breaks when kept versions come.
pub const VERSION_MARK: char = '@';

/// A class's own name, the last part of its path: `Robot cell` for `Welding/Robot cell`. The
/// window shows it, and an instance placed takes it (`Robot cell 3`).
pub fn own_name(path: &str) -> &str {
    path.rsplit_once(PATH_SEPARATOR).map_or(path, |(_, name)| name)
}

/// The folder a class's path puts it in, `Welding` for `Welding/Robot cell`, or `None` at the root.
pub fn folder_of(path: &str) -> Option<&str> {
    path.rsplit_once(PATH_SEPARATOR).map(|(folder, _)| folder)
}

/// What is wrong with a path of folders and a name, each part as a name: none empty, none with
/// spaces at either end, none holding the reserved `@`. `None` when it is sound.
pub fn path_problem(path: &str) -> Option<String> {
    if path.contains(VERSION_MARK) {
        return Some(format!("`{VERSION_MARK}` is kept for naming a library's kept version, so no name can hold it"));
    }
    let parts: Vec<&str> = path.split(PATH_SEPARATOR).collect();
    if parts.len() > 1 && parts.iter().any(|part| part.is_empty()) {
        return Some(format!("`{path}` has an empty part: a path is folders and a name joined by single `/`s, such as `Welding/Robot cell`"));
    }
    if parts.iter().any(|part| part.trim() != *part) {
        return Some(if parts.len() == 1 {
            "a name can't start or end with spaces".to_string()
        } else {
            format!("`{path}` has a part starting or ending with spaces: each folder's name and the class's own name are trimmed names")
        });
    }
    None
}

/// "a" or "an" before a built-in class's name, as in "an MU" or "a Station".
pub fn article(built_in: &str) -> &'static str {
    if matches!(built_in, BUILT_IN_MU_CLASS | "IndexingTable" | "AssemblyStation") { "an" } else { "a" }
}

/// A model, as a file holds it: valid once `load` or `check` finds no problem.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    /// The `$schema` a file names, for editors. crabsim keeps it and otherwise ignores it.
    pub schema: Option<String>,
    /// About the model as a whole.
    pub description: Option<String>,
    /// The layout it stands in, a file of its own (ADR 0046). A run never reads it.
    pub layout: Option<LayoutUse>,
    /// The enums of the user's own (ADR 0044), each a type by its name: the model's, in the order
    /// the file lists them, and then those of the libraries it uses, never saved with it.
    pub enums: Vec<Enum>,
    /// The model's own classes, in any order. A class's name is its path (ADR 0040): its folders
    /// and its own name joined by `/`, such as `Welding/Robot cell`.
    pub classes: Vec<Class>,
    /// Folders the model keeps that no class's path names (ADR 0040), such as a new folder still
    /// empty, so it survives saving. Each a path of folders, `Welding/Robots`. A folder a class's
    /// path names may be listed too: saving leaves it out. [`Model::folders`] gives them all.
    pub folders: Vec<String>,
    /// In Init order: an instance's id is its place here.
    pub instances: Vec<Instance>,
    /// The ways MUs pass from one instance to another, in any order: each carries its own place
    /// in both orders it belongs to.
    pub connections: Vec<Connection>,
    /// The model's hooks around Init and Reset (ADR 0029). None by default.
    pub hooks: ModelHooks,
    /// The libraries its hooks may call, each with the version it uses, in the file's order
    /// (spec issue 156, PR 3b-3): `{"sorting": 2}` lets a hook call `sorting.<function>` from
    /// `code/lib/sorting/v2.wasm`.
    pub libraries: Vec<(String, u32)>,
    /// What the model must achieve, each a check crabsim judges on its own (ADR 0030), in the
    /// order the file lists them: exactly what is agreed, the user's own and those of accepted
    /// requests.
    pub expectations: Vec<Expectation>,
    /// What the user or an agent wants from the model, each with the draft lines that would
    /// check it and the user's answers (ADR 0030).
    pub requests: Vec<Request>,
    /// The conditions the model is checked under (ADR 0043), in the order the file lists them.
    pub scenarios: Vec<Scenario>,
    /// The libraries it uses as loaded with them (ADR 0040, spec issue 339, PR M3): those
    /// `libraries` names and the ones they build on, their classes among `classes`. Never saved.
    pub linked: Vec<crate::using::LinkedLibrary>,
    /// What the model chose where two versions of a library meet (ADR 0040, spec issue 339, PR
    /// M4), as its `libraries` entries hold it beside their versions.
    pub version_choices: crate::using::VersionChoices,
    /// Where two versions of a library meet with nothing in `version_choices` saying which to
    /// use, as loaded with its libraries, each with its choices. Never saved.
    pub meetings: Vec<crate::using::VersionsMeeting>,
    /// In the model of a scenario ([`InScenario`]), the texts its rows took from attributes of the
    /// user's own, by the attribute's name: a line comparing with one stays right, though nothing has it
    /// there. Empty in any other model. Saved, since a run keeps the scenario's model as its file.
    pub texts_replaced: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
}

/// The way from one instance to another along which MUs pass, with its place in the order its
/// object offers MUs on and in the order of the connections into the object it leads to.
#[derive(Debug, Clone, PartialEq)]
pub struct Connection {
    pub from: String,
    pub to: String,
    /// Its place among the connections out of `from`, from 1: the order MUs are offered to its
    /// successors, round-robin. 1 to n with no gaps or repeats.
    pub exit: u64,
    /// Its place among the connections into `to`, from 1, for an entrance rule to read. Nothing
    /// reads it yet, so it doesn't change results. 1 to n with no gaps or repeats.
    pub entrance: u64,
    /// What the connection is, such as "via the lift".
    pub description: Option<String>,
    /// The side of `from` it leaves by, given when `from` is a cross conveyor, and only then.
    pub from_side: Option<Side>,
    /// The side of `to` it comes in by, given when `to` is a cross conveyor, and only then.
    pub to_side: Option<Side>,
}

impl Connection {
    pub fn new(from: impl Into<String>, to: impl Into<String>, exit: u64, entrance: u64) -> Connection {
        Connection { from: from.into(), to: to.into(), exit, entrance, description: None, from_side: None, to_side: None }
    }
}

/// A class of the user's own, derived from a built-in class or another derived class, or this
/// model's own values for a built-in class, which takes its name and has no parent.
#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    /// Unique among classes. A built-in class's name makes it that built-in's refinement.
    pub name: String,
    /// The class it derives from, built-in or derived. A refinement's is its own name, as the
    /// built-in class it refines, and isn't written to the file.
    pub parent: String,
    /// Only the values this class changes from its parent.
    pub attributes: Attributes,
    /// The library it comes from by its name in the model, when a model uses one (ADR 0040, spec
    /// issue 339, PR M3), its path then that name and its path there, `robots/Welding/Robot
    /// cell`; for a kept version the name holds the version, `conveyors@3` (PR M4). Never saved
    /// in the model file, and changed only in its library. `None` for the model's own.
    pub library: Option<String>,
}

impl Class {
    pub fn new(name: impl Into<String>, parent: impl Into<String>) -> Class {
        Class { name: name.into(), parent: parent.into(), attributes: Attributes::default(), library: None }
    }

    /// This model's own values for the built-in class `built_in`, with none set yet.
    pub fn refining(built_in: &str) -> Class {
        Class::new(built_in, built_in)
    }

    /// Whether this is this model's own values for a built-in class, rather than a class derived
    /// from one.
    pub fn refines_built_in(&self) -> bool {
        BUILT_IN_CLASSES.contains(&self.name.as_str())
    }
}

/// One material-flow object in a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// Unique among instances.
    pub name: String,
    /// A built-in class or one of the model's own.
    pub class: String,
    /// Its stream: with a run's seed, it gives the instance's random numbers. It's given when the
    /// instance is placed and stays, whatever else changes in the model, so runs of two variants
    /// with the same seed draw the same numbers for it. Unique in the model. `load` gives every
    /// instance one: see [`Model::assign_streams`].
    pub stream: Option<u64>,
    /// The centre of its footprint, in metres. `None` leaves placing it to a view.
    pub position: Option<Position>,
    /// Only the values set on this instance, where its inheritance is cut. Anything else comes
    /// from its class.
    pub attributes: Attributes,
}

impl Instance {
    /// An instance of `class` called `name`, with nothing set on it.
    pub fn new(name: impl Into<String>, class: impl Into<String>) -> Instance {
        Instance { name: name.into(), class: class.into(), stream: None, position: None, attributes: Attributes::default() }
    }
}

/// The attributes a class or instance can set. `None` means not set here, so inherited.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attributes {
    /// A Source's time between creating an MU and offering it on. 0 by default: the next MU as
    /// soon as one leaves.
    pub interval: Option<SimTime>,
    /// A Station's time working on each MU. 0 by default: a dummy Station. With
    /// `process_time_rules`, its own time, which they fall back on.
    pub process_time: Option<SimTime>,
    /// A Station's process time by code (ADR 0044): the function asked once for each MU as it
    /// enters, how long it is worked on. A file writes it and `process_time`, the Station's own time,
    /// as one, `{"code": {...}, "default": "20"}`, set and inherited as a whole as lines are. A
    /// Station has lines or code, never both. None by default.
    pub process_time_code: Option<CodeCall>,
    /// A Station's process time by MU (ADR 0030), as when/then lines in their canonical form, each
    /// giving a time or `default`, `process_time` being the Station's own time. A file writes both
    /// as one `process_time`, `{"rules": [...], "default": "20"}`, set and inherited as a whole, so
    /// it is set only where `process_time` is. None by default: the same time for every MU.
    pub process_time_rules: Option<Vec<String>>,
    /// Named random failure profiles, for any object, independent of each other. None by default:
    /// it never fails. The list is inherited as a whole.
    pub failures: Option<Vec<Failures>>,
    /// How many MUs a Station or Buffer holds from Init. 0 by default, and at most its capacity.
    pub starting_mus: Option<u64>,
    /// How many MUs a Station or Buffer holds. A Station's is a whole number from 1, and 1 by
    /// default. A Buffer's is a whole number from 1, or unlimited, which is the default.
    pub capacity: Option<Capacity>,
    /// When a Station with capacity begins work: on each MU's entry, the default, or once full.
    pub start: Option<StartMode>,
    /// An MU class's carrier capacity (ADR 0036), written as its `capacity`: x by y places in a
    /// layer, z layers. None by default: its MUs carry nothing.
    pub carrier: Option<CarrierCapacity>,
    /// How many MUs a Source makes before it stops for good (ADR 0036). None by default: no limit.
    pub limit: Option<u64>,
    /// The attributes of the user's own a class declares, of objects or of MUs, each with its type
    /// and starting value (ADR 0044), in the order written. None by default. They add up along the
    /// classes. Resolved, every one the class or instance has, `default` being the value it is given
    /// there.
    pub own_attributes: Option<Vec<OwnAttribute>>,
    /// Values for attributes of the user's own declared by the class or one above it, by name in the
    /// order written, beside the built-in attributes. Whether there is such an attribute is checked
    /// once every class is there, so a name no attribute has is kept here too, and is a problem.
    pub own_values: Vec<(String, OwnValue)>,
    /// An Assembly station's main MU, by entrance or class (ADR 0036).
    pub main: Option<Choose>,
    /// An Assembly station's part entries, in order (ADR 0036). Inherited as a whole.
    pub parts: Option<Vec<PartLine>>,
    /// When an Assembly station starts work, written as its `start`: once every part is in, the
    /// default, or on each part as it comes.
    pub join_start: Option<crabsim::Start>,
    /// What an Assembly station working once every part is in takes as its time, written as its
    /// `time`: its own process time, the default, or that and each part entry's.
    pub parts_time: Option<crabsim::PartsTime>,
    /// A Disassembly station's unload entries, in order (ADR 0036). Inherited as a whole.
    pub unload: Option<Vec<UnloadLine>>,
    /// How long a Station takes to load each MU it takes in, before working on it (ADR 0034). 0 by
    /// default. Only for a Station of capacity 1.
    pub load_time: Option<SimTime>,
    /// How long a Station takes to unload each finished MU once a successor takes it, that
    /// successor receiving it meanwhile (ADR 0034). 0 by default. Only for a Station of capacity 1.
    pub unload_time: Option<SimTime>,
    /// An Indexing table's places, from place 1, each with its own process time (ADR 0034). Four
    /// places of 0 s by default.
    pub places: Option<Vec<TablePlace>>,
    /// The place an Indexing table loads MUs at, counted from 1. 1 by default.
    pub load_place: Option<u16>,
    /// The place an Indexing table unloads MUs at, counted from 1, which may be its load place.
    /// The last by default.
    pub unload_place: Option<u16>,
    /// How long an Indexing table takes to move its places on. 2 s by default.
    pub index_time: Option<SimTime>,
    /// How long each MU stays in a Buffer before it may leave, counted from its entry. 0 by
    /// default.
    pub dwelling_time: Option<SimTime>,
    /// Which of the MUs that may leave a Buffer it passes on next. First in, first out by default.
    pub exit_strategy: Option<ExitStrategy>,
    /// How many MUs each bar of a Buffer's fill histogram covers, from 1. Automatic by default:
    /// one each, doubling whenever more MUs come than the 64 bars reach.
    pub histogram_bar_width: Option<u64>,
    /// Whether an interruption of a Buffer freezes the dwelling time of the MUs dwelling in it.
    /// No by default: their dwelling time runs on.
    pub stop_freezes_dwelling: Option<bool>,
    /// The object's size and rotation. Visual only. A default size by type.
    pub dimensions: Option<Dimensions>,
    /// Free text saying what the object is. Visual only.
    pub description: Option<String>,
    /// The model's own note on what each state means for this object, such as Blocked meaning
    /// "waits for the conveyor". Inherited as a whole. Visual only.
    pub state_notes: Option<StateNotes>,
    /// How a Source or Station picks the successor for its MU (ADR 0016). Round robin by default.
    /// Inherited as a whole.
    pub distribution: Option<DistributionStrategy>,
    /// The MU class whose MUs a Source makes (ADR 0021). The built-in MU by default.
    pub mu_class: Option<String>,
    /// A Source's own values for the MUs it makes, changing its MU class's. None by default.
    /// Inherited as a whole.
    pub mu_values: Option<MuValues>,
    /// The order list a Source works off (ADR 0044): the name of an instance of `Order list`, whose
    /// rows say which MU classes it makes, how many and from when, in place of its `mu_class` and
    /// `limit`. None by default. The nearer of it and `mu_class` counts, along the classes.
    pub orders: Option<String>,
    /// Whether a Source begins its order list again after the last order. False by default.
    pub repeat_orders: Option<bool>,
    /// An MU class's footprint length along the way it travels, in metres. 0.6 by default.
    pub length: Option<f64>,
    /// An MU class's footprint width across the way it travels, in metres. 0.4 by default.
    pub width: Option<f64>,
    /// Where an MU class's booking point is, as a share of its length from its front: 0 at the
    /// front, 1 at the rear (ADR 0023). 0.5 by default, its centre.
    pub booking_point: Option<f64>,
    /// A conveyor's path, as segments from its start (ADR 0024). One straight of 5 m by default.
    pub path: Option<Vec<Segment>>,
    /// A conveyor's speed, in metres per second. 0.5 by default.
    pub speed: Option<f64>,
    /// The least space between two MUs on a conveyor, in metres. 0 by default.
    pub gap: Option<f64>,
    /// Whether a conveyor's MUs close up behind a stopped one while the rest move on (the
    /// default), or every MU stops as a whole when the first can't leave.
    pub accumulating: Option<bool>,
    /// Which way a conveyor's MUs travel along its path: forward, from its first segment to its
    /// last, the default, or backward.
    pub direction: Option<Direction>,
    /// The tightest bend a conveyor's path may have, as a radius in metres. None by default: only
    /// half its width, inside which its inner edge would fold.
    pub min_radius: Option<f64>,
    /// The steepest a conveyor's path may climb or fall, in degrees. 30 by default.
    pub max_incline: Option<f64>,
    /// The steps an MU class's MUs follow, each a destination with an optional process time
    /// (ADR 0026). None by default: no destination. Inherited as a whole.
    pub work_plan: Option<Vec<WorkStep>>,
    /// Where a Station sends every MU it works on before the MU carries on with its plan, such as
    /// Rework: an instance's or a class's name (ADR 0026). None by default.
    pub detour: Option<String>,
    /// How long an MU turning at a cross conveyor stands at its centre. 2 s by default.
    pub switch_time: Option<SimTime>,
    /// How long a cross conveyor takes no MU after one that turned has left. 0 by default.
    pub release_time: Option<SimTime>,
    /// A cross conveyor's exit sides that turn an MU that would leave by them crosswise, so it
    /// leaves lengthwise (ADR 0034). None by default. Inherited as a whole.
    pub turns: Option<Vec<Side>>,
    /// How long a cross conveyor takes to turn an MU, after any switch. 2 s by default.
    pub turn_time: Option<SimTime>,
    /// A cross conveyor's exit sides and the destinations each takes. An MU whose next destination
    /// one of them stands for turns there, unless the side straight across takes it too; any other
    /// goes straight through. None by default. Inherited as a whole.
    pub exits: Option<Exits>,
    /// User code run as an MU comes in (ADR 0029). None by default. Inherited as a whole.
    pub on_entry: Option<CodeHook>,
    /// User code run as an MU leaves, after it has moved on. None by default, and a Drain has
    /// none. Inherited as a whole.
    pub on_exit: Option<CodeHook>,
    /// An object's or MU class's observer: a table from each attribute it observes to the
    /// function called at every change of it (ADR 0038 amended). None by default. Rows add up
    /// along the classes (`observe`); resolved, only the rows that call.
    pub on_change: Option<ChangeHook>,
    /// A Table's columns (ADR 0044), in order: none by default. Inherited as a whole.
    pub columns: Option<std::sync::Arc<[TableColumn]>>,
    /// A List's type of values. `Float` by default.
    pub value_type: Option<Type>,
    /// A Table's row index: the heading of the column whose entries find a row, or `none` for rows
    /// found by number only. The first column by default.
    pub row_index: Option<String>,
    /// A Table's rows, or a List's values. None by default. Inherited as a whole.
    pub rows: Option<std::sync::Arc<[Option<OwnValue>]>>,
    /// The CSV file that belongs to a Table's or List's rows, a `.csv` in the models folder or by its
    /// full path, noted when that file's rows replace the table's. None by default. Only a note:
    /// crabsim reads and writes a file when someone asks for it, never by this. Code that names no
    /// file means this one. Inherited with the rows: something with rows of its own has none from its
    /// classes.
    pub csv_file: Option<String>,
    /// Where the CSV files go that code writes from a Table or List (ADR 0047). `per_run` by default.
    pub csv_writes: Option<CsvWrites>,
    /// Whether Reset gives a Table or List the rows it has here back, or what code made of them
    /// stays. True by default.
    pub reset_to_default: Option<bool>,
    /// The most rows code may fill a Table or List to. 100,000 by default.
    pub row_limit: Option<u64>,
}

/// One step of a work plan: where the MU goes, an instance or a class standing for any of its
/// instances (ADR 0025), and how long a Station there works on it. Without a time, the Station's
/// own.
/// One of an Indexing table's places (ADR 0034): how long an MU on it is worked on there, 0 for a
/// place that only carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TablePlace {
    pub process_time: SimTime,
}

/// An Indexing table's dwell time, its longest place time, and its cycle, the dwell time and its
/// index time, as manufacturers size them (ADR 0034), from its resolved attributes.
pub fn table_cycle(attributes: &Attributes) -> (SimTime, SimTime) {
    let places = attributes.places.as_deref().unwrap_or(&DEFAULT_PLACES);
    let dwell = places.iter().map(|place| place.process_time).max().unwrap_or(SimTime::ZERO);
    (dwell, dwell + attributes.index_time.unwrap_or(SimTime::from_secs(2)))
}

/// An Indexing table's places when its file gives none: four that only carry.
pub const DEFAULT_PLACES: [TablePlace; 4] = [TablePlace { process_time: SimTime::ZERO }; 4];

/// An MU class's carrier capacity (ADR 0036): x by y places in a layer and z layers, x·y·z MUs.
/// The three only arrange the places for drawing: no size is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarrierCapacity {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl CarrierCapacity {
    /// How many MUs it carries: x·y·z, saturating.
    pub fn places(&self) -> u32 {
        self.x.saturating_mul(self.y).saturating_mul(self.z)
    }
}

pub use crabsim::Type;

/// A value of an attribute of the user's own, an object's or an MU's, as a file writes it (ADR 0044).
#[derive(Debug, Clone, PartialEq)]
pub enum OwnValue {
    /// An int or a float, or a length, speed or angle in metres, metres a second or degrees.
    Number(f64),
    /// A share, 1 being the whole, written `97%`.
    Share(f64),
    Bool(bool),
    Time(SimTime),
    /// A text, an enum's word, or an object or a class by its name, none being no text.
    Text(String),
    /// A list's values, or a table's rows, each a list of its cells, `None` for an empty one. Shared,
    /// since a table may be long and what an object has is worked out often.
    List(std::sync::Arc<[Option<OwnValue>]>),
}

impl OwnValue {
    /// Its type's default: 0, false, 0 s, no text or no object. An enum's is its first word, which
    /// [`Model::default_of`] knows.
    pub fn default_of(kind: &Type) -> OwnValue {
        match kind {
            Type::Int | Type::Float | Type::Length | Type::Speed | Type::Angle => OwnValue::Number(0.0),
            Type::Share => OwnValue::Share(0.0),
            Type::Bool => OwnValue::Bool(false),
            Type::Time => OwnValue::Time(SimTime::ZERO),
            Type::String | Type::Object(_) => OwnValue::Text(String::new()),
            Type::Table | Type::List(_) => OwnValue::List([].into()),
            other => unreachable!("no attribute of the user's own is of type {other}: `types::own_attribute_type` reads none"),
        }
    }

    /// Whether it is a value of this type: an int a whole number. Any text is one of an enum or an
    /// object here: [`Model::own_value_problem`] and [`Model::object_problem`] know which there are.
    pub fn fits(&self, kind: &Type) -> bool {
        match (self, kind) {
            (OwnValue::Number(value), Type::Int) => value.fract() == 0.0 && value.is_finite(),
            (OwnValue::Number(value), Type::Float | Type::Length | Type::Speed | Type::Angle) | (OwnValue::Share(value), Type::Share) => value.is_finite(),
            (OwnValue::Bool(_), Type::Bool) | (OwnValue::Time(_), Type::Time) | (OwnValue::Text(_), Type::String | Type::Enum(_) | Type::Object(_) | Type::Class(_)) => true,
            (OwnValue::List(values), Type::List(of)) => values.iter().flatten().all(|value| value.fits(of)),
            // Its cells' types are its columns': [`Model::rows_problems`] holds them against those.
            (OwnValue::List(rows), Type::Table) => rows.iter().all(|row| matches!(row, Some(OwnValue::List(_)))),
            _ => false,
        }
    }

    /// As a line writes it: a number, true or false, a time, a text as it is.
    pub fn written(&self) -> String {
        match self {
            OwnValue::Number(value) => value.to_string(),
            OwnValue::Share(value) => types::share_written(*value),
            OwnValue::Bool(value) => value.to_string(),
            OwnValue::Time(time) => crabsim::time::format_time(*time),
            OwnValue::Text(text) => text.clone(),
            OwnValue::List(_) => write::own_value(self).to_string(),
        }
    }
}

/// A value read from a file as a value of `kind`, if it is one: a time written as a text or a
/// number of seconds, a share as `97%` or a part of 1, a length, speed or angle with its unit or
/// none, an int a whole number.
pub fn coerce(value: &OwnValue, kind: &Type) -> Option<OwnValue> {
    let value = match (value, kind) {
        (OwnValue::Text(text), Type::Time) => OwnValue::Time(crabsim::time::parse_time(text)?),
        (OwnValue::Number(seconds), Type::Time) if *seconds >= 0.0 && seconds.is_finite() => OwnValue::Time(SimTime::from_millis((seconds * 1000.0).round() as u64)),
        (OwnValue::Number(share), Type::Share) => OwnValue::Share(*share),
        (OwnValue::Text(text), Type::Share) => OwnValue::Share(types::number_in(kind, text)?),
        (OwnValue::Text(text), Type::Length | Type::Speed | Type::Angle) => OwnValue::Number(types::number_in(kind, text)?),
        (OwnValue::List(values), Type::List(of)) if !value.fits(kind) => {
            OwnValue::List(values.iter().map(|value| value.as_ref().map(|value| coerce(value, of)).map_or(Some(None), |value| value.map(Some))).collect::<Option<_>>()?)
        }
        (value, _) => value.clone(),
    };
    value.fits(kind).then_some(value)
}

/// An attribute of the user's own as a class declares it (ADR 0044): its name, type and starting
/// value, its type's own when the file gives none.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnAttribute {
    pub name: String,
    pub kind: Type,
    pub default: Option<OwnValue>,
    /// What else a `Table` or `List` declares: its columns, row index, and how Reset and code treat
    /// its rows. `None` for any other type.
    pub table: Option<std::sync::Arc<OwnTable>>,
}

/// An attribute of the user's own as an instance or class has it: declared by a class in its
/// chain, and its value there.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnResolved {
    pub name: String,
    pub kind: Type,
    pub value: OwnValue,
    /// As its declaration has it.
    pub table: Option<std::sync::Arc<OwnTable>>,
    /// The class declaring it, the nearest when several do.
    pub declared_by: String,
    /// Where its value comes from: the instance, the nearest class giving it one, or, built in, its
    /// type's own, when the declaration gives none.
    pub origin: Origin,
}

/// What a Source gives an MU attribute of each MU it makes (ADR 0036).
#[derive(Debug, Clone, PartialEq)]
pub enum SourceMuValue {
    /// The same value for every MU.
    Value(OwnValue),
    /// 1, 2, 3 and on, counted by the Source from the run's start: `{"from": "sequence"}`.
    Sequence,
}

/// What an Assembly station's main MU or part entry takes (ADR 0036): the MUs coming in by an
/// entrance, counted from 1, or those of an MU class and the classes derived from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choose {
    Entrance(u32),
    Class(String),
}

/// How many parts an Assembly station's part entry takes (ADR 0036): a number, or the main MU's
/// value of an int attribute, `mu.<attribute>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartsCount {
    Fixed(u32),
    Attribute(String),
}

/// One of an Assembly station's part entries (ADR 0036).
#[derive(Debug, Clone, PartialEq)]
pub struct PartLine {
    pub choose: Choose,
    pub count: PartsCount,
    /// Each part's own time, worked as it comes in or added to the station's. None by default.
    pub process_time: Option<SimTime>,
    /// An attribute whose value each part must share with the main MU, written `match`.
    pub matching: Option<String>,
}

/// What a Disassembly station's unload entry takes off, at any depth of the load (ADR 0036): the
/// MUs of an MU class and those derived from it, or those whose attribute has a value.
#[derive(Debug, Clone, PartialEq)]
pub enum UnloadChoose {
    Class(String),
    Where { attribute: String, equals: OwnValue },
}

/// One of a Disassembly station's unload entries (ADR 0036): what it takes off, how many, and
/// the exit they leave by, counted from 1.
#[derive(Debug, Clone, PartialEq)]
pub struct UnloadLine {
    pub choose: UnloadChoose,
    pub count: crabsim::UnloadCount,
    pub exit: u32,
}

/// An Assembly station's start mode's name in a file, written as its `start`.
pub fn join_start_name(start: crabsim::Start) -> &'static str {
    match start {
        crabsim::Start::AllParts => "all_parts",
        crabsim::Start::EachPart => "each_part",
    }
}

/// An Assembly station's parts time's name in a file, written as its `time`.
pub fn parts_time_name(time: crabsim::PartsTime) -> &'static str {
    match time {
        crabsim::PartsTime::Station => "station",
        crabsim::PartsTime::Sum => "sum",
    }
}

/// An unload entry's count as a file writes it: `1`, `"up to 3"` or `"all"`.
pub fn unload_count_written(count: crabsim::UnloadCount) -> String {
    match count {
        crabsim::UnloadCount::UpTo(1) => "1".into(),
        crabsim::UnloadCount::UpTo(n) => format!("up to {n}"),
        crabsim::UnloadCount::All => "all".into(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkStep {
    pub at: String,
    pub process_time: Option<SimTime>,
}

impl WorkStep {
    pub fn new(at: impl Into<String>, process_time: Option<SimTime>) -> WorkStep {
        WorkStep { at: at.into(), process_time }
    }
}

/// A Source's own values for the MUs it makes: any of an MU class's values, each changing its
/// MU class's when set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MuValues {
    pub length: Option<f64>,
    pub width: Option<f64>,
    pub booking_point: Option<f64>,
    pub work_plan: Option<Vec<WorkStep>>,
    /// Values of the MU class's own attributes, by name, in the order written (ADR 0036).
    pub attributes: Vec<(String, SourceMuValue)>,
}

/// What MUs with these resolved MU class values are made like, as the engine holds it.
pub fn mu_kind(attributes: &Attributes) -> crabsim::MuKind {
    let built_in = crabsim::MuKind::default();
    crabsim::MuKind {
        length: attributes.length.unwrap_or(built_in.length),
        width: attributes.width.unwrap_or(built_in.width),
        booking_point: attributes.booking_point.unwrap_or(built_in.booking_point),
    }
}

/// How an object picks the successor that receives its MU (ADR 0016).
#[derive(Debug, Clone, PartialEq)]
pub enum DistributionStrategy {
    /// Each successor in turn.
    RoundRobin,
    /// The best-ranked successor that can take the MU, those ranking equal taking turns.
    Weighted(WeightedStrategy),
    /// Only the successors from which the MU's next destination can be reached (ADR 0025), and
    /// among them this strategy, round robin or weighted, never by destination again.
    ByDestination(Box<DistributionStrategy>),
    /// User code chooses (ADR 0029): one successor, hold, or its `default` strategy.
    Code(Box<CodeDistribution>),
    /// When/then lines choose (ADR 0030), read in order, or its `default` strategy.
    Rules(Box<rules::RuleDistribution>),
}

impl DistributionStrategy {
    /// The weighted strategy that ranks the successors, alone, after by destination, or as code's
    /// default.
    pub fn weighted(&self) -> Option<&WeightedStrategy> {
        match self {
            DistributionStrategy::RoundRobin => None,
            DistributionStrategy::Weighted(weighted) => Some(weighted),
            DistributionStrategy::ByDestination(then) => then.weighted(),
            DistributionStrategy::Code(code) => code.default.weighted(),
            DistributionStrategy::Rules(rules) => rules.default.weighted(),
        }
    }

    /// The built-in strategy that chooses: this one, or code's default.
    pub fn built_in(&self) -> &DistributionStrategy {
        match self {
            DistributionStrategy::Code(code) => &code.default,
            DistributionStrategy::Rules(rules) => &rules.default,
            other => other,
        }
    }
}

/// A call of user code a hook makes: a module's function and its parameter values, checked
/// against what the function declares when the model is built with its code.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeCall {
    /// `<module>.<function>`, the module being `code/<module>.wasm` in the models folder.
    pub function: String,
    /// Each parameter's value by name, as the file gives it.
    pub with: serde_json::Map<String, serde_json::Value>,
}

/// A hook on entry or on exit: the code it runs and where along the MU (ADR 0029).
#[derive(Debug, Clone, PartialEq)]
pub struct CodeHook {
    pub code: CodeCall,
    /// The trigger points it runs at, each once, front first. The booking point by default.
    pub at: Vec<crabsim::TriggerPoint>,
}

/// A distribution user code chooses.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeDistribution {
    pub code: CodeCall,
    /// The strategy that chooses when the code answers default. Round robin by default.
    pub default: DistributionStrategy,
    /// The trigger point on entry at which the code is asked, rather than when the MU wants to
    /// leave: the moment moved, at the user's own risk. Not for a cross conveyor.
    pub asked_on_entry: Option<crabsim::TriggerPoint>,
}

/// The model's hooks around crabsim's own Init and Reset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelHooks {
    pub before_init: Option<CodeCall>,
    pub after_init: Option<CodeCall>,
    /// May only read and log.
    pub before_reset: Option<CodeCall>,
    pub after_reset: Option<CodeCall>,
}

impl ModelHooks {
    /// Each moment's name in a file, with its hook.
    pub fn each(&self) -> [(&'static str, crabsim::Lifecycle, Option<&CodeCall>); 4] {
        use crabsim::Lifecycle;
        [
            ("before_init", Lifecycle::BeforeInit, self.before_init.as_ref()),
            ("after_init", Lifecycle::AfterInit, self.after_init.as_ref()),
            ("before_reset", Lifecycle::BeforeReset, self.before_reset.as_ref()),
            ("after_reset", Lifecycle::AfterReset, self.after_reset.as_ref()),
        ]
    }

    pub fn is_empty(&self) -> bool {
        *self == ModelHooks::default()
    }
}

/// Whether `text` names a function as `<module>.<function>`, each a name of letters, digits,
/// `_` and `-` for the module, which may be a library's kept version, `conveyors@3`.
pub fn is_function_name(text: &str) -> bool {
    let Some((module, function)) = text.split_once('.') else { return false };
    // A kept version's module (ADR 0040): `conveyors@3`.
    let module = match module.split_once(VERSION_MARK) {
        Some((library, version)) if is_library_name(library) && !version.is_empty() && version.chars().all(|c| c.is_ascii_digit()) => library,
        Some(_) => return false,
        None => module,
    };
    !module.is_empty()
        && !function.is_empty()
        && module.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && function.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `text` names a library: lowercase letters, digits and `_`, starting with a letter,
/// as a module of a model's own code is named, which it is published from.
pub fn is_library_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase()) && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && text.len() <= 64
}

impl Model {
    /// The version the model names of a library, if it names it.
    pub fn library_version(&self, library: &str) -> Option<u32> {
        self.libraries.iter().find(|(name, _)| name == library).map(|(_, version)| *version)
    }
}

/// A trigger point's name in a file.
pub fn trigger_point_name(point: crabsim::TriggerPoint) -> &'static str {
    match point {
        crabsim::TriggerPoint::Front => "front",
        crabsim::TriggerPoint::BookingPoint => "booking_point",
        crabsim::TriggerPoint::Rear => "rear",
    }
}

/// A trigger point from its name in a file.
pub fn trigger_point_from_name(name: &str) -> Option<crabsim::TriggerPoint> {
    crabsim::TriggerPoint::ALL.into_iter().find(|&point| trigger_point_name(point) == name)
}

/// How a weighted object ranks its successors.
#[derive(Debug, Clone, PartialEq)]
pub struct WeightedStrategy {
    /// One of `WEIGHABLE`, resolved through inheritance on each object weighed.
    pub by: Attribute,
    pub order: crabsim::distribution::Order,
    pub rank: crabsim::distribution::Rank,
    /// The Drains a route may end in, by name. `None` counts every Drain. A name that isn't a
    /// Drain in the model is ignored, and `validate_model` warns about it.
    pub drains: Option<Vec<String>>,
}

/// A distribution strategy as a model file writes it.
pub fn write_distribution(strategy: &DistributionStrategy) -> serde_json::Value {
    write::distribution(strategy)
}

/// The attributes an object can be weighed by: numbers and times.
pub const WEIGHABLE: [Attribute; 4] = [Attribute::ProcessTime, Attribute::Interval, Attribute::StartingMus, Attribute::Capacity];

impl Attributes {
    /// The attributes set here, as a file writes them, such as `{"process_time": "00:00:45"}`.
    pub fn to_json(&self) -> serde_json::Value {
        write::attributes(self)
    }

    /// Whether nothing is set here.
    pub fn is_empty(&self) -> bool {
        *self == Attributes::default()
    }

    /// Whether this attribute is set here.
    pub fn is_set(&self, attribute: Attribute) -> bool {
        match attribute {
            Attribute::Interval => self.interval.is_some(),
            Attribute::ProcessTime => self.process_time.is_some(),
            Attribute::Failures => self.failures.is_some(),
            Attribute::StartingMus => self.starting_mus.is_some(),
            Attribute::Capacity => self.capacity.is_some() || self.carrier.is_some(),
            Attribute::Start => self.start.is_some() || self.join_start.is_some(),
            Attribute::Limit => self.limit.is_some(),
            Attribute::Orders => self.orders.is_some(),
            Attribute::RepeatOrders => self.repeat_orders.is_some(),
            Attribute::OwnAttributes => self.own_attributes.is_some(),
            Attribute::Main => self.main.is_some(),
            Attribute::Parts => self.parts.is_some(),
            Attribute::PartsTime => self.parts_time.is_some(),
            Attribute::Unload => self.unload.is_some(),
            Attribute::LoadTime => self.load_time.is_some(),
            Attribute::UnloadTime => self.unload_time.is_some(),
            Attribute::Places => self.places.is_some(),
            Attribute::LoadPlace => self.load_place.is_some(),
            Attribute::UnloadPlace => self.unload_place.is_some(),
            Attribute::IndexTime => self.index_time.is_some(),
            Attribute::DwellingTime => self.dwelling_time.is_some(),
            Attribute::ExitStrategy => self.exit_strategy.is_some(),
            Attribute::HistogramBarWidth => self.histogram_bar_width.is_some(),
            Attribute::StopFreezesDwelling => self.stop_freezes_dwelling.is_some(),
            Attribute::Dimensions => self.dimensions.is_some(),
            Attribute::Description => self.description.is_some(),
            Attribute::StateNotes => self.state_notes.is_some(),
            Attribute::Distribution => self.distribution.is_some(),
            Attribute::MuClass => self.mu_class.is_some(),
            Attribute::MuValues => self.mu_values.is_some(),
            Attribute::Length => self.length.is_some(),
            Attribute::Width => self.width.is_some(),
            Attribute::BookingPoint => self.booking_point.is_some(),
            Attribute::Path => self.path.is_some(),
            Attribute::Speed => self.speed.is_some(),
            Attribute::Gap => self.gap.is_some(),
            Attribute::Accumulating => self.accumulating.is_some(),
            Attribute::Direction => self.direction.is_some(),
            Attribute::MinRadius => self.min_radius.is_some(),
            Attribute::MaxIncline => self.max_incline.is_some(),
            Attribute::WorkPlan => self.work_plan.is_some(),
            Attribute::Detour => self.detour.is_some(),
            Attribute::SwitchTime => self.switch_time.is_some(),
            Attribute::ReleaseTime => self.release_time.is_some(),
            Attribute::Turns => self.turns.is_some(),
            Attribute::TurnTime => self.turn_time.is_some(),
            Attribute::Exits => self.exits.is_some(),
            Attribute::OnEntry => self.on_entry.is_some(),
            Attribute::OnExit => self.on_exit.is_some(),
            Attribute::OnChange => self.on_change.is_some(),
            Attribute::Columns => self.columns.is_some(),
            Attribute::ValueType => self.value_type.is_some(),
            Attribute::RowIndex => self.row_index.is_some(),
            Attribute::Rows => self.rows.is_some(),
            Attribute::CsvFile => self.csv_file.is_some(),
            Attribute::CsvWrites => self.csv_writes.is_some(),
            Attribute::ResetToDefault => self.reset_to_default.is_some(),
            Attribute::RowLimit => self.row_limit.is_some(),
        }
    }

    /// Takes this attribute's value from `from`.
    fn take(&mut self, attribute: Attribute, from: &Attributes) {
        match attribute {
            Attribute::Interval => self.interval = from.interval,
            Attribute::ProcessTime => {
                self.process_time = from.process_time;
                self.process_time_rules = from.process_time_rules.clone();
                self.process_time_code = from.process_time_code.clone();
            }
            Attribute::Failures => self.failures = from.failures.clone(),
            Attribute::StartingMus => self.starting_mus = from.starting_mus,
            Attribute::Capacity => {
                self.capacity = from.capacity;
                self.carrier = from.carrier;
            }
            Attribute::Start => {
                self.start = from.start;
                self.join_start = from.join_start;
            }
            Attribute::Limit => self.limit = from.limit,
            Attribute::Orders => self.orders = from.orders.clone(),
            Attribute::RepeatOrders => self.repeat_orders = from.repeat_orders,
            Attribute::OwnAttributes => self.own_attributes = from.own_attributes.clone(),
            Attribute::Main => self.main = from.main.clone(),
            Attribute::Parts => self.parts = from.parts.clone(),
            Attribute::PartsTime => self.parts_time = from.parts_time,
            Attribute::Unload => self.unload = from.unload.clone(),
            Attribute::LoadTime => self.load_time = from.load_time,
            Attribute::UnloadTime => self.unload_time = from.unload_time,
            Attribute::Places => self.places = from.places.clone(),
            Attribute::LoadPlace => self.load_place = from.load_place,
            Attribute::UnloadPlace => self.unload_place = from.unload_place,
            Attribute::IndexTime => self.index_time = from.index_time,
            Attribute::DwellingTime => self.dwelling_time = from.dwelling_time,
            Attribute::ExitStrategy => self.exit_strategy = from.exit_strategy,
            Attribute::HistogramBarWidth => self.histogram_bar_width = from.histogram_bar_width,
            Attribute::StopFreezesDwelling => self.stop_freezes_dwelling = from.stop_freezes_dwelling,
            Attribute::Dimensions => self.dimensions = from.dimensions,
            Attribute::Description => self.description = from.description.clone(),
            Attribute::StateNotes => self.state_notes = from.state_notes.clone(),
            Attribute::Distribution => self.distribution = from.distribution.clone(),
            Attribute::MuClass => self.mu_class = from.mu_class.clone(),
            Attribute::MuValues => self.mu_values = from.mu_values.clone(),
            Attribute::Length => self.length = from.length,
            Attribute::Width => self.width = from.width,
            Attribute::BookingPoint => self.booking_point = from.booking_point,
            Attribute::Path => self.path = from.path.clone(),
            Attribute::Speed => self.speed = from.speed,
            Attribute::Gap => self.gap = from.gap,
            Attribute::Accumulating => self.accumulating = from.accumulating,
            Attribute::Direction => self.direction = from.direction,
            Attribute::MinRadius => self.min_radius = from.min_radius,
            Attribute::MaxIncline => self.max_incline = from.max_incline,
            Attribute::WorkPlan => self.work_plan = from.work_plan.clone(),
            Attribute::Detour => self.detour = from.detour.clone(),
            Attribute::SwitchTime => self.switch_time = from.switch_time,
            Attribute::ReleaseTime => self.release_time = from.release_time,
            Attribute::Turns => self.turns = from.turns.clone(),
            Attribute::TurnTime => self.turn_time = from.turn_time,
            Attribute::Exits => self.exits = from.exits.clone(),
            Attribute::OnEntry => self.on_entry = from.on_entry.clone(),
            Attribute::OnExit => self.on_exit = from.on_exit.clone(),
            Attribute::OnChange => self.on_change = from.on_change.clone(),
            Attribute::Columns => self.columns = from.columns.clone(),
            Attribute::ValueType => self.value_type = from.value_type.clone(),
            Attribute::RowIndex => self.row_index = from.row_index.clone(),
            Attribute::Rows => self.rows = from.rows.clone(),
            Attribute::CsvFile => self.csv_file = from.csv_file.clone(),
            Attribute::CsvWrites => self.csv_writes = from.csv_writes,
            Attribute::ResetToDefault => self.reset_to_default = from.reset_to_default,
            Attribute::RowLimit => self.row_limit = from.row_limit,
        }
    }
}

/// Every attribute, by name as a file writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Attribute {
    Interval,
    ProcessTime,
    Failures,
    StartingMus,
    Capacity,
    Start,
    Limit,
    Orders,
    RepeatOrders,
    OwnAttributes,
    Main,
    Parts,
    PartsTime,
    Unload,
    LoadTime,
    UnloadTime,
    Places,
    LoadPlace,
    UnloadPlace,
    IndexTime,
    DwellingTime,
    ExitStrategy,
    HistogramBarWidth,
    StopFreezesDwelling,
    Dimensions,
    Description,
    StateNotes,
    Distribution,
    MuClass,
    MuValues,
    Length,
    Width,
    BookingPoint,
    Path,
    Speed,
    Gap,
    Accumulating,
    Direction,
    MinRadius,
    MaxIncline,
    WorkPlan,
    Detour,
    SwitchTime,
    ReleaseTime,
    Turns,
    TurnTime,
    Exits,
    OnEntry,
    OnExit,
    OnChange,
    Columns,
    ValueType,
    RowIndex,
    Rows,
    CsvFile,
    CsvWrites,
    ResetToDefault,
    RowLimit,
}

impl Attribute {
    pub const ALL: [Attribute; 58] = [
        Attribute::Interval,
        Attribute::ProcessTime,
        Attribute::Failures,
        Attribute::StartingMus,
        Attribute::Capacity,
        Attribute::Start,
        Attribute::Limit,
        Attribute::Orders,
        Attribute::RepeatOrders,
        Attribute::OwnAttributes,
        Attribute::Main,
        Attribute::Parts,
        Attribute::PartsTime,
        Attribute::Unload,
        Attribute::LoadTime,
        Attribute::UnloadTime,
        Attribute::Places,
        Attribute::LoadPlace,
        Attribute::UnloadPlace,
        Attribute::IndexTime,
        Attribute::DwellingTime,
        Attribute::ExitStrategy,
        Attribute::HistogramBarWidth,
        Attribute::StopFreezesDwelling,
        Attribute::Dimensions,
        Attribute::Description,
        Attribute::StateNotes,
        Attribute::Distribution,
        Attribute::MuClass,
        Attribute::MuValues,
        Attribute::Length,
        Attribute::Width,
        Attribute::BookingPoint,
        Attribute::Path,
        Attribute::Speed,
        Attribute::Gap,
        Attribute::Accumulating,
        Attribute::Direction,
        Attribute::MinRadius,
        Attribute::MaxIncline,
        Attribute::WorkPlan,
        Attribute::Detour,
        Attribute::SwitchTime,
        Attribute::ReleaseTime,
        Attribute::Turns,
        Attribute::TurnTime,
        Attribute::Exits,
        Attribute::OnEntry,
        Attribute::OnExit,
        Attribute::OnChange,
        Attribute::Columns,
        Attribute::ValueType,
        Attribute::RowIndex,
        Attribute::Rows,
        Attribute::CsvFile,
        Attribute::CsvWrites,
        Attribute::ResetToDefault,
        Attribute::RowLimit,
    ];

    /// Its name in a file.
    pub fn name(self) -> &'static str {
        match self {
            Attribute::Interval => "interval",
            Attribute::ProcessTime => "process_time",
            Attribute::Failures => "failures",
            Attribute::StartingMus => "starting_mus",
            Attribute::Capacity => "capacity",
            Attribute::Start => "start",
            Attribute::Limit => "limit",
            Attribute::Orders => "orders",
            Attribute::RepeatOrders => "repeat_orders",
            Attribute::OwnAttributes => "own_attributes",
            Attribute::Main => "main",
            Attribute::Parts => "parts",
            Attribute::PartsTime => "parts_time",
            Attribute::Unload => "unload",
            Attribute::LoadTime => "load_time",
            Attribute::UnloadTime => "unload_time",
            Attribute::Places => "places",
            Attribute::LoadPlace => "load_place",
            Attribute::UnloadPlace => "unload_place",
            Attribute::IndexTime => "index_time",
            Attribute::DwellingTime => "dwelling_time",
            Attribute::ExitStrategy => "exit_strategy",
            Attribute::HistogramBarWidth => "histogram_bar_width",
            Attribute::StopFreezesDwelling => "stop_freezes_dwelling",
            Attribute::Dimensions => "dimensions",
            Attribute::Description => "description",
            Attribute::StateNotes => "state_notes",
            Attribute::Distribution => "distribution",
            Attribute::MuClass => "mu_class",
            Attribute::MuValues => "mu_values",
            Attribute::Length => "length",
            Attribute::Width => "width",
            Attribute::BookingPoint => "booking_point",
            Attribute::Path => "path",
            Attribute::Speed => "speed",
            Attribute::Gap => "gap",
            Attribute::Accumulating => "accumulating",
            Attribute::Direction => "direction",
            Attribute::MinRadius => "min_radius",
            Attribute::MaxIncline => "max_incline",
            Attribute::WorkPlan => "work_plan",
            Attribute::Detour => "detour",
            Attribute::SwitchTime => "switch_time",
            Attribute::ReleaseTime => "release_time",
            Attribute::Turns => "turns",
            Attribute::TurnTime => "turn_time",
            Attribute::Exits => "exits",
            Attribute::OnEntry => "on_entry",
            Attribute::OnExit => "on_exit",
            Attribute::OnChange => "on_change",
            Attribute::Columns => "columns",
            Attribute::ValueType => "value_type",
            Attribute::RowIndex => "row_index",
            Attribute::Rows => "rows",
            Attribute::CsvFile => "csv_file",
            Attribute::CsvWrites => "csv_writes",
            Attribute::ResetToDefault => "reset_to_default",
            Attribute::RowLimit => "row_limit",
        }
    }

    /// Whether instances of this built-in class have it.
    pub fn applies_to(self, built_in: &str) -> bool {
        let built_in = if built_in == ORDER_LIST { "Table" } else { built_in };
        matches!(
            (built_in, self),
            (
                BUILT_IN_MU_CLASS,
                Attribute::Length | Attribute::Width | Attribute::BookingPoint | Attribute::Description | Attribute::WorkPlan | Attribute::Capacity | Attribute::OwnAttributes | Attribute::OnChange
            )
                | (
                    "Source" | "Station" | "Buffer" | "Drain" | "Conveyor" | "CrossConveyor" | "IndexingTable" | "AssemblyStation" | "DisassemblyStation",
                    Attribute::Dimensions | Attribute::Description | Attribute::StateNotes | Attribute::Failures | Attribute::OwnAttributes | Attribute::OnEntry | Attribute::OnChange
                )
                | ("Source" | "Station" | "Buffer" | "Conveyor" | "CrossConveyor" | "IndexingTable" | "AssemblyStation" | "DisassemblyStation", Attribute::OnExit)
                | ("AssemblyStation" | "DisassemblyStation", Attribute::ProcessTime | Attribute::LoadTime | Attribute::UnloadTime | Attribute::Distribution)
                | ("Table" | "List", Attribute::Dimensions | Attribute::Description | Attribute::Rows | Attribute::CsvFile | Attribute::CsvWrites | Attribute::ResetToDefault | Attribute::RowLimit)
                | ("Table", Attribute::Columns | Attribute::RowIndex)
                | ("List", Attribute::ValueType)
                | ("AssemblyStation", Attribute::Main | Attribute::Parts | Attribute::Start | Attribute::PartsTime)
                | ("DisassemblyStation", Attribute::Unload)
                | (
                    "IndexingTable",
                    Attribute::Places | Attribute::LoadPlace | Attribute::UnloadPlace | Attribute::IndexTime | Attribute::Distribution | Attribute::Detour
                )
                | (
                    "CrossConveyor",
                    Attribute::Length | Attribute::Width | Attribute::Speed | Attribute::SwitchTime | Attribute::ReleaseTime | Attribute::Turns | Attribute::TurnTime | Attribute::Exits | Attribute::Distribution
                )
                | (
                    "Conveyor",
                    Attribute::Path
                        | Attribute::Width
                        | Attribute::Speed
                        | Attribute::Gap
                        | Attribute::Accumulating
                        | Attribute::Direction
                        | Attribute::MinRadius
                        | Attribute::MaxIncline
                        | Attribute::Distribution
                )
                | ("Source", Attribute::Interval | Attribute::Distribution | Attribute::MuClass | Attribute::MuValues | Attribute::Limit | Attribute::Orders | Attribute::RepeatOrders)
                | (
                    "Station",
                    Attribute::ProcessTime
                        | Attribute::StartingMus
                        | Attribute::Capacity
                        | Attribute::Start
                        | Attribute::LoadTime
                        | Attribute::UnloadTime
                        | Attribute::Distribution
                        | Attribute::Detour
                )
                | (
                    "Buffer",
                    Attribute::Distribution
                        | Attribute::StartingMus
                        | Attribute::Capacity
                        | Attribute::DwellingTime
                        | Attribute::ExitStrategy
                        | Attribute::HistogramBarWidth
                        | Attribute::StopFreezesDwelling
                )
        )
    }
}

/// A state a material-flow object can be in, as a model file names it in state notes. Each has
/// one colour wherever crabsim shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    Busy,
    /// A Buffer with MUs in it, none of which is kept from leaving.
    Holding,
    Blocked,
    Idle,
    Failed,
    /// Interrupted by hand, called "forced failure" before ADR 0020.
    Stopped,
    Paused,
    /// A place reserved for an MU a conveyor or a Station unloading is handing over, and nothing
    /// else going on (ADR 0023).
    Receiving,
    /// A Station taking an MU in, for its load time, before its work (ADR 0034).
    Loading,
    /// A Station handing a finished MU over to the successor that took it, for its unload time
    /// (ADR 0034).
    Unloading,
    /// An Assembly station holding its main MU while it waits for parts (ADR 0036), which isn't
    /// busy.
    WaitingForParts,
}

/// A model's own notes on what states mean for a class or instance, by state.
pub type StateNotes = std::collections::BTreeMap<State, String>;

impl State {
    pub const ALL: [State; 11] = [
        State::Busy,
        State::Holding,
        State::Blocked,
        State::Idle,
        State::Failed,
        State::Stopped,
        State::Paused,
        State::Receiving,
        State::Loading,
        State::Unloading,
        State::WaitingForParts,
    ];

    /// Its name in a file.
    pub fn name(self) -> &'static str {
        match self {
            State::Busy => "busy",
            State::Holding => "holding",
            State::Blocked => "blocked",
            State::Idle => "idle",
            State::Failed => "failed",
            State::Stopped => "stopped",
            State::Paused => "paused",
            State::Receiving => "receiving",
            State::Loading => "loading",
            State::Unloading => "unloading",
            State::WaitingForParts => "waiting_for_parts",
        }
    }

    /// Also reads "forced_failure", Stopped's name before ADR 0020, so older files keep working.
    pub fn from_name(name: &str) -> Option<State> {
        if name == "forced_failure" {
            return Some(State::Stopped);
        }
        State::ALL.into_iter().find(|state| state.name() == name)
    }

    /// Its name as people read it, such as "Stopped".
    pub fn label(self) -> &'static str {
        match self {
            State::Busy => "Busy",
            State::Holding => "Holding",
            State::Blocked => "Blocked",
            State::Idle => "Idle",
            State::Failed => "Failed",
            State::Stopped => "Stopped",
            State::Paused => "Paused",
            State::Receiving => "Receiving",
            State::Loading => "Loading",
            State::Unloading => "Unloading",
            State::WaitingForParts => "Waiting for parts",
        }
    }

    /// The states an object of this built-in class can be in. A Source is always making its next
    /// MU or waiting to pass one on, and a Drain takes MUs at once, so it is otherwise only ever
    /// idle. A Buffer does no work, so it is holding rather than busy, and idle when empty. Every
    /// object can be interrupted (spec issue 122).
    pub fn of(built_in: &str) -> &'static [State] {
        match built_in {
            "Source" => &[State::Busy, State::Blocked, State::Failed, State::Stopped, State::Paused],
            "Station" => &[State::Busy, State::Loading, State::Unloading, State::Blocked, State::Idle, State::Receiving, State::Failed, State::Stopped, State::Paused],
            "Buffer" => &[State::Holding, State::Blocked, State::Idle, State::Receiving, State::Failed, State::Stopped, State::Paused],
            "Drain" => &[State::Idle, State::Receiving, State::Failed, State::Stopped, State::Paused],
            // Moving MUs, every MU standing, or empty.
            "Conveyor" => &[State::Busy, State::Blocked, State::Idle, State::Failed, State::Stopped, State::Paused],
            // Moving, switching or releasing its MU, its MU standing at a side, or empty.
            "CrossConveyor" => &[State::Busy, State::Blocked, State::Idle, State::Failed, State::Stopped, State::Paused],
            // Working or indexing, its unloaded MU unable to leave, empty, or waiting for an MU a
            // conveyor hands over.
            "IndexingTable" => &[State::Busy, State::Blocked, State::Idle, State::Receiving, State::Failed, State::Stopped, State::Paused],
            // Working, loading or unloading, or holding its main MU while parts are missing.
            "AssemblyStation" => &[
                State::Busy,
                State::Loading,
                State::Unloading,
                State::WaitingForParts,
                State::Blocked,
                State::Idle,
                State::Receiving,
                State::Failed,
                State::Stopped,
                State::Paused,
            ],
            "DisassemblyStation" => &[State::Busy, State::Loading, State::Unloading, State::Blocked, State::Idle, State::Receiving, State::Failed, State::Stopped, State::Paused],
            _ => &[],
        }
    }

    /// Completes "a Station is never ...".
    pub(crate) fn never(self) -> &'static str {
        match self {
            State::Busy => "busy",
            State::Holding => "holding",
            State::Blocked => "blocked",
            State::Idle => "idle",
            State::Failed => "failed",
            State::Stopped => "stopped",
            State::Paused => "paused",
            State::Receiving => "receiving",
            State::Loading => "loading",
            State::Unloading => "unloading",
            State::WaitingForParts => "waiting for parts",
        }
    }
}

pub use crabsim::TimeBasis;

/// A time basis as a model file writes it.
pub fn time_basis_name(basis: TimeBasis) -> &'static str {
    match basis {
        TimeBasis::Simulation => "simulation",
        TimeBasis::Working => "working",
        TimeBasis::Processing => "processing",
    }
}

/// The time basis a model file names, if it names one.
pub fn time_basis_named(name: &str) -> Option<TimeBasis> {
    [TimeBasis::Simulation, TimeBasis::Working, TimeBasis::Processing].into_iter().find(|basis| time_basis_name(*basis) == name)
}

/// The name of the only failure profile when a file's single `failures` object is read.
pub const DEFAULT_FAILURES_NAME: &str = "Failures";

/// One random failure profile: how long a repair takes, and either how much of the time the object
/// is available, the time between failures being drawn with a mean that follows from the two, or
/// the time between failures given whole, from which the availability follows.
#[derive(Debug, Clone, PartialEq)]
pub struct Failures {
    /// Unique among the profiles of one object.
    pub name: String,
    /// Its random-number stream within its object (ADR 0012), unique there. Without one, its place
    /// in the list counts as its stream: 0 for the first, which is the object's own random numbers,
    /// as the single profile of an older file had.
    pub stream: Option<u64>,
    /// What counts down to its next failure: simulation time by default, working time on any
    /// object, processing time only on a Station or Source.
    pub time_basis: TimeBasis,
    /// Strictly between 0 and 1, or `None` when the time between failures is given whole.
    pub availability: Option<f64>,
    pub repair_time: TimeDistribution,
    /// How the time from a repair to the next failure is drawn: exponential when left out.
    pub time_between_failures: Option<TimeBetweenFailures>,
}

impl Failures {
    /// The share of time it is available: as given, or worked out from the time between failures
    /// given whole, its mean over its mean plus the mean repair time.
    pub fn availability_share(&self) -> f64 {
        match (&self.time_between_failures, self.availability) {
            (Some(TimeBetweenFailures::Given(given)), _) => {
                let up = given.mean().as_secs_f64();
                up / (up + self.repair_time.mean().as_secs_f64())
            }
            (_, availability) => availability.unwrap_or(1.0),
        }
    }
}

/// How long something takes, a repair or the time between failures: a distribution of times.
#[derive(Debug, Clone, PartialEq)]
pub enum TimeDistribution {
    Constant(SimTime),
    Uniform { min: SimTime, max: SimTime },
    Normal { mean: SimTime, std: SimTime },
    Erlang { mean: SimTime, k: u64 },
    Exponential(SimTime),
}

impl TimeDistribution {
    pub fn mean(&self) -> SimTime {
        match *self {
            TimeDistribution::Constant(time) | TimeDistribution::Exponential(time) => time,
            TimeDistribution::Uniform { min, max } => SimTime::from_millis((min.as_millis() + max.as_millis()) / 2),
            TimeDistribution::Normal { mean, .. } | TimeDistribution::Erlang { mean, .. } => mean,
        }
    }
}

/// How a failure profile draws the time from a repair to its next failure.
#[derive(Debug, Clone, PartialEq)]
pub enum TimeBetweenFailures {
    /// Exponential, its mean following from the availability and the mean repair time.
    Exponential,
    /// Always the mean that follows from the availability and the mean repair time.
    Constant,
    /// Erlang with `k` phases, its mean following from the availability and the mean repair time.
    Erlang { k: u64 },
    /// This distribution, whole, in place of the availability.
    Given(TimeDistribution),
}

/// Gives attributes of the user's own the `values` that are of their types: any other is a problem
/// of its own (`carrying`).
fn give(attributes: &mut [OwnResolved], values: &[(String, OwnValue)], origin: impl Fn() -> Origin) {
    for (name, value) in values {
        if let Some(own) = attributes.iter_mut().find(|own| &own.name == name)
            && let Some(value) = coerce(value, &own.kind)
        {
            own.value = value;
            own.origin = origin();
        }
    }
}

/// Where an instance's value of an attribute comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// Set on the instance itself, which cuts its inheritance.
    Instance,
    /// Inherited from this class, the nearest in its chain that sets it.
    Class(String),
    /// Set nowhere in its chain, so the built-in class's default: a value, or none.
    BuiltIn,
}

/// An instance's values, worked out from its chain of classes, and where each comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The built-in class at the root of its chain.
    pub built_in: &'static str,
    /// Every value the instance has, with built-in defaults filled in.
    pub attributes: Attributes,
    /// The attributes of the user's own it has, its classes' added up from the farthest down
    /// (ADR 0044), each with its value here.
    pub own: Vec<OwnResolved>,
    origins: Vec<(Attribute, Origin)>,
}

impl Resolved {
    pub fn origin(&self, attribute: Attribute) -> &Origin {
        &self.origins.iter().find(|(a, _)| *a == attribute).expect("every attribute has an origin").1
    }

    /// The attribute of the user's own called `name`, if it has one.
    pub fn own(&self, name: &str) -> Option<&OwnResolved> {
        self.own.iter().find(|own| own.name == name)
    }
}

/// One thing wrong with a model file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// A JSON Pointer to where it is in the file, such as `/instances/3/attributes/process_time`.
    /// Empty for the file as a whole.
    pub pointer: String,
    /// The instance or class it is about, when there is one.
    pub name: Option<String>,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pointer = if self.pointer.is_empty() { "/" } else { &self.pointer };
        match &self.name {
            Some(name) => write!(f, "{pointer} \"{name}\": {}", self.message),
            None => write!(f, "{pointer}: {}", self.message),
        }
    }
}

/// Reads a model file, returning every problem in it, in file order, if there are any.
pub fn load(text: &str) -> Result<Model, Vec<Problem>> {
    let (model, problems) = load_what_can_be_read(text);
    if problems.is_empty() { Ok(model) } else { Err(problems) }
}

/// Reads as much of a model file as can be read, along with every problem in it, as `load`
/// reports them. With problems, the model may name unknown classes and instances, and what
/// couldn't be read is left at its default, such as an empty name. For a summary of a model
/// being worked on: only a model without problems can be run.
pub fn load_what_can_be_read(text: &str) -> (Model, Vec<Problem>) {
    read_and_check(text, None)
}

/// Reads a file, linking the libraries it uses when given where they are, with every problem in
/// file order. The stages of an older one become scenarios (`from_stages`).
pub(crate) fn read_and_check(text: &str, libraries: Option<&LibraryPlaces>) -> (Model, Vec<Problem>) {
    let (mut model, mut problems, mut broken) = read::read(text);
    model.assign_streams();
    if let Some(places) = libraries {
        problems.extend(model.read_and_link_libraries(places));
    }
    model.write_own_values_by_type();
    model.write_rows_by_type();
    let check = |model: &Model, broken: &read::Broken| if libraries.is_some() { model.check_with_libraries(broken) } else { check::check(model, broken) };
    problems.extend(check(&model, &broken));
    if let Some(stages) = broken.stages.take() {
        // Checked as written first, so that each problem is where the file has it.
        model.turn_stages_into_scenarios(&stages);
        if problems.is_empty() {
            problems.extend(check(&model, &broken));
        }
    }
    for problem in &mut problems {
        problem.pointer = as_in_file(&problem.pointer, &broken);
    }
    problems.sort_by_key(|a| order(&a.pointer));
    (model, problems)
}

/// A pointer into a saved file as one into the file read, which may write the same otherwise: a class's
/// own attributes as `mu_attributes`, and a process time from a table as a line that always reads it.
pub(crate) fn as_in_file(pointer: &str, broken: &read::Broken) -> String {
    let declared = |pointer: &str| {
        let (index, rest) = pointer.strip_prefix("/classes/")?.split_once("/attributes/own_attributes")?;
        broken.older_names.contains(&index.parse().ok()?).then(|| format!("/classes/{index}/attributes/{}{rest}", carrying::OLDER_NAME))
    };
    let line = |pointer: &str| {
        let time = pointer.strip_suffix("/table")?;
        broken.lines_of_tables.contains(time).then(|| format!("{time}/rules/0"))
    };
    declared(pointer).or_else(|| line(pointer)).unwrap_or_else(|| pointer.to_string())
}

/// Orders pointers as they come in the file: by each part, numbers as numbers. Enums and then
/// classes come before instances, and instances before connections, as a saved file writes them.
pub(crate) fn order(pointer: &str) -> Vec<(u64, String)> {
    pointer
        .split('/')
        .map(|part| match part {
            "layout" => (0, String::new()),
            "enums" => (0, String::new()),
            "classes" => (0, "classes".to_string()),
            "instances" => (1, String::new()),
            "connections" => (2, String::new()),
            "stages" | "scenarios" => (3, String::new()),
            "requests" => (4, String::new()),
            "expectations" => (5, String::new()),
            _ => part.parse::<u64>().map_or((u64::MAX, part.to_string()), |n| (n, String::new())),
        })
        .collect()
}

impl Model {
    /// Every problem in a model built in code, as `load` would report it for the same model saved.
    pub fn check(&self) -> Vec<Problem> {
        check::check(self, &read::Broken::default())
    }

    /// The model in its one canonical form, as a file saves it, with every instance's stream.
    pub fn save(&self) -> String {
        let mut model = self.clone();
        model.assign_streams();
        write::write(&model)
    }

    /// Writes each value given an attribute of the user's own in its type's one form, `"600 mm"` of a
    /// `Length` as 0.6 and 0.05 of a `Share` as `5%`. One that isn't of its type, or of an attribute
    /// no class declares, stays as it is, a problem.
    pub(crate) fn write_own_values_by_type(&mut self) {
        let kinds: std::collections::HashMap<String, Type> = {
            let table = self.attribute_table();
            table.names.into_iter().zip(table.kinds).collect()
        };
        if kinds.is_empty() {
            return;
        }
        self.write_changed_values_by_type();
        let rewrite = |name: &str, value: &mut OwnValue| {
            if let Some(read) = kinds.get(name).and_then(|kind| coerce(value, kind)) {
                *value = read;
            }
        };
        for attributes in self.classes.iter_mut().map(|class| &mut class.attributes).chain(self.instances.iter_mut().map(|instance| &mut instance.attributes)) {
            attributes.own_values.iter_mut().for_each(|(name, value)| rewrite(name, value));
            for (name, value) in attributes.mu_values.iter_mut().flat_map(|values| &mut values.attributes) {
                if let SourceMuValue::Value(value) = value {
                    rewrite(name, value);
                }
            }
        }
    }

    /// Gives every instance without a stream one more than the highest stream in the model, in
    /// file order, starting from 0 if none has one. So a file from before streams numbers its
    /// instances by place, which is how their random numbers were drawn then, and a new instance
    /// never takes another's stream. Removing an instance leaves a gap.
    pub fn assign_streams(&mut self) {
        let first = self.instances.iter().filter_map(|instance| instance.stream).max().map_or(0, |highest| highest + 1);
        for (offset, instance) in self.instances.iter_mut().filter(|instance| instance.stream.is_none()).enumerate() {
            instance.stream = Some(first + offset as u64);
        }
    }

    /// The engine's description of this model, ready to build runs from, with every instance's
    /// values worked out from its classes. The model must be valid: `load` only gives valid
    /// models, and one built in code should pass `check` first.
    ///
    /// # Panics
    /// If the model has problems, which `check` would have reported.
    pub fn to_description(&self) -> crabsim::ModelDescription {
        let problems = self.check();
        assert!(problems.is_empty(), "the model has problems: {problems:?}");
        build::build(self)
    }

    pub fn class(&self, name: &str) -> Option<&Class> {
        self.classes.iter().find(|class| class.name == name)
    }

    /// Every folder of the model's own (ADR 0040): those its classes' paths name, each folder
    /// above them, and the ones it keeps while nothing is in them, sorted by path.
    pub fn folders(&self) -> Vec<String> {
        let mut folders = std::collections::BTreeSet::new();
        let mut add = |path: &str| {
            for (at, _) in path.match_indices(PATH_SEPARATOR) {
                folders.insert(path[..at].to_string());
            }
        };
        for class in self.own_classes() {
            add(&class.name);
        }
        for folder in &self.folders {
            add(&format!("{folder}{PATH_SEPARATOR}"));
        }
        folders.into_iter().collect()
    }

    /// The folders saving keeps: those in `folders` that no class's path names, with no repeats,
    /// sorted. A folder holding only a folder kept is named by that one's path, so it goes too.
    pub(crate) fn kept_folders(&self) -> Vec<&str> {
        let named = |folder: &str| {
            let prefix = format!("{folder}{PATH_SEPARATOR}");
            self.own_classes().any(|class| class.name.starts_with(&prefix))
                || self.folders.iter().any(|other| other.starts_with(&prefix))
        };
        let mut kept: Vec<&str> = self.folders.iter().map(String::as_str).filter(|folder| !named(folder)).collect();
        kept.sort_unstable();
        kept.dedup();
        kept
    }

    /// Whether `name` is an MU class: the built-in MU or a class derived from it, whose chain is
    /// sound.
    pub fn is_mu_class(&self, name: &str) -> bool {
        self.chain(name).is_some_and(|(_, built_in)| built_in == BUILT_IN_MU_CLASS)
    }

    /// Whether `name` is a class of tables: the built-in `Table` or `List` or a class derived from
    /// one, whose chain is sound.
    pub fn is_table_class(&self, name: &str) -> bool {
        self.chain(name).is_some_and(|(_, built_in)| is_table(built_in))
    }

    /// The model's MU classes by name, the built-in MU first and then the rest in file order:
    /// what a Source can make, by its `mu_class` or its order list.
    pub fn mu_classes(&self) -> Vec<&str> {
        let own = self.classes.iter().filter(|class| !class.refines_built_in() && self.is_mu_class(&class.name)).map(|class| class.name.as_str());
        std::iter::once(BUILT_IN_MU_CLASS).chain(own).collect()
    }

    /// What the MUs of the Source at `index` are made like: its MU class's values with its own
    /// changes. `None` if it isn't a Source, its MU class isn't one, or it works off an order list,
    /// whose MUs are of several kinds (`makes`).
    pub fn mu_kind_of(&self, index: usize) -> Option<crabsim::MuKind> {
        let resolved = self.resolve(index).filter(|resolved| resolved.built_in == "Source")?;
        let class = resolved.attributes.mu_class.as_deref().filter(|class| self.is_mu_class(class))?;
        let mut values = self.resolve_class(class)?.attributes;
        if let Some(own) = resolved.attributes.mu_values {
            values.length = own.length.or(values.length);
            values.width = own.width.or(values.width);
            values.booking_point = own.booking_point.or(values.booking_point);
        }
        Some(mu_kind(&values))
    }

    /// The MU class the Source at `index` makes. `None` if it isn't a Source, its MU class isn't one,
    /// or it works off an order list (`makes`).
    pub fn source_mu_class(&self, index: usize) -> Option<String> {
        let resolved = self.resolve(index).filter(|resolved| resolved.built_in == "Source")?;
        resolved.attributes.mu_class.filter(|class| self.is_mu_class(class))
    }

    /// The work plan the MUs of the Source at `index` follow: its own, if it gives its MUs one,
    /// otherwise its MU class's (ADR 0026). Empty for none. `None` if it isn't a Source, its MU class
    /// isn't one, or it works off an order list (`makes`).
    pub fn work_plan_of(&self, index: usize) -> Option<Vec<WorkStep>> {
        let resolved = self.resolve(index).filter(|resolved| resolved.built_in == "Source")?;
        let class = resolved.attributes.mu_class.as_deref().filter(|class| self.is_mu_class(class))?;
        let own = resolved.attributes.mu_values.and_then(|values| values.work_plan);
        Some(own.or_else(|| self.resolve_class(class).and_then(|class| class.attributes.work_plan)).unwrap_or_default())
    }

    /// The instances a destination stands for, by index (ADR 0025): the instance called `name`,
    /// or every instance of the object class called `name` or of a class derived from it. `None`
    /// if `name` is neither, such as an MU class, or is a table or a class of tables.
    pub fn destination_members(&self, name: &str) -> Option<Vec<usize>> {
        if let Some(index) = self.instances.iter().position(|instance| instance.name == name) {
            // No MU goes to a table.
            return (!self.is_table_class(&self.instances[index].class)).then(|| vec![index]);
        }
        let is_object_class = BUILT_IN_OBJECT_CLASSES.contains(&name) || self.chain(name).is_some_and(|(_, built_in)| built_in != BUILT_IN_MU_CLASS && !is_table(built_in));
        if !is_object_class {
            return None;
        }
        Some(
            self.instances
                .iter()
                .enumerate()
                .filter(|(_, instance)| self.is_of_class(&instance.class, name))
                .map(|(index, _)| index)
                .collect(),
        )
    }

    /// Whether a class, or anything made from it, can be a Station: the built-in class at the root
    /// of the chain of the instance or class called `name`.
    pub fn destination_built_in(&self, name: &str) -> Option<&'static str> {
        match self.instances.iter().find(|instance| instance.name == name) {
            Some(instance) => self.chain(&instance.class).map(|(_, built_in)| built_in),
            None => self.chain(name).map(|(_, built_in)| built_in),
        }
    }

    /// Whether `class`, followed up its chain, is `name` or derives from it. A built-in class
    /// counts, and so does the model refinement of one.
    fn is_of_class(&self, class: &str, name: &str) -> bool {
        let Some((chain, built_in)) = self.chain(class) else { return false };
        built_in == name || chain.iter().any(|link| link.name == name)
    }

    /// Every name a work plan step, a detour or a cross conveyor's exits give as a destination,
    /// each once, in the order first given: classes, then instances, in file order.
    pub fn destination_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        let owners = self.classes.iter().map(|class| &class.attributes).chain(self.instances.iter().map(|instance| &instance.attributes));
        for attributes in owners {
            let steps = attributes.work_plan.iter().flatten().chain(attributes.mu_values.iter().flat_map(|values| values.work_plan.iter().flatten()));
            let exits = attributes.exits.iter().flat_map(|exits| exits.values().flatten().map(String::as_str));
            for name in steps.map(|step| step.at.as_str()).chain(attributes.detour.as_deref()).chain(exits) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// The connections out of the instance called `name`, by exit: the order it offers MUs on.
    pub fn connections_out(&self, name: &str) -> Vec<&Connection> {
        let mut out: Vec<&Connection> = self.connections.iter().filter(|connection| connection.from == name).collect();
        out.sort_by_key(|connection| connection.exit);
        out
    }

    /// The connections into the instance called `name`, by entrance.
    pub fn connections_in(&self, name: &str) -> Vec<&Connection> {
        let mut into: Vec<&Connection> = self.connections.iter().filter(|connection| connection.to == name).collect();
        into.sort_by_key(|connection| connection.entrance);
        into
    }

    /// The instances `name` passes MUs to, by exit.
    pub fn successors(&self, name: &str) -> Vec<&str> {
        self.connections_out(name).into_iter().map(|connection| connection.to.as_str()).collect()
    }

    /// The instances passing MUs to `name`, by entrance.
    pub fn predecessors(&self, name: &str) -> Vec<&str> {
        self.connections_in(name).into_iter().map(|connection| connection.from.as_str()).collect()
    }

    /// Connects `from` to `to` as the last exit of `from` and the last entrance of `to`, for
    /// models built in code.
    pub fn connect(&mut self, from: &str, to: &str) {
        self.connect_at(from, None, to, None);
    }

    /// The same, leaving `from` by `from_side` and coming into `to` by `to_side`, for the ends
    /// that are cross conveyors.
    pub fn connect_at(&mut self, from: &str, from_side: Option<Side>, to: &str, to_side: Option<Side>) {
        let exit = self.connections.iter().filter(|connection| connection.from == from).count() as u64 + 1;
        let entrance = self.connections.iter().filter(|connection| connection.to == to).count() as u64 + 1;
        self.connections.push(Connection { from_side, to_side, ..Connection::new(from, to, exit, entrance) });
    }

    /// The derived classes from `class` up to its built-in class, nearest first, and that built-in
    /// class. The model's refinement of the built-in class, if it has one, is the last class in the
    /// chain. An `Order list`'s goes on to `Table`, through what it adds to one, which is no class of the
    /// model's. `None` if the chain reaches an unknown class or goes round in a circle.
    pub fn chain(&self, class: &str) -> Option<(Vec<&Class>, &'static str)> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut at = class;
        loop {
            if let Some(built_in) = BUILT_IN_CLASSES.iter().find(|&&built_in| built_in == at && at != ORDER_LIST) {
                chain.extend(self.class(built_in));
                return Some((chain, built_in));
            }
            if !seen.insert(at) {
                return None;
            }
            if at == ORDER_LIST {
                chain.extend(self.class(ORDER_LIST));
                chain.push(&*orders::CLASS);
                at = "Table";
                continue;
            }
            let class = self.class(at)?;
            chain.push(class);
            at = &class.parent;
        }
    }

    /// The values of the instance at `index`, worked out from its chain of classes, and where
    /// each comes from. `None` if its class's chain is broken, which `check` reports.
    pub fn resolve(&self, index: usize) -> Option<Resolved> {
        let instance = self.instances.get(index)?;
        self.resolve_chain(Some(&instance.attributes), &instance.class)
    }

    /// The values a class gives its instances, worked out from its own chain, and where each
    /// comes from: from a class, the class itself included, or built in. `name` may be a built-in
    /// class. `None` if there is no such class or its chain is broken.
    pub fn resolve_class(&self, name: &str) -> Option<Resolved> {
        self.resolve_chain(None, name)
    }

    /// The attributes of the user's own that something made from the classes of `chain`, nearest
    /// first, has: every declaration, a name declared again taking its nearest one, and the nearest
    /// value, which `given`, the instance's own attributes, a class or a declaration gives it.
    fn resolve_own(&self, chain: &[&Class], given: Option<&Attributes>) -> Vec<OwnResolved> {
        let mut resolved: Vec<OwnResolved> = Vec::new();
        for class in chain.iter().rev() {
            for declared in class.attributes.own_attributes.iter().flatten() {
                let origin = if declared.default.is_some() { Origin::Class(class.name.clone()) } else { Origin::BuiltIn };
                let own = OwnResolved { name: declared.name.clone(), kind: declared.kind.clone(), value: self.default_of(declared), table: declared.table.clone(), declared_by: class.name.clone(), origin };
                match resolved.iter_mut().find(|known| known.name == declared.name) {
                    Some(known) => *known = own,
                    None => resolved.push(own),
                }
            }
            give(&mut resolved, &class.attributes.own_values, || Origin::Class(class.name.clone()));
        }
        if let Some(given) = given {
            give(&mut resolved, &given.own_values, || Origin::Instance);
        }
        resolved
    }

    /// The values of something with `own` attributes, if it's an instance, made from `class`.
    fn resolve_chain(&self, own: Option<&Attributes>, class: &str) -> Option<Resolved> {
        let (chain, built_in) = self.chain(class)?;
        let mut attributes = Attributes::default();
        let mut origins = Vec::new();
        for attribute in Attribute::ALL {
            let origin = if let Some(own) = own.filter(|own| own.is_set(attribute)) {
                attributes.take(attribute, own);
                Origin::Instance
            } else if let Some(class) = chain.iter().find(|class| class.attributes.is_set(attribute)) {
                attributes.take(attribute, &class.attributes);
                Origin::Class(class.name.clone())
            } else {
                Origin::BuiltIn
            };
            origins.push((attribute, origin));
        }
        let distance = |of: Attribute, origins: &[(Attribute, Origin)]| match &origins.iter().find(|(attribute, _)| *attribute == of).expect("every attribute has an origin").1 {
            Origin::Instance => 0,
            Origin::Class(name) => 1 + chain.iter().position(|class| class.name == *name).unwrap_or(chain.len()),
            Origin::BuiltIn => usize::MAX,
        };
        orders::settle(&mut attributes, &mut origins, distance);
        // A class's CSV file goes with that class's rows, not with rows given nearer.
        if attributes.csv_file.is_some() && distance(Attribute::CsvFile, &origins) > distance(Attribute::Rows, &origins) {
            attributes.csv_file = None;
            origins.iter_mut().filter(|(attribute, _)| *attribute == Attribute::CsvFile).for_each(|(_, origin)| *origin = Origin::BuiltIn);
        }
        // An observer's rows add up along the chain (ADR 0038 amended): only those that call.
        attributes.on_change = observe::resolved_rows(&chain, own);
        // So do attributes of the user's own (ADR 0044).
        let own = self.resolve_own(&chain, own);
        attributes.own_attributes = (!own.is_empty()).then(|| own.iter().map(|own| OwnAttribute { name: own.name.clone(), kind: own.kind.clone(), default: (own.origin != Origin::BuiltIn).then(|| own.value.clone()), table: own.table.clone() }).collect());
        // Built-in defaults, where there are any.
        if built_in == "Source" {
            attributes.interval.get_or_insert(SimTime::ZERO);
        }
        if built_in == "Station" {
            attributes.process_time.get_or_insert(SimTime::ZERO);
            attributes.starting_mus.get_or_insert(0);
            attributes.capacity.get_or_insert(Capacity::Limited(1));
            attributes.start.get_or_insert(StartMode::Individual);
            attributes.load_time.get_or_insert(SimTime::ZERO);
            attributes.unload_time.get_or_insert(SimTime::ZERO);
        }
        if joins(built_in) {
            attributes.process_time.get_or_insert(SimTime::ZERO);
            attributes.load_time.get_or_insert(SimTime::ZERO);
            attributes.unload_time.get_or_insert(SimTime::ZERO);
        }
        if built_in == "AssemblyStation" {
            attributes.join_start.get_or_insert_default();
            attributes.parts_time.get_or_insert_default();
        }
        if built_in == "IndexingTable" {
            let places = attributes.places.get_or_insert_with(|| DEFAULT_PLACES.to_vec()).len() as u16;
            attributes.load_place.get_or_insert(1);
            attributes.unload_place.get_or_insert(places.max(1));
            attributes.index_time.get_or_insert(SimTime::from_secs(2));
        }
        if built_in == "Buffer" {
            attributes.starting_mus.get_or_insert(0);
            attributes.capacity.get_or_insert(Capacity::Unlimited);
            attributes.dwelling_time.get_or_insert(SimTime::ZERO);
            attributes.exit_strategy.get_or_insert(ExitStrategy::FirstInFirstOut);
        }
        if is_table(built_in) {
            attributes.csv_writes.get_or_insert_default();
            attributes.reset_to_default.get_or_insert(true);
            attributes.row_limit.get_or_insert(u64::from(crabsim::tables::ROW_LIMIT));
        }
        if built_in == "Table" {
            attributes.columns.get_or_insert_with(|| [].into());
        }
        if built_in == "List" {
            attributes.value_type.get_or_insert(Type::Float);
        }
        if built_in == "Source" && attributes.orders.is_none() {
            attributes.mu_class.get_or_insert_with(|| BUILT_IN_MU_CLASS.to_string());
        }
        if built_in == BUILT_IN_MU_CLASS {
            let mu = crabsim::MuKind::default();
            attributes.length.get_or_insert(mu.length);
            attributes.width.get_or_insert(mu.width);
            attributes.booking_point.get_or_insert(mu.booking_point);
            // An MU is no material-flow object, so it has no size of one.
            return Some(Resolved { built_in, attributes, own, origins });
        }
        if built_in == "Conveyor" {
            attributes.path.get_or_insert_with(|| DEFAULT_PATH.to_vec());
            attributes.width.get_or_insert(0.6);
            attributes.speed.get_or_insert(0.5);
            attributes.gap.get_or_insert(0.0);
            attributes.accumulating.get_or_insert(true);
            attributes.direction.get_or_insert(Direction::Forward);
            attributes.max_incline.get_or_insert(30.0);
            // Its size is its path's length and its width, whatever its dimensions say.
            let length = path_length(attributes.path.as_deref().unwrap_or_default());
            let width = attributes.width.unwrap_or(0.6);
            let size = attributes.dimensions.get_or_insert(Dimensions::default_for(ObjectKind::Conveyor));
            (size.length, size.width) = (length, width);
            return Some(Resolved { built_in, attributes, own, origins });
        }
        if built_in == "CrossConveyor" {
            attributes.length.get_or_insert(0.6);
            attributes.width.get_or_insert(0.6);
            attributes.speed.get_or_insert(0.5);
            attributes.switch_time.get_or_insert(SimTime::from_secs(2));
            attributes.release_time.get_or_insert(SimTime::ZERO);
            attributes.turn_time.get_or_insert(SimTime::from_secs(2));
            // Its size is its own length and width, whatever its dimensions say.
            let (length, width) = (attributes.length.unwrap_or(0.6), attributes.width.unwrap_or(0.6));
            let size = attributes.dimensions.get_or_insert(Dimensions::default_for(ObjectKind::CrossConveyor));
            (size.length, size.width) = (length, width);
            return Some(Resolved { built_in, attributes, own, origins });
        }
        let kind = match built_in {
            "Source" => ObjectKind::Source,
            "Station" | "IndexingTable" | "AssemblyStation" | "DisassemblyStation" => ObjectKind::Station,
            "Buffer" => ObjectKind::Buffer,
            "Table" | "List" => ObjectKind::Table,
            _ => ObjectKind::Drain,
        };
        attributes.dimensions.get_or_insert(Dimensions::default_for(kind));
        Some(Resolved { built_in, attributes, own, origins })
    }
}

impl Model {
    /// Where a view draws the instance at `index` placed at `position`: the centre of its
    /// footprint. A conveyor's position is where its path starts (spec issue 141), and its
    /// centre is the centre of its path's bounds. Anything else is drawn where it is placed.
    pub fn drawn_position(&self, index: usize, position: Position) -> Position {
        let (dx, dy) = self.start_to_centre(index);
        Position { x: position.x + dx, y: position.y + dy, z: position.z }
    }

    /// Where to place the instance at `index` for a view to draw it centred at `centre`: the
    /// other way round from `drawn_position`.
    pub fn position_drawn_at(&self, index: usize, centre: Position) -> Position {
        let (dx, dy) = self.start_to_centre(index);
        Position { x: centre.x - dx, y: centre.y - dy, z: centre.z }
    }

    /// Where to place a new instance of `class` for a view to draw it centred at `centre`, as
    /// `position_drawn_at` does for one already placed.
    pub fn position_drawn_at_for_class(&self, class: &str, centre: Position) -> Position {
        let (dx, dy) = self.resolve_class(class).map_or((0.0, 0.0), |resolved| start_to_centre(&resolved));
        Position { x: centre.x - dx, y: centre.y - dy, z: centre.z }
    }

    /// How far a view's centre of the instance at `index` is from its position.
    fn start_to_centre(&self, index: usize) -> (f64, f64) {
        self.resolve(index).map_or((0.0, 0.0), |resolved| start_to_centre(&resolved))
    }
}

/// How far a view's centre of an object with these values is from its position: the centre of a
/// conveyor's path's bounds, and nothing for anything else.
fn start_to_centre(resolved: &Resolved) -> (f64, f64) {
    conveyor_bounds(resolved, Position { x: 0.0, y: 0.0, z: 0.0 }).map_or((0.0, 0.0), |bounds| bounds.centre())
}

/// How a conveyor with these values lies when its path starts at `at`, none for anything else.
pub(crate) fn conveyor_laid(resolved: &Resolved, at: Position) -> Option<(Vec<Segment>, path::Laid)> {
    if resolved.built_in != "Conveyor" {
        return None;
    }
    let attributes = &resolved.attributes;
    let path = attributes.path.clone()?;
    let rotation = attributes.dimensions.map_or(0.0, |size| size.rotation_degrees);
    let origin = path::Pose { x: at.x, y: at.y, z: at.z, heading_degrees: rotation };
    Some((path, path::Laid { origin, width: attributes.width.unwrap_or(0.6), direction: attributes.direction.unwrap_or_default() }))
}

/// The bounds of a conveyor with these values whose path starts at `at`, none for anything else
/// or a path with a segment whose values are wrong.
pub(crate) fn conveyor_bounds(resolved: &Resolved, at: Position) -> Option<path::Bounds> {
    let (path, laid) = conveyor_laid(resolved, at)?;
    path.iter().all(|&segment| path::sound(segment)).then(|| path::geometry(&path, laid).bounds)
}

/// Where attaching puts an instance (spec issue 141): its position, as a model file writes it,
/// and its rotation in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub position: Position,
    pub rotation_degrees: f64,
}

/// The way out through a cross conveyor's side, counterclockwise from its own x axis.
pub(crate) fn side_heading(side: Side) -> f64 {
    match side {
        Side::Front => 0.0,
        Side::Left => 90.0,
        Side::Back => 180.0,
        Side::Right => 270.0,
    }
}

/// How far a cross conveyor's side's middle is from its centre: half its length for its front
/// and back, half its width for its left and right.
pub(crate) fn side_reach(resolved: &Resolved, side: Side) -> f64 {
    let (length, width) = (resolved.attributes.length.unwrap_or(0.6), resolved.attributes.width.unwrap_or(0.6));
    if side.along_length() { length / 2.0 } else { width / 2.0 }
}

/// Where going `length` metres from `x`, `y` along `heading_degrees` leads.
pub(crate) fn ahead(x: f64, y: f64, heading_degrees: f64, length: f64) -> (f64, f64) {
    let (sin, cos) = heading_degrees.to_radians().sin_cos();
    (x + cos * length, y + sin * length)
}

impl Model {
    /// Where attaching the instance at `a` to the one at `b` puts `a`, so that its end meets
    /// `b`'s along the connection between them, whichever way it runs (spec issue 141): a
    /// conveyor's start onto the end of the one before it, or its end onto the start of the one
    /// after, heading the same way at the same height; an object without geometry with its centre
    /// half its length past a conveyor's end, or before its start, turned the way MUs go there;
    /// and a conveyor's start or end the same way against an object without geometry. At a cross
    /// conveyor (spec issue 148), they meet at the middle of the side the connection names,
    /// heading out of it by an exit side and into it by an entry side, a cross conveyor attached
    /// turning so that side faces its neighbour. Refused, with the reason, unless they are
    /// connected, one is a conveyor or cross conveyor and `b` is placed.
    pub fn attach_placement(&self, a: usize, b: usize) -> Result<Placement, String> {
        let (first, second) = (self.instances.get(a).ok_or("no such instance")?, self.instances.get(b).ok_or("no such instance")?);
        if a == b {
            return Err(format!("`{}` can't be attached to itself", first.name));
        }
        // Whether `a` comes after `b`, so its start meets `b`'s end.
        let after = if self.successors(&second.name).contains(&first.name.as_str()) {
            true
        } else if self.successors(&first.name).contains(&second.name.as_str()) {
            false
        } else {
            return Err(format!("`{}` and `{}` aren't connected: attaching lines up the ends of a connection", first.name, second.name));
        };
        let (resolved_a, resolved_b) = (self.resolve(a).ok_or("its class is unsound")?, self.resolve(b).ok_or("its class is unsound")?);
        if !geometry_aware(resolved_a.built_in) && !geometry_aware(resolved_b.built_in) {
            return Err(format!("neither `{}` nor `{}` is a conveyor or cross conveyor: attaching lines up their ends and sides with their neighbours", first.name, second.name));
        }
        // The connection's sides at a cross conveyor: `a`'s and `b`'s.
        let connection = if after {
            self.connections.iter().find(|c| c.from == second.name && c.to == first.name)
        } else {
            self.connections.iter().find(|c| c.from == first.name && c.to == second.name)
        };
        let (a_side, b_side) = match connection {
            Some(c) if after => (c.to_side, c.from_side),
            Some(c) => (c.from_side, c.to_side),
            None => (None, None),
        };
        let at_b = second.position.ok_or_else(|| format!("`{}` has no place yet: move it first, or attach it the other way round", second.name))?;
        let rotation = |resolved: &Resolved| resolved.attributes.dimensions.map_or(0.0, |size| size.rotation_degrees);
        let length = |resolved: &Resolved| resolved.attributes.dimensions.map_or(1.0, |size| size.length);
        // Where `a` should meet `b`, and which way MUs head there.
        let meet = match conveyor_laid(&resolved_b, at_b) {
            Some((path, laid)) => {
                if !path.iter().all(|&segment| path::sound(segment)) {
                    return Err(format!("`{}`'s path has a segment with wrong values", second.name));
                }
                let (start, end) = path::travel_ends(&path, laid);
                if after { end } else { start }
            }
            // At a cross conveyor's side, its middle, MUs leaving by it heading out and coming
            // in by it heading in.
            None if b_side.is_some() && resolved_b.built_in == "CrossConveyor" => {
                let side = b_side.expect("given");
                let out = rotation(&resolved_b) + side_heading(side);
                let (x, y) = ahead(at_b.x, at_b.y, out, side_reach(&resolved_b, side));
                path::Pose { x, y, z: at_b.z, heading_degrees: if after { out } else { out + 180.0 } }
            }
            None => {
                let heading = rotation(&resolved_b);
                let reach = if after { length(&resolved_b) / 2.0 } else { -length(&resolved_b) / 2.0 };
                let (x, y) = ahead(at_b.x, at_b.y, heading, reach);
                path::Pose { x, y, z: at_b.z, heading_degrees: heading }
            }
        };
        let placement = match conveyor_laid(&resolved_a, Position { x: 0.0, y: 0.0, z: 0.0 }) {
            // A conveyor laid from the origin, heading along x, then turned and moved so its end
            // lands on the meeting place.
            Some((path, laid)) => {
                if !path.iter().all(|&segment| path::sound(segment)) {
                    return Err(format!("`{}`'s path has a segment with wrong values", first.name));
                }
                let laid = path::Laid { origin: path::Pose { heading_degrees: 0.0, ..laid.origin }, ..laid };
                let (start, end) = path::travel_ends(&path, laid);
                let own = if after { start } else { end };
                let turn = meet.heading_degrees - own.heading_degrees;
                let (sin, cos) = turn.to_radians().sin_cos();
                let (dx, dy) = (own.x * cos - own.y * sin, own.x * sin + own.y * cos);
                Placement { position: Position { x: meet.x - dx, y: meet.y - dy, z: meet.z - own.z }, rotation_degrees: turn }
            }
            // A cross conveyor turned so its side faces the way MUs pass through it there, out by
            // an exit side and in by an entry side, and moved so that side's middle is the
            // meeting place.
            None if a_side.is_some() && resolved_a.built_in == "CrossConveyor" => {
                let side = a_side.expect("given");
                let out = if after { meet.heading_degrees + 180.0 } else { meet.heading_degrees };
                let (x, y) = ahead(meet.x, meet.y, out, -side_reach(&resolved_a, side));
                Placement { position: Position { x, y, z: meet.z }, rotation_degrees: out - side_heading(side) }
            }
            None => {
                let reach = if after { length(&resolved_a) / 2.0 } else { -length(&resolved_a) / 2.0 };
                let (x, y) = ahead(meet.x, meet.y, meet.heading_degrees, reach);
                Placement { position: Position { x, y, z: meet.z }, rotation_degrees: meet.heading_degrees }
            }
        };
        let turned = placement.rotation_degrees.rem_euclid(360.0);
        Ok(Placement { rotation_degrees: if turned > 180.0 { turned - 360.0 } else { turned }, ..placement })
    }

    /// The instance at `index` placed where `placement` says, as attaching leaves it in memory:
    /// its position, and its own dimensions turned, from its resolved ones if it had none.
    pub fn place(&mut self, index: usize, placement: Placement) {
        let size = self.resolve(index).and_then(|resolved| resolved.attributes.dimensions);
        let instance = &mut self.instances[index];
        instance.position = Some(placement.position);
        if let Some(mut size) = instance.attributes.dimensions.or(size) {
            size.rotation_degrees = placement.rotation_degrees;
            instance.attributes.dimensions = Some(size);
        }
    }

    /// What a view draws for the conveyor at `index`, with every point relative to where the view
    /// draws its centre (`drawn_position`), so it follows the conveyor wherever the view puts it.
    /// None for anything else, or a path with a segment whose values are wrong.
    pub fn drawing(&self, index: usize) -> Option<path::Drawing> {
        let resolved = self.resolve(index)?;
        let z = self.instances.get(index)?.position.map_or(0.0, |position| position.z);
        let (path, laid) = conveyor_laid(&resolved, Position { x: 0.0, y: 0.0, z })?;
        if !path.iter().all(|&segment| path::sound(segment)) {
            return None;
        }
        let mut drawing = path::drawing(&path, laid, 2.0);
        let (cx, cy) = drawing.bounds.centre();
        for (_, pose) in &mut drawing.points {
            (pose.x, pose.y) = (pose.x - cx, pose.y - cy);
        }
        for label in &mut drawing.labels {
            (label.x, label.y) = (label.x - cx, label.y - cy);
        }
        let bounds = drawing.bounds;
        drawing.bounds = path::Bounds { min_x: bounds.min_x - cx, min_y: bounds.min_y - cy, max_x: bounds.max_x - cx, max_y: bounds.max_y - cy };
        Some(drawing)
    }
}

/// Escapes a key for a JSON Pointer.
pub(crate) fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}
