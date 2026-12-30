//! crabsim's operation catalogue: every capability as an operation with a name, a description, a
//! typed input and a typed output, defined once here. Front-ends, such as the MCP server and the
//! CLI, only translate between their protocol and [`Catalogue::operations`] and
//! [`Catalogue::call`] (ADR 0007). The design, including what the operations may touch, is in
//! `docs/design/operation-catalogue.md`.
//!
//! ```no_run
//! use crabsim_catalogue::{Catalogue, Settings, Source};
//! let catalogue = Catalogue::open(Settings::new("my-models", Source::Cli)).unwrap();
//! let listed = catalogue.call("list_models", serde_json::json!({})).unwrap();
//! ```
//!
//! What crabsim's operations touch: only `.json` model files inside one models folder, and
//! crabsim's own `.crabsim` folder there, which holds the results store. Never crabsim's code,
//! never commands, never the network. The exceptions are the user's: installing Rust, building
//! code, and trying an MCP server the user added for agents (`mcp_servers`).
//!
//! The user works through the UI or the CLI, and only one at a time changes a folder's models: a
//! UI's catalogue holds an OS lock on `.crabsim/user.lock` while it lives, a second UI is refused,
//! and the CLI may only read and run meanwhile (ADR 0011).

pub mod bottleneck;
pub mod commands;
pub mod macros;
mod agreeing;
mod answers;
mod checks;
mod code;
mod code_files;
mod compare;
mod contents;
mod crabsim_file;
mod debug;
mod decisions;
mod defaults;
mod drafts;
mod edit;
mod editing;
mod edits;
mod error;
mod expectations;
mod experiments;
mod findings;
mod export;
mod file_lock;
mod folder;
mod graph;
mod history;
mod jobs;
mod layout_rules;
mod layouts;
mod libraries;
mod library_drafts;
mod library_folders;
mod mcp_servers;
mod mcp_trial;
mod model_files;
mod open_folder;
mod process;
mod profiles;
mod readable_folder;
mod reading;
mod results;
mod run_files;
mod safety_copies;
mod saving;
mod step;
pub mod rust;
mod scenarios;
mod sharing;
mod store;
mod syntax;
mod tables;
mod crablib;
mod draft_classes;
mod draw;
mod drawings;
mod hall_finder;
mod paint;
mod switches;
mod unseen;
mod unsaved;
mod validated;
mod wrong_types;

pub use crate::edits::{change_operations, recorded_call, word_call};
pub use crate::draw::{image_bytes, take_image};
pub use crate::layouts::word_layout_call;
pub use crate::editing::{EDITING_FILE, EDIT_TIMEOUT};
pub use crate::error::{ErrorKind, GROUP_NAMES, ModelProblem, OperationError, group_problems};
pub use crate::history::{HISTORY_BYTES, HISTORY_CHANGES, HISTORY_FILE};
pub use crate::crabsim_file::{is_crabsim_file, make_file, project_place, Looking, FILE_EXTENSION};
pub use crate::open_folder::{make_file_from_folder, models_in_folder, FromFolder};
pub use crate::safety_copies::{safety_copies, SafetyCopy};
pub use crate::folder::{drafts_folder_in, ModelsFolder, CRABSIM_FOLDER, DRAFTS_FOLDER, EXPORTS_FOLDER};
pub use crate::jobs::{observation_seed, RunState, MAX_OBSERVATIONS};
pub use crate::expectations::{expectation_results, ExpectationResults};
pub use crate::findings::Finding;
pub use crate::results::STATISTICS;
pub use crate::run_files::{code_files, is_kept, write_code_file, FILES_FOLDER};
pub use crate::scenarios::{changed_value_words, scenario_words};
pub use crate::libraries::{drafts_of as library_drafts, installed_root as installed_libraries, Kin, BUILT_IN_LIBRARY};
pub use crate::library_folders::{
    AnotherLibrary, CheckLibrariesOutput, CheckedLibrary, FolderLibrary, FolderProblem, LibraryCheck, LibraryFolderView, LibraryFoldersOutput, LibraryLock, ModelUse, LIBRARY_FOLDERS_FILE,
};
pub use crate::defaults::{
    crabsims_skills, example_skills, first_message, header_value, install_skills, skills, users_own, write_defaults, FirstMessage, Installed, Skill, SkillOrigin, AGENTS_FILE, AGENT_FOLDER,
    AGREE_AND_CHECK, COPY_MARK, DEFAULTS_FOLDER, EXAMPLES_FOLDER, FIRST_MESSAGE_FILE, HARNESS_SKILL_FOLDERS, INSTRUCTIONS_LIMIT, SKILLS_FOLDER, SKILL_FILE, SKILL_LIMIT,
};
pub use crate::reading::ReadText;
pub use crate::mcp_servers::{hide_values, MCP_SERVERS_FILE};
pub use crate::profiles::{parse_header, profile, profiles, McpServer, NamedServer, Operations, Profile, ProfileOrigin, DEFAULT_PROFILE, PROFILES_FOLDER};
pub use crate::model_files::{write_format_files, FORMAT_FOLDER, FORMAT_INDEX_FILE, FORMAT_SCHEMA_FILE, FORMAT_TOPICS};
pub use crate::store::{write_results_tables, RESULTS_TABLES_FILE};
pub use crate::unsaved::Unsaved;
pub use crate::store::{Store, QUERY_ROW_LIMIT, STORE_FILE};

/// The git commit this crabsim was built from, `-dirty` with uncommitted changes, or `unknown`
/// outside git. Every run records it.
pub const BUILD: &str = env!("CRABSIM_BUILD");

/// A build of crabsim out of date with its source checkout (issue 228): built from another commit
/// than the checkout is at now, so what it says and does may be old. A harness keeps running
/// whatever binary it was pointed at, and an agent with a shell runs whatever `target` holds, so
/// an old one can go unnoticed: an agent was once told Buffers didn't work, long after they did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutOfDate {
    /// The commit it was built from.
    pub built: String,
    /// The commit its source checkout is at now.
    pub source: String,
}

impl OutOfDate {
    /// Whether this build is out of date with the checkout it was built from, if that is still
    /// there and git can say where it is. Asks git, so a front-end looks once, at startup.
    pub fn now() -> Option<OutOfDate> {
        OutOfDate::of(BUILD, source_commit().as_deref())
    }

    /// Whether a build from `built`, as `BUILD` says it, is out of date with a checkout at
    /// `source`: never when it was built outside git or the checkout can't be found, and not for
    /// uncommitted changes on the commit the checkout is at.
    pub fn of(built: &str, source: Option<&str>) -> Option<OutOfDate> {
        let built = built.trim_end_matches("-dirty");
        let source = source?;
        (built != "unknown" && built != source).then(|| OutOfDate { built: built.to_string(), source: source.to_string() })
    }

    /// What to say, for the program `program`, rebuilt by `rebuild`, such as "This crabsim-mcp is
    /// out of date: it was built from commit abc1234, and its source is now at def5678, so what
    /// it says and does may be old."
    pub fn warning(&self, program: &str) -> String {
        format!(
            "This {program} is out of date: it was built from commit {}, and its source is now at {}, so what it says and does may be old.",
            self.built, self.source
        )
    }
}

/// The commit the source checkout this crabsim was built from is at now, if it is still there.
fn source_commit() -> Option<String> {
    let output = std::process::Command::new("git").args(["-C", env!("CARGO_MANIFEST_DIR"), "rev-parse", "--short=7", "HEAD"]).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

use crate::crabsim_file::CrabsimFile;
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// One thing crabsim can do, with typed input and output. Each is defined once, here, and every
/// front-end offers it.
pub trait Operation {
    /// Snake case, verb first, such as `validate_model`.
    const NAME: &'static str;
    /// What it does, written for an agent deciding whether and how to call it.
    const DESCRIPTION: &'static str;
    /// Whether it only reads, or may change or delete what's there, for a harness deciding
    /// whether to ask the user first.
    const EFFECT: Effect;
    /// Who may call it (spec issue 353, PR E4): every agent, an agent whose profile names it, or
    /// only the user, through the UI or the CLI, such as revoking an agent's claim, which the MCP
    /// server doesn't offer and the catalogue refuses an agent (ADR 0011).
    const AUDIENCE: Audience = Audience::Everyone;
    /// Changes a model file or who may change it, which the CLI is refused while a UI has the folder.
    const CHANGES_MODELS: bool = false;
    /// Whether agents are given its input's field descriptions. False where its description and
    /// a document say it all, so the schema an agent loads stays small (issue 58).
    const FIELD_PROSE: bool = true;
    /// Whether its output holds an image, which a front-end takes out with [`take_image`] and
    /// hands on its own way.
    const GIVES_IMAGE: bool = false;
    /// Always a JSON object.
    type Input: DeserializeOwned + JsonSchema;
    /// Always a JSON object.
    type Output: Serialize + JsonSchema;

    fn run(catalogue: &Catalogue, input: Self::Input) -> Result<Self::Output, OperationError>;

    /// `run`, for a caller that may give up on it, `cancelled` saying whether it has
    /// (`Catalogue::call_cancellable`). Only an operation that waits looks.
    fn run_cancellable(catalogue: &Catalogue, input: Self::Input, cancelled: &dyn Fn() -> bool) -> Result<Self::Output, OperationError> {
        let _ = cancelled;
        Self::run(catalogue, input)
    }
}

/// Who may call an operation (spec issue 353, PR E4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// The user and every agent.
    Everyone,
    /// The user, and an agent whose profile names it: the agreed-lines operations, which an
    /// agent otherwise proposes as a request.
    Profile,
    /// Only the user.
    User,
    /// The user, and every agent while the user has switched it on for agents
    /// (`switch_operation`): `list_libraries` (ADR 0040, spec issue 339, PR A3). Off, a front-end
    /// for agents leaves it out, and the catalogue refuses an agent's call.
    Switched,
}

/// What an operation does to what's already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Changes nothing.
    ReadOnly,
    /// Adds or changes something, but never overwrites or deletes, such as starting a run.
    Additive,
    /// May overwrite or delete what's there, such as writing over a model file.
    Destructive,
}

/// An operation as front-ends see it.
#[derive(Debug, Clone, Serialize)]
pub struct OperationInfo {
    pub name: &'static str,
    pub description: &'static str,
    pub effect: Effect,
    /// Only for the user: a front-end for agents leaves it out.
    pub user_only: bool,
    /// Who may call it: `user_only` is `Audience::User`, and a front-end for agents offers one
    /// given by a profile only to an agent whose profile names it.
    pub audience: Audience,
    /// Its output holds an image ([`take_image`]).
    pub gives_image: bool,
    /// The JSON Schema of its input, always an object.
    pub input_schema: Value,
    /// The same as a front-end for agents gives it (issue 58): without the keywords that tell a
    /// model nothing (`$schema`, `title`, `format`), and without field descriptions unless the
    /// operation gives them (`Operation::FIELD_PROSE`). Not serialised: the CLI's `operations`
    /// gives the whole schema.
    #[serde(skip)]
    pub agent_input_schema: Value,
    /// The JSON Schema of its output, always an object.
    pub output_schema: Value,
}

type Handler = fn(&Catalogue, Value, &dyn Fn() -> bool) -> Result<Value, OperationError>;

struct Entry {
    info: OperationInfo,
    changes_models: bool,
    handler: Handler,
}

fn entry<O: Operation>() -> Entry {
    Entry {
        info: OperationInfo {
            name: O::NAME,
            description: O::DESCRIPTION,
            effect: O::EFFECT,
            user_only: O::AUDIENCE == Audience::User,
            audience: O::AUDIENCE,
            gives_image: O::GIVES_IMAGE,
            input_schema: schema_for::<O::Input>(Nulls::Refuse),
            agent_input_schema: for_agents(schema_for::<O::Input>(Nulls::Refuse), O::FIELD_PROSE),
            output_schema: schema_for::<O::Output>(Nulls::Allow),
        },
        changes_models: O::CHANGES_MODELS,
        handler: |catalogue, input, cancelled| {
            let input: O::Input = serde_json::from_value(input)
                .map_err(|error| OperationError::invalid_input(format!("the input to `{}` doesn't fit: {error}", O::NAME)))?;
            let output = O::run_cancellable(catalogue, input, cancelled)?;
            Ok(serde_json::to_value(output).expect("an operation's output always serialises"))
        },
    }
}

/// Whether a schema lets an optional field be `null`.
#[derive(Clone, Copy, PartialEq)]
enum Nulls {
    /// For inputs: an optional field is left out, as in a model file, whose schema refuses
    /// `null` too, so the two schemas stay the same.
    Refuse,
    /// For outputs, which may hold `null` for a figure that doesn't exist.
    Allow,
}

/// A JSON Schema (draft 2020-12) of `T`, as a front-end publishes it.
fn schema_for<T: JsonSchema>(nulls: Nulls) -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let mut schema = serde_json::to_value(generator.into_root_schema_for::<T>()).expect("a schema always serialises");
    tidy(&mut schema, nulls);
    schema
}

/// Joins the lines of descriptions, which come from wrapped doc comments, and for inputs takes
/// `null` out of every choice of types, as `crabsim_model::schema` does for the model file.
fn tidy(value: &mut Value, nulls: Nulls) {
    match value {
        Value::Object(fields) => {
            if nulls == Nulls::Refuse {
                if let Some(Value::Array(types)) = fields.get_mut("type") {
                    types.retain(|kind| kind != "null");
                    if types.len() == 1 {
                        let only = types.remove(0);
                        fields.insert("type".into(), only);
                    }
                }
                if let Some(Value::Array(choices)) = fields.get_mut("anyOf") {
                    choices.retain(|choice| choice.get("type").is_none_or(|kind| kind != "null"));
                    if choices.len() == 1 {
                        let Value::Object(only) = choices.remove(0) else { unreachable!("a choice is a schema") };
                        fields.remove("anyOf");
                        fields.extend(only);
                    }
                }
                // `#[serde(default)]` on an optional field, which keeps it optional where a schema
                // is written by hand, makes its default `null`, which the input refuses.
                if fields.get("default") == Some(&Value::Null) {
                    fields.remove("default");
                }
            }
            if let Some(Value::String(description)) = fields.get_mut("description") {
                *description = description.replace('\n', " ");
            }
            fields.values_mut().for_each(|value| tidy(value, nulls));
        }
        Value::Array(items) => items.iter_mut().for_each(|value| tidy(value, nulls)),
        _ => {}
    }
}

/// `schema` as an agent is given it: see `OperationInfo::agent_input_schema`.
fn for_agents(mut schema: Value, prose: bool) -> Value {
    strip_for_agents(&mut schema, prose);
    schema
}

/// Takes the keywords out of a schema and every schema inside it, never a field's name, such as
/// export_model's `format` or a change's `description`.
fn strip_for_agents(schema: &mut Value, prose: bool) {
    let Value::Object(fields) = schema else { return };
    for keyword in ["$schema", "title", "format"] {
        fields.remove(keyword);
    }
    if !prose {
        fields.remove("description");
    }
    for (keyword, inner) in fields.iter_mut() {
        match (keyword.as_str(), inner) {
            // Values, not schemas.
            ("const" | "enum" | "default" | "examples" | "required", _) => {}
            // Schemas by name.
            ("properties" | "$defs" | "patternProperties" | "dependentSchemas", Value::Object(named)) => named.values_mut().for_each(|inner| strip_for_agents(inner, prose)),
            (_, Value::Array(schemas)) => schemas.iter_mut().for_each(|inner| strip_for_agents(inner, prose)),
            (_, inner) => strip_for_agents(inner, prose),
        }
    }
}

/// Who started a simulation run, as the results store keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// An agent through the MCP server.
    Mcp,
    /// An agent through the CLI's `call`, known by the name it gives with `--agent`, which is
    /// the same agent from one command to the next.
    CliAgent,
    /// A person through the command line.
    Cli,
    /// A person through the UI, which holds the models folder while it is open.
    Ui,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Mcp => "mcp",
            Source::CliAgent => "cli-agent",
            Source::Cli => "cli",
            Source::Ui => "ui",
        }
    }

    /// The user, through the UI or the CLI, rather than an agent.
    pub fn is_user(self) -> bool {
        !matches!(self, Source::Mcp | Source::CliAgent)
    }
}

/// What an agent through the CLI's key starts with, where an agent over MCP has its process lock.
pub(crate) const CLI_AGENT_PREFIX: &str = "cli:";

/// The file in `.crabsim` a UI holds an OS lock on while it has the models folder open.
pub const USER_LOCK_FILE: &str = "user.lock";

/// How to open a catalogue.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The models folder, or the crabsim file (ADR 0049): everything the operations touch is
    /// inside it.
    pub models: PathBuf,
    /// Who starts the runs, as the results store records it.
    pub source: Source,
    /// How many threads run observations. One per CPU core if left out.
    pub threads: Option<usize>,
    /// How long an agent's claim lasts unused.
    pub edit_timeout: std::time::Duration,
    /// The most changes a model file's history keeps.
    pub history_changes: usize,
    /// The most bytes of model text a model file's history keeps.
    pub history_bytes: u64,
    /// For `Source::CliAgent`, the agent's name, such as `claude-code`: the same name is the same
    /// agent in every command, with its claims, changes and macros.
    pub agent: Option<String>,
    /// crabsim's own folder for the user, where the Rust that builds code is installed
    /// (spec issue 156, PR 3b-2): `CRABSIM_HOME` if set, else `crabsim` in the local data folder.
    pub home: Option<PathBuf>,
}

/// crabsim's own folder for the user when nothing names one.
pub fn default_home() -> PathBuf {
    if let Some(home) = std::env::var_os("CRABSIM_HOME") {
        return PathBuf::from(home);
    }
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("crabsim")
}

impl Settings {
    pub fn new(models: impl Into<PathBuf>, source: Source) -> Settings {
        Settings { models: models.into(), source, threads: None, edit_timeout: EDIT_TIMEOUT, history_changes: HISTORY_CHANGES, history_bytes: HISTORY_BYTES, agent: None, home: None }
    }
}

/// Every operation, on one models folder.
pub struct Catalogue {
    folder: ModelsFolder,
    source: Source,
    /// Opened on first use, so a folder only gets `.crabsim` once something needs the store.
    store: Mutex<Option<Store>>,
    entries: Vec<Entry>,
    jobs: jobs::Jobs,
    edit_timeout: std::time::Duration,
    /// The name an agent's harness gave, shown with its claims.
    client_name: Mutex<String>,
    /// An agent through the CLI's name, which makes it the same agent from command to command.
    agent_name: Option<String>,
    /// For an agent through the CLI, the lock id of the one MCP process of its name holding the
    /// models folder as it opened, whose claims, history and runs it shares (ADR 0033).
    joined: Option<String>,
    /// For the user: changes go through even while an agent holds the right, which keeps it.
    take_over: std::sync::atomic::AtomicBool,
    /// The window's rule for changes: none may leave a problem the model didn't have (spec issue
    /// 353), where an agent's and the CLI's are saved whatever they leave.
    no_new_problems: std::sync::atomic::AtomicBool,
    /// The operations an agent's profile gives it beside everyone's (`Audience::Profile`).
    given: Mutex<Vec<String>>,
    /// A models folder's change history, opened on first use.
    history: Mutex<Option<rusqlite::Connection>>,
    /// The model texts last read, with their models.
    last_read: reading::LastRead,
    /// How many changes and bytes of text a file's history keeps.
    history_limits: (usize, u64),
    /// While a group is open, the group its changes join: none yet until the first is kept.
    group: Mutex<Option<Option<i64>>>,
    /// A UI's hold on the models folder, released when the catalogue is dropped or the process
    /// ends however it does.
    _user_lock: Option<std::fs::File>,
    /// crabsim's own folder for the user, where Rust is installed.
    home: PathBuf,
    /// How an install fetches Rust's archives; tests give their own.
    fetch: Mutex<std::sync::Arc<dyn rust::Fetch>>,
    /// The caller's paused run for debugging user code (spec issue 156, PR 3c).
    debug: Mutex<Option<debug::Session>>,
    /// This process's lock, taken with the store. Last, so it is dropped last: until its jobs have
    /// stopped, no other process may take their runs for interrupted.
    process: std::sync::OnceLock<process::ProcessLock>,
}

impl Catalogue {
    /// crabsim's own folder for the user.
    pub fn home(&self) -> &std::path::Path {
        &self.home
    }

    /// Where the model at `path`'s draft of `library` is, there or not, to compare and to name: in
    /// a crabsim file it is no folder on the disk.
    pub fn draft_folder(&self, path: &str, library: &str) -> PathBuf {
        self.folder.tree().place_of(&libraries::draft_folder(path, library))
    }

    /// Where the model at `path` finds the libraries it uses (ADR 0040): its library drafts, the
    /// folder's own copies, then those installed in crabsim's home, for a front-end that reads a
    /// model itself. Without a path, the copies and the installed ones.
    pub fn library_places(&self, path: Option<&str>) -> crabsim_model::LibraryPlaces {
        libraries::places_for(self, path)
    }

    /// The model file at `path`, whose text is `text`, as far as it can be read with the
    /// libraries it uses, and every problem in it, for a front-end that draws the model. A text
    /// read a moment ago isn't read again.
    pub fn read_text(&self, path: &str, text: &str) -> std::sync::Arc<ReadText> {
        libraries::read(self, Some(path), text)
    }

    /// The first message an agent is given on this folder (ADR 0035): crabsim's, with the user's
    /// `agents.md` from this folder's `agent/` or the user's crabsim folder's.
    pub fn first_message(&self) -> FirstMessage {
        FirstMessage::find(self.texts_for_agents(), &self.home)
    }

    /// The first message an agent working with `profile` is given on this folder.
    pub fn first_message_of(&self, profile: &Profile) -> FirstMessage {
        profile.first_message(self.texts_for_agents(), &self.home)
    }

    /// The project's own texts for agents, `agent/` in what is given: a crabsim file's are those
    /// the user said yes to, on the disk in its work folder (spec issue 478 F7).
    fn texts_for_agents(&self) -> crabsim_model::TreeFolder {
        self.folder.file().map_or_else(|| self.folder.tree().clone(), |file| unseen::texts_on_disk(file))
    }

    /// How many texts for agents its crabsim file brings that no agent gets before the user looked
    /// at them and said yes (`list_unseen`).
    pub fn texts_waiting(&self) -> usize {
        self.folder.file().map_or(0, |file| unseen::texts_waiting(file))
    }

    /// The skills an agent on this folder can have (ADR 0035): crabsim's, replaced by the user's
    /// of the same name in their crabsim folder's `agent/skills/`, and those by this folder's.
    pub fn skills(&self) -> Vec<Skill> {
        crate::defaults::skills(self.texts_for_agents(), &self.home)
    }

    /// The agent profiles on this folder (ADR 0035): crabsim's first, replaced by the user's of the
    /// same name in their crabsim folder's `agent/profiles/`, and those by this folder's.
    pub fn profiles(&self) -> Vec<Profile> {
        crate::profiles::profiles(self.texts_for_agents(), &self.home)
    }

    /// The profile named `name` on this folder, if there is one.
    pub fn profile(&self, name: &str) -> Option<Profile> {
        crate::profiles::profile(self.texts_for_agents(), &self.home, name)
    }

    /// Fetches Rust's archives with `fetch` from now on, for tests.
    pub fn set_fetch(&self, fetch: std::sync::Arc<dyn rust::Fetch>) {
        *self.fetch.lock().expect("fetch lock") = fetch;
    }

    pub(crate) fn debugging(&self) -> std::sync::MutexGuard<'_, Option<debug::Session>> {
        self.debug.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn fetcher(&self) -> std::sync::Arc<dyn rust::Fetch> {
        self.fetch.lock().expect("fetch lock").clone()
    }

    /// The catalogue on a models folder. Refused if the folder can't be opened or holds source
    /// code: see [`ModelsFolder::open`]. A UI's catalogue holds the folder, and is refused with
    /// `folder_in_use` if another UI already does.
    pub fn open(settings: Settings) -> Result<Catalogue, OperationError> {
        let agent_name = match (settings.source, settings.agent.as_deref().map(str::trim)) {
            (Source::CliAgent, Some(name)) if !name.is_empty() => Some(name.to_string()),
            (Source::CliAgent, _) => return Err(OperationError::invalid_input("an agent through the CLI gives its name, such as `--agent claude-code`")),
            _ => None,
        };
        let home = settings.home.unwrap_or_else(default_home);
        let folder = match settings.models.is_file() || is_crabsim_file(&settings.models) {
            true => ModelsFolder::in_file(CrabsimFile::open(&settings.models, &home)?)?,
            false => ModelsFolder::open(&settings.models)?,
        };
        // A folder crabsim opened before has its phase 4 code read in as libraries, once.
        let older = folder.file().is_none() && folder.crabsim_folder().is_dir();
        let user_lock = if settings.source == Source::Ui { Some(hold_folder(&folder)?) } else { None };
        if let Some(name) = &agent_name {
            let _ = std::fs::create_dir_all(folder.drafts_folder(name));
        }
        // The one MCP process of the same name is the same agent; with none or several, the CLI
        // agent is `cli:<name>` (ADR 0033).
        let joined = agent_name.as_deref().and_then(|name| match process::agents_named(&folder.crabsim_folder(), name).as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        });
        // A CLI agent that is an MCP process's agent has what its profile gives it.
        let given = joined.as_deref().map(|id| process::given_to(&folder.crabsim_folder(), id)).unwrap_or_default();
        let threads = settings.threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |cores| cores.get()));
        let jobs = jobs::Jobs::new(folder.store_at(), threads);
        let catalogue = Catalogue {
            folder,
            source: settings.source,
            store: Mutex::new(None),
            entries: model_files::entries(),
            jobs,
            edit_timeout: settings.edit_timeout,
            client_name: Mutex::new(agent_name.clone().unwrap_or_else(|| "an agent".to_string())),
            agent_name,
            joined,
            take_over: std::sync::atomic::AtomicBool::new(false),
            no_new_problems: std::sync::atomic::AtomicBool::new(settings.source == Source::Ui),
            given: Mutex::new(given),
            history: Mutex::new(None),
            history_limits: (settings.history_changes, settings.history_bytes),
            group: Mutex::new(None),
            last_read: reading::LastRead::default(),
            _user_lock: user_lock,
            process: std::sync::OnceLock::new(),
            debug: Mutex::new(None),
            home,
            fetch: Mutex::new(std::sync::Arc::new(rust::Https::default())),
        };
        libraries::read_in(&catalogue, older);
        Ok(catalogue)
    }

    /// Every operation, with its description and schemas, without a models folder, as
    /// `crabsim operations` lists them.
    pub fn all_operations() -> Vec<OperationInfo> {
        model_files::entries().into_iter().map(|entry| entry.info).collect()
    }

    /// Every operation, with its description and schemas.
    pub fn operations(&self) -> impl Iterator<Item = &OperationInfo> {
        self.entries.iter().map(|entry| &entry.info)
    }

    /// Runs the operation called `name` on `input`, a JSON object, giving its output as JSON.
    pub fn call(&self, name: &str, input: Value) -> Result<Value, OperationError> {
        self.call_cancellable(name, input, &|| false)
    }

    /// `call`, for a caller that may give up on it before it ends, such as an MCP client
    /// cancelling a tool call: `cancelled` says whether it has. An operation that waits
    /// (`wait_for_answer`) then ends at once, giving nothing, refused as `cancelled`, so what it
    /// would have given comes with the next call; the others run to their end.
    pub fn call_cancellable(&self, name: &str, input: Value, cancelled: &dyn Fn() -> bool) -> Result<Value, OperationError> {
        let entry = self.entries.iter().find(|entry| entry.info.name == name).ok_or_else(|| {
            let names: Vec<_> = self.operations().map(|operation| operation.name).collect();
            OperationError::invalid_input(format!("no operation is called `{name}`. There are: {}", names.join(", ")))
        })?;
        if entry.info.user_only && !self.source.is_user() {
            return Err(OperationError::invalid_input(format!("`{name}` is only for the user, through the UI or the CLI")));
        }
        if entry.info.audience == Audience::Switched && !self.source.is_user() && !self.switched_on(name) {
            return Err(OperationError::new(ErrorKind::NotAllowed, format!("`{name}` is switched off for agents: only the user switches it on, in Settings")));
        }
        if entry.info.audience == Audience::Profile && !self.source.is_user() && !self.given.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().any(|given| given == name) {
            return Err(OperationError::new(
                ErrorKind::NotAllowed,
                format!("`{name}` is for an agent whose profile names it, and yours doesn't: propose the change as a request the user answers{}", edits::instead(name, &input).map(|call| format!(", instead: add_request {call}")).unwrap_or_else(|| " (add_request)".to_string())),
            ));
        }
        if entry.changes_models && self.source == Source::Cli && window_holds(&self.folder.crabsim_folder()) {
            return Err(OperationError::new(
                ErrorKind::FolderInUse,
                format!("a crabsim window has this models folder open, so `{name}` is refused here: change models and who edits them in the window. Reading and running work here"),
            ));
        }
        if entry.changes_models && let Some(looking) = self.looking() {
            return Err(OperationError::new(ErrorKind::OnlyLooking, looking.refusal(&format!("`{name}` is refused"))));
        }
        // An agent gets alike problems grouped unless it asks for them in `full` (spec issue 258).
        let grouping = !self.source.is_user() && input.get("full") != Some(&Value::Bool(true));
        (entry.handler)(self, input, cancelled).map_err(|mut error| {
            if grouping && !error.problems.is_empty() {
                let (problems, any) = group_problems(std::mem::take(&mut error.problems));
                error.problems = problems;
                if any {
                    error.message = format!("{}. {}", error.message, error::GROUPED);
                }
            }
            error
        })
    }

    /// The name an agent's harness gave when it connected, such as `claude-code`, which the edit
    /// queue shows the user.
    /// It also makes the agent's drafts folder (spec issue 251).
    pub fn set_client_name(&self, name: &str) {
        let mut client_name = self.client_name.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *client_name != name && !self.source.is_user() {
            let _ = std::fs::create_dir_all(self.folder.drafts_folder(name));
            // So the CLI in this agent's shell finds this process as the same agent (ADR 0033).
            if self.source == Source::Mcp
                && let Ok(id) = self.process_lock()
            {
                process::note_agent(&self.folder.crabsim_folder(), id, name);
            }
        }
        *client_name = name.to_string();
    }

    /// The agent's drafts folder, `.crabsim/drafts/<its name>/`, from which `write_model`,
    /// the change operations and `run_commands` load a `file`: `None` for the user, who has none. Agents
    /// of the same name share one, as they share a name (ADR 0033).
    pub fn drafts_folder(&self) -> Option<PathBuf> {
        self.drafts_agent().map(|agent| self.folder.drafts_folder(&agent))
    }

    /// The name the agent's drafts folder is named by, `None` for the user.
    pub(crate) fn drafts_agent(&self) -> Option<String> {
        (!self.source.is_user()).then(|| self.client_name())
    }

    /// For the user only: lets the following changes go through while an agent holds the editor
    /// right, which the agent keeps, as the CLI's `--take-over` does for one command. An agent's
    /// catalogue ignores it.
    pub fn set_take_over(&self, on: bool) {
        self.take_over.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether the user's changes must leave no problem the model didn't have (ADR 0041, spec
    /// issue 353, Q1): on from the start for the window (`Source::Ui`), so a typing mistake
    /// can't stop a model from running; set here for a test of the window's rule. Otherwise the new change operations and run_commands save the model
    /// whatever problems it has after them, as an agent's are.
    pub fn set_no_new_problems(&self, on: bool) {
        self.no_new_problems.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether `set_no_new_problems` is on.
    pub fn no_new_problems(&self) -> bool {
        self.no_new_problems.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How the change operations and run_commands treat problems they leave.
    pub(crate) fn change_rule(&self) -> edit::Rule {
        match self.source.is_user() && self.no_new_problems.load(std::sync::atomic::Ordering::Relaxed) {
            true => edit::Rule::NoNewProblems,
            false => edit::Rule::SaveAny,
        }
    }

    /// Gives an agent the operations its profile names that are only for those named
    /// (`Audience::Profile`), as the MCP server does when it starts on a profile.
    pub fn give_operations(&self, names: &[String]) {
        let mut given = self.given.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *given = names.iter().filter(|name| Catalogue::all_operations().iter().any(|operation| operation.name == name.as_str() && operation.audience == Audience::Profile)).cloned().collect();
        // So the CLI in this agent's shell, the same agent, has them too.
        if self.source == Source::Mcp
            && let Ok(id) = self.process_lock()
        {
            process::note_given(&self.folder.crabsim_folder(), id, &given);
        }
    }

    /// Whether the user has switched the operation `name` on for agents (`Audience::Switched`),
    /// for every models folder: a file in crabsim's home, `switched-on/<name>`.
    pub fn switched_on(&self, name: &str) -> bool {
        switches::is_on(&self.home, name)
    }

    /// Whether the agent has been given `name` by its profile.
    pub(crate) fn given(&self, name: &str) -> bool {
        self.source.is_user() || self.given.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().any(|given| given == name)
    }

    pub(crate) fn take_over(&self) -> bool {
        self.source.is_user() && self.take_over.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn client_name(&self) -> String {
        self.client_name.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub(crate) fn edit_timeout(&self) -> std::time::Duration {
        self.edit_timeout
    }

    /// For an agent through the CLI, the lock id of the MCP process it is one agent with, if any
    /// (ADR 0033).
    pub fn joined_process(&self) -> Option<&str> {
        self.joined.as_deref()
    }

    /// Who this catalogue is as an agent, for claims, the change history and macros: its process
    /// lock's id over MCP, where one process is one agent, or `cli:<name>` through the CLI, where
    /// each command is a process of its own. `None` for the user.
    pub(crate) fn agent_key(&self) -> Result<Option<String>, OperationError> {
        Ok(match (self.source, &self.agent_name) {
            (Source::CliAgent, _) if self.joined.is_some() => self.joined.clone(),
            (Source::CliAgent, Some(name)) => Some(format!("{CLI_AGENT_PREFIX}{name}")),
            (Source::Mcp, _) => Some(self.process_lock()?.to_string()),
            _ => None,
        })
    }

    /// Who this catalogue is as an agent, as `agent_key` says, without taking a process lock: an
    /// agent over MCP that hasn't taken one has claimed nothing in this process.
    pub(crate) fn known_agent_key(&self) -> Option<String> {
        match (self.source, &self.agent_name) {
            (Source::CliAgent, _) if self.joined.is_some() => self.joined.clone(),
            (Source::CliAgent, Some(name)) => Some(format!("{CLI_AGENT_PREFIX}{name}")),
            (Source::Mcp, _) => self.process.get().map(|lock| lock.id().to_string()),
            _ => None,
        }
    }

    /// This process's lock id, taking the lock on first use.
    pub(crate) fn process_lock(&self) -> Result<&str, OperationError> {
        if let Some(lock) = self.process.get() {
            return Ok(lock.id());
        }
        let lock = process::ProcessLock::acquire(&self.folder.crabsim_folder())
            .map_err(|error| OperationError::run_error(format!("this process's lock in `.crabsim` can't be made: {error}")))?;
        Ok(self.process.get_or_init(|| lock).id())
    }

    /// Why its crabsim file is only looked at, if it is.
    pub fn looking(&self) -> Option<&Looking> {
        self.folder.file().and_then(|file| file.looking())
    }

    pub fn folder(&self) -> &ModelsFolder {
        &self.folder
    }

    pub fn source(&self) -> Source {
        self.source
    }

    pub(crate) fn jobs(&self) -> &jobs::Jobs {
        &self.jobs
    }

    /// Waits until every run this catalogue started has ended: a run lives in the process that
    /// started it, so a command that exits sooner would cancel it.
    pub fn wait_for_runs(&self) {
        self.jobs.wait_all();
    }

    /// Whether a run this catalogue started is still queued or running.
    pub fn runs_going(&self) -> bool {
        self.jobs.any_going()
    }

    /// The state of a run this process is running, if it is one.
    pub(crate) fn jobs_status(&self, id: &str) -> Option<RunState> {
        self.jobs.state(id)
    }

    /// The results store, created on first use. Opening it also takes this process's lock and
    /// marks interrupted the runs of processes that have ended.
    pub(crate) fn store(&self) -> Result<StoreGuard<'_>, OperationError> {
        let mut store = self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if store.is_none() {
            let crabsim_folder = self.folder.crabsim_folder();
            let opened = self.store_at().open()?;
            let id = self.process_lock()?;
            process::tidy(&crabsim_folder, id);
            opened.sweep(&crabsim_folder, id)?;
            *store = Some(opened);
        }
        Ok(StoreGuard(store))
    }

    fn store_at(&self) -> store::StoreAt {
        self.folder.store_at()
    }

    /// This process's lock id, as runs record it. Only once the store is open.
    pub(crate) fn process_id(&self) -> &str {
        self.process.get().map_or("", process::ProcessLock::id)
    }

    /// The results store, after marking interrupted the runs of processes that have ended.
    pub(crate) fn swept_store(&self) -> Result<StoreGuard<'_>, OperationError> {
        let store = self.store()?;
        store.sweep(&self.folder.crabsim_folder(), self.process_id())?;
        Ok(store)
    }
}

/// Takes the models folder for a UI: an OS lock on `.crabsim/user.lock`, released however the
/// process ends.
fn hold_folder(folder: &ModelsFolder) -> Result<std::fs::File, OperationError> {
    let crabsim = folder.crabsim_folder();
    let fail = |error: std::io::Error| OperationError::run_error(format!("the models folder can't be held for this window: {error}"));
    std::fs::create_dir_all(&crabsim).map_err(fail)?;
    let file = std::fs::File::options().create(true).truncate(false).write(true).open(crabsim.join(USER_LOCK_FILE)).map_err(fail)?;
    // Whoever asks whether a window has it holds the lock for a moment too.
    let mut held = file.try_lock();
    for _ in 0..10 {
        if !matches!(held, Err(std::fs::TryLockError::WouldBlock)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        held = file.try_lock();
    }
    match held {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(OperationError::new(
            ErrorKind::FolderInUse,
            "another crabsim window has this models folder open. Open a copy of the folder to work on a variant",
        )),
        Err(std::fs::TryLockError::Error(error)) => Err(fail(error)),
    }
}

/// crabsim's folder for the crabsim file at `file`, in its `home`, if a window of this user has the
/// file open on this computer: where another front-end leaves word for that window.
pub fn window_on(file: &std::path::Path, home: &std::path::Path) -> Option<PathBuf> {
    let work = crabsim_file::work_folder(home, &std::fs::canonicalize(file).ok()?);
    // Whoever asks holds the lock for a moment too: a yes counts once it lasts.
    for _ in 0..5 {
        if !window_holds(&work) {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    window_holds(&work).then_some(work)
}

/// Whether a UI has the models folder open. If the lock can't be tested, no UI counts as holding
/// it, so the CLI is never refused by mistake.
pub(crate) fn window_holds(crabsim_folder: &std::path::Path) -> bool {
    let Ok(file) = std::fs::File::options().write(true).open(crabsim_folder.join(USER_LOCK_FILE)) else {
        return false;
    };
    matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

/// The results store, held for one operation.
pub(crate) struct StoreGuard<'a>(MutexGuard<'a, Option<Store>>);

impl std::ops::Deref for StoreGuard<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        self.0.as_ref().expect("opened before handing out")
    }
}

impl std::ops::DerefMut for StoreGuard<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        self.0.as_mut().expect("opened before handing out")
    }
}
