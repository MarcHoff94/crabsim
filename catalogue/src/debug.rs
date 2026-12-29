//! Debugging user code for agents (spec issue 156, PRs 3c-1 and 3c-2): a paused run per agent
//! that stops just before a hook is called, or at a line of a module's sources. `debug_start`
//! builds it, from a model file and a seed or a stored run's observation, and runs to the first
//! stop; `debug_continue` and `debug_step` go on; `debug_try` calls another function, or the same
//! one with other values, at a stop before a call, on a copy; `debug_stop` ends it. At each stop
//! the answer shows the situation and the call: before a call, what the call does, worked out on
//! a copy of the run, so the run itself goes on exactly as it would have; at a line, the lines
//! around it, the call stack and the variables. Nothing is stored.
//!
//! The run lives on a thread of its own, since a stop at a line is inside the call, with the code
//! on the stack: each operation sends that thread a command and waits for its answer. It ends with
//! the catalogue, so the process, or after `IDLE` unused. Modules are run from a build with debug
//! information: their `.wasm` if it has it, else for a model's own modules and libraries a build of
//! their sources, made once each changes (`rust::build_for_debugging`).

use crate::error::OperationError;
use crate::jobs::{observation_seed, run_number};
use crate::run_files::SharedFiles;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim::time::{format_time_exact, parse_time};
use crabsim::{Breakpoint, CallKind, Decision, HookCall, HookFunction, HookPoint, HookRun, RunError, SimTime, SimulationRun};
use crabsim_model::crabsim_code::debug::{CodeLine, Debugger, Debugging, LineStop, Resume};
use crabsim_model::crabsim_code::{Code, Library, Options};
use crabsim_model::{CodeUse, DecisionNames, Model};
use rusqlite::OptionalExtension;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<DebugStart>(), entry::<DebugContinue>(), entry::<DebugStep>(), entry::<DebugTry>(), entry::<DebugStop>()]
}

/// How long a paused run lasts unused.
pub const IDLE: Duration = Duration::from_secs(10 * 60);

/// The most log lines an answer gives, the latest.
const LOG_GIVEN: usize = 20;

/// The most MUs named for an object.
const MUS_GIVEN: usize = 10;

/// The log lines a debugged run keeps between stops.
const LOG_KEPT: usize = 1_000;

/// The fuel a call of a debugged run may burn: a build with debug information runs many more
/// instructions than the build runs use.
const DEBUG_FUEL: u64 = 100 * crabsim_model::crabsim_code::DEFAULT_FUEL_PER_CALL;

/// The lines of source shown before and after a stop's line.
const AROUND: u32 = 3;

/// One agent's paused run: the way to the thread it lives on.
pub(crate) struct Session {
    commands: Sender<Command>,
    replies: Receiver<Reply>,
    used: Instant,
}

/// What an operation asks of the paused run.
enum Command {
    Continue { breakpoints: Option<Vec<BreakpointInput>>, objects: Option<Vec<String>> },
    Step { into: bool, objects: Option<Vec<String>> },
    Try { function: Option<String>, with: serde_json::Map<String, serde_json::Value> },
    Stop,
}

enum Reply {
    Stop(Box<Result<StopOutput, OperationError>>),
    Tried(Result<Outcome, OperationError>),
    Stopped,
}

impl Session {
    /// Sends a command and waits for the run's answer.
    fn ask(&mut self, command: Command) -> Result<Reply, OperationError> {
        self.used = Instant::now();
        self.commands.send(command).map_err(|_| ended())?;
        self.replies.recv().map_err(|_| ended())
    }
}

fn ended() -> OperationError {
    OperationError::not_found("the paused run has ended: start again with debug_start")
}

/// What the run's thread and its stops at lines share.
struct Shared {
    path: String,
    model: Model,
    names: DecisionNames,
    /// The run's hook functions by name, each binding of one.
    functions: Vec<(HookFunction, String)>,
    /// Each module's crate folder, where its sources are.
    sources: Vec<(String, PathBuf)>,
    commands: Mutex<Receiver<Command>>,
    replies: Sender<Reply>,
    /// The instances to show besides the call's, as last asked.
    asked: Mutex<Vec<u32>>,
    /// The breakpoints as last given.
    breakpoints: Mutex<Vec<BreakpointInput>>,
    /// Notes for the next answer, such as a breakpoint moved to the next line with code.
    notes: Mutex<Vec<String>>,
    /// Whether debug_stop ended the run inside a call.
    stopped: Mutex<bool>,
}

/// The paused run itself, on its own thread.
struct Runner {
    shared: Arc<Shared>,
    debugging: Arc<Debugging>,
    run: SimulationRun,
    /// Where statistics are cleared, for a stored run's warm-up, until they are.
    warm_up: Option<SimTime>,
    end: SimTime,
    /// Why it can't go on, once it can't.
    ended: Option<String>,
}

// Where the run stops, as `debug_start` describes it.
#[derive(Deserialize, Serialize, JsonSchema, Clone, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct BreakpointInput {
    /// A line of a module's sources, with `file` (`src/lib.rs` by default) and `module`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<String>,
    /// An on_change row's, such as `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute: Option<String>,
    /// Counted from when breakpoints were set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

pub struct DebugStart;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebugStartInput {
    /// The model file, or give `run`.
    pub path: Option<String>,
    pub seed: Option<u64>,
    pub deterministic: Option<bool>,
    /// A stored run, such as `run-3`, reproduced exactly.
    pub run: Option<String>,
    pub observation: Option<u32>,
    /// Where it ends: 1d, or the run's end.
    pub to: Option<String>,
    pub breakpoints: Option<Vec<BreakpointInput>>,
    /// Instances to show too.
    pub objects: Option<Vec<String>>,
}

pub struct DebugContinue;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebugContinueInput {
    /// As debug_start's.
    pub breakpoints: Option<Vec<serde_json::Value>>,
    pub objects: Option<Vec<String>>,
}

pub struct DebugStep;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebugStepInput {
    pub into: Option<bool>,
    pub objects: Option<Vec<String>>,
}

pub struct DebugTry;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebugTryInput {
    /// `<module>.<function>` to call instead; the stopped call's own if left out.
    pub function: Option<String>,
    /// Its parameters' values, as a hook's `with`.
    pub with: Option<serde_json::Map<String, serde_json::Value>>,
}

pub struct DebugStop;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebugStopInput {}

#[derive(Serialize, JsonSchema)]
pub struct DebugStopOutput {
    /// Whether there was a paused run to end.
    pub stopped: bool,
}

/// Where the run stands.
#[derive(Serialize, JsonSchema)]
pub struct StopOutput {
    pub model: String,
    /// Simulated time since Init.
    pub time: String,
    /// The call the run stopped just before, or in: left out once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<CallOutput>,
    /// Where in the call it stopped, at a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<LineOutput>,
    /// What that call does, made on a copy of the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// Why the run went no further: its end or a run error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    /// The call's object, its neighbours, and those asked for.
    pub objects: Vec<ObjectOutput>,
    /// The latest lines code logged since the last stop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A stop at a line of a module's sources.
#[derive(Serialize, JsonSchema)]
pub struct LineOutput {
    pub module: String,
    /// `src/lib.rs:12`.
    pub at: String,
    /// The lines around it, numbered, `>` marking its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<String>,
    /// The module's own functions on the stack, innermost first.
    pub stack: Vec<String>,
    /// `name: type = value`.
    pub variables: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CallOutput {
    /// `<module>.<function>`.
    pub function: String,
    /// `on_entry`, `on_exit`, `distribution`, `process_time`, `on_change` or `timer`.
    pub hook: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    /// For a hook on entry or exit: `front`, `booking_point` or `rear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// For a hook on exit: where the MU went.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mu: Option<MuOutput>,
    /// For a timer: the number it was started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<u32>,
    /// For an observer: what changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<ChangedOutput>,
}

/// What changed, for an observer: its row's attribute, from what to what.
#[derive(Serialize, JsonSchema)]
pub struct ChangedOutput {
    /// The row's attribute: `state`, a state such as `failed`, `mus`, `process_time` or one
    /// of the user's own, the object's or the MU's.
    pub attribute: String,
    /// The old and new value, as the attribute is written: a state by its name, true or false,
    /// `mus` as a count, a time as times are written.
    pub old: String,
    pub new: String,
}

#[derive(Serialize, JsonSchema)]
pub struct MuOutput {
    pub id: u32,
    pub class: String,
    /// Where it goes next by its plan, if anywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// What a call did.
#[derive(Serialize, JsonSchema, Default)]
pub struct Outcome {
    pub function: String,
    /// A distribution's answer, or the process time a process time by code gave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// What it read, with what it found.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
    /// What it did, each refusal with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<String>,
    /// WebAssembly instructions it burnt.
    pub fuel: u64,
    pub wall_ms: f64,
    /// How it failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ObjectOutput {
    pub name: String,
    /// `call`, `successor`, `predecessor` or `asked`.
    pub role: String,
    pub state: String,
    /// How many MUs it holds, and the first of them.
    pub holds: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mus: Vec<u32>,
    /// Work left on the MU in work, for a Station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_left: Option<String>,
}

const START: &str = "Debugs user code: a run paused before a hook call or at a line of code, ended by debug_stop or 10 min unused. A breakpoint narrows calls by `function`, `object`, `hook` (on_entry, on_exit, distribution, process_time, on_change, timer), an on_change row's `attribute`, nth `call` or first `after` a time (`{}`: every call), or is a `line` of a `file` (src/lib.rs) of a `module`. A stop before a call gives the call, objects near it and its `outcome` on a copy; at a line, the source around it, stack and variables. Own code: claim holder only.";

impl Operation for DebugStart {
    const NAME: &'static str = "debug_start";
    const DESCRIPTION: &'static str = START;
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugStartInput;
    type Output = StopOutput;

    fn run(catalogue: &Catalogue, input: DebugStartInput) -> Result<StopOutput, OperationError> {
        let mut notes = Vec::new();
        let (path, model, seed, deterministic, warm_up, end, files) = match (&input.path, &input.run) {
            (Some(path), None) => {
                if input.observation.is_some() {
                    return Err(OperationError::invalid_input("`observation` goes with `run`"));
                }
                let (_, text) = crate::model_files::read_file(catalogue, path)?;
                if let Ok(model) = crate::libraries::load(catalogue, Some(path), &text) {
                    own_code(catalogue, path, &model)?;
                }
                let prepared = crate::jobs::prepare(catalogue, path, &text)?;
                let end = time("to", input.to.as_deref())?.unwrap_or(SimTime::from_secs(86_400));
                (path.clone(), prepared.model, input.seed.unwrap_or(0), input.deterministic.unwrap_or(false), None, end, SharedFiles::new(catalogue.folder()).files.clone())
            }
            (None, Some(id)) => {
                if input.seed.is_some() || input.deterministic.is_some() {
                    return Err(OperationError::invalid_input("a stored run has its own `seed` and `deterministic`"));
                }
                let number = run_number(id)?;
                let (model_text, seed, length, warm_up, observations, deterministic, model_path) = {
                    let store = catalogue.store()?;
                    store
                        .connection()
                        .query_row("SELECT model_text, seed, length_s, warm_up_s, observations, deterministic, model_path FROM runs WHERE number = ?1", [number], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, f64>(2)?, row.get::<_, f64>(3)?, row.get::<_, u32>(4)?, row.get::<_, bool>(5)?, row.get::<_, String>(6)?))
                        })
                        .optional()?
                        .ok_or_else(|| OperationError::not_found(format!("there is no run `{id}` in the results store")))?
                };
                let observation = input.observation.unwrap_or(1);
                if observation == 0 || observation > observations {
                    return Err(OperationError::invalid_input(format!("`{id}` has observations 1 to {observations}, not {observation}")));
                }
                crate::libraries::same_drafts(catalogue, catalogue.store()?.connection(), id, &model_path)?;
                let model = crate::libraries::load(catalogue, Some(&model_path), &model_text).map_err(|problems| OperationError::invalid_model(&format!("`{id}`'s model"), &problems))?;
                own_code(catalogue, &model_path, &model)?;
                notes.push("The run's model runs with its code as it is in `code/` now.".to_string());
                let seed: u64 = seed.parse().map_err(|_| OperationError::invalid_input(format!("`{id}`'s seed `{seed}` isn't a number")))?;
                let warm_up = SimTime::from_secs_f64(warm_up);
                let end = warm_up + SimTime::from_secs_f64(length);
                let end = time("to", input.to.as_deref())?.map_or(end, |to| to.min(end));
                (model_path, model, observation_seed(seed, observation), deterministic, Some(warm_up).filter(|&at| at > SimTime::ZERO), end, crate::run_files::read_by(catalogue, id)?.0)
            }
            _ => return Err(OperationError::invalid_input("give either `path` or `run`")),
        };
        if !model.has_code() {
            return Err(OperationError::invalid_input(format!("`{path}` calls no user code, so there is nothing to stop at")));
        }
        // The code, built with debug information where it can be, so it can stop at lines.
        let (library, problems) = model.load_code(catalogue.folder().root(), Some(&path));
        if !problems.is_empty() {
            return Err(OperationError::invalid_model(&format!("`{path}` with the code in `code/` now"), &problems));
        }
        let (library, sources) = debug_library(catalogue, &path, &model, &library, &mut notes)?;
        let options = Options { keep_log: LOG_KEPT, fuel_per_call: DEBUG_FUEL, ..Options::default() };
        let mut description = model
            .to_description_with_code(Arc::new(library), options)
            .map_err(|problems| OperationError::invalid_model(&format!("`{path}` with the code in `code/` now"), &problems))?;
        // What code writes while debugging goes nowhere.
        description.set_files(files);
        let mut run = if deterministic { description.build_deterministic(seed) } else { description.build(seed) };
        run.init().map_err(|error| OperationError::run_error(format!("Init failed: {error}")))?;
        run.set_break_before(true);
        let functions = run.hooks().map(|hooks| (0..).map_while(|function: HookFunction| hooks.function_name(function).map(|name| (function, name))).collect()).unwrap_or_default();
        let (command_sender, commands) = channel();
        let (replies, reply_receiver) = channel();
        let shared = Arc::new(Shared {
            path,
            names: model.decision_names(),
            model,
            functions,
            sources,
            commands: Mutex::new(commands),
            replies,
            asked: Mutex::new(Vec::new()),
            breakpoints: Mutex::new(Vec::new()),
            notes: Mutex::new(notes),
            stopped: Mutex::new(false),
        });
        shared.set_asked(input.objects)?;
        let code = code_of(&mut run)?;
        let debugging = Debugging::new(code.library(), Box::new(LineStops(shared.clone())));
        code.debug_with(debugging.clone());
        let mut runner = Runner { shared, debugging, run, warm_up, end, ended: None };
        runner.set_breakpoints(input.breakpoints.unwrap_or_else(|| vec![BreakpointInput::default()]))?;
        std::thread::Builder::new()
            .name("crabsim debug".to_string())
            .spawn(move || runner.serve())
            .map_err(|error| OperationError::run_error(format!("the paused run's thread can't start: {error}")))?;
        let session = Session { commands: command_sender, replies: reply_receiver, used: Instant::now() };
        let first = session.replies.recv().map_err(|_| ended())?;
        *catalogue.debugging() = Some(session);
        match first {
            Reply::Stop(output) => *output,
            _ => Err(ended()),
        }
    }
}

impl Operation for DebugContinue {
    const FIELD_PROSE: bool = false;
    const NAME: &'static str = "debug_continue";
    const DESCRIPTION: &'static str = "Runs the paused run to its next stop; `breakpoints` replaces those set (`[]`: to the end). Answers as debug_start.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugContinueInput;
    type Output = StopOutput;

    fn run(catalogue: &Catalogue, input: DebugContinueInput) -> Result<StopOutput, OperationError> {
        let breakpoints = input
            .breakpoints
            .map(|breakpoints| {
                breakpoints
                    .into_iter()
                    .map(|breakpoint| serde_json::from_value(breakpoint).map_err(|error| OperationError::invalid_input(format!("a breakpoint has `function`, `object`, `hook`, `call` and `after`, or `line`, `file` and `module`: {error}"))))
                    .collect::<Result<Vec<BreakpointInput>, _>>()
            })
            .transpose()?;
        with_session(catalogue, |session| stop_of(session.ask(Command::Continue { breakpoints, objects: input.objects })?))
    }
}

impl Operation for DebugStep {
    const FIELD_PROSE: bool = false;
    const NAME: &'static str = "debug_step";
    const DESCRIPTION: &'static str = "At a line: on to the next line, `into` calls too. Before a call: into its first line, or the next call for a module without debug information.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugStepInput;
    type Output = StopOutput;

    fn run(catalogue: &Catalogue, input: DebugStepInput) -> Result<StopOutput, OperationError> {
        with_session(catalogue, |session| stop_of(session.ask(Command::Step { into: input.into.unwrap_or(false), objects: input.objects })?))
    }
}

impl Operation for DebugTry {
    const FIELD_PROSE: bool = false;
    const NAME: &'static str = "debug_try";
    const DESCRIPTION: &'static str = "At a stop before a call, makes it as another `function` (`module.fn`) or with other `with` values, on a copy: neither run nor model changes.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugTryInput;
    type Output = Outcome;

    fn run(catalogue: &Catalogue, input: DebugTryInput) -> Result<Outcome, OperationError> {
        with_session(catalogue, |session| match session.ask(Command::Try { function: input.function, with: input.with.unwrap_or_default() })? {
            Reply::Tried(outcome) => outcome,
            _ => Err(ended()),
        })
    }
}

impl Operation for DebugStop {
    const FIELD_PROSE: bool = false;
    const NAME: &'static str = "debug_stop";
    const DESCRIPTION: &'static str = "Ends the paused run that debug_start began, freeing its memory.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugStopInput;
    type Output = DebugStopOutput;

    fn run(catalogue: &Catalogue, _: DebugStopInput) -> Result<DebugStopOutput, OperationError> {
        let Some(mut session) = catalogue.debugging().take() else {
            return Ok(DebugStopOutput { stopped: false });
        };
        // A run that already ended has no thread left to answer.
        let _ = session.ask(Command::Stop);
        Ok(DebugStopOutput { stopped: true })
    }
}

fn stop_of(reply: Reply) -> Result<StopOutput, OperationError> {
    match reply {
        Reply::Stop(output) => *output,
        _ => Err(ended()),
    }
}

/// Runs `act` on the caller's paused run, ending it if it went unused too long.
fn with_session<T>(catalogue: &Catalogue, act: impl FnOnce(&mut Session) -> Result<T, OperationError>) -> Result<T, OperationError> {
    let mut debugging = catalogue.debugging();
    if debugging.as_ref().is_some_and(|session| session.used.elapsed() > IDLE) {
        *debugging = None;
        return Err(OperationError::not_found("the paused run ended after 10 min unused: start again with debug_start"));
    }
    let Some(session) = debugging.as_mut() else {
        return Err(OperationError::not_found("there is no paused run: start one with debug_start"));
    };
    act(session)
}

/// Refuses a model whose own code the caller may not read (spec issue 156: only the user and the
/// agent holding the model's claim debug it; shared modules and libraries anyone).
fn own_code(catalogue: &Catalogue, path: &str, model: &Model) -> Result<(), OperationError> {
    let own = catalogue.folder().root().join(crabsim_model::model_code_folder(path));
    let uses_own = model.code_modules().iter().any(|module| own.join(format!("{module}.wasm")).is_file() || own.join(module).is_dir());
    if uses_own { crate::code_files::may_read(catalogue, path) } else { Ok(()) }
}

/// The model's code for debugging: each module from a build with debug information where there
/// is one or one can be made, with each module's crate folder, where its sources are. Says in
/// `notes` which modules can't stop at lines, and why.
fn debug_library(catalogue: &Catalogue, path: &str, model: &Model, library: &Library, notes: &mut Vec<String>) -> Result<(Library, Vec<(String, PathBuf)>), OperationError> {
    let root = catalogue.folder().root();
    let own = root.join(crabsim_model::model_code_folder(path));
    let toolchain = crate::rust::Toolchain::installed(catalogue.home());
    let mut builds: Vec<(String, Vec<u8>)> = Vec::new();
    let mut sources = Vec::new();
    for module in library.modules().iter().filter(|module| !module.is_native()) {
        let name = module.name();
        // A library's module is named as the model names the library, `conveyors@3` for a kept
        // version (ADR 0040), and its crate as the library.
        let linked = model.linked.iter().find(|linked| linked.name_in_model == name);
        let (wasm, folder, ours) = match (linked, model.library_version(name)) {
            (Some(linked), _) => {
                let phase_4 = !linked.folder.join(crabsim_model::LIBRARY_FILE).is_file();
                let sources = if phase_4 { linked.folder.join(format!("v{}", linked.library.version)) } else { linked.folder.join(&linked.library.name) };
                (linked.wasm(), sources, true)
            }
            (None, Some(version)) => (root.join(crabsim_model::library_wasm(name, version)), root.join(crabsim_model::library_folder(name)).join(format!("v{version}")), true),
            (None, None) if own.join(format!("{name}.wasm")).is_file() => (own.join(format!("{name}.wasm")), own.join(name), true),
            (None, None) => (root.join(crabsim_model::CODE_FOLDER).join(format!("{name}.wasm")), root.join(crabsim_model::CODE_FOLDER).join(name), false),
        };
        let crate_name = linked.map_or(name, |linked| linked.library.name.as_str());
        sources.push((name.to_string(), folder.clone()));
        if Library::has_debug_information(&std::fs::read(&wasm).unwrap_or_default()) {
            continue;
        }
        // crabsim builds a model's own modules and the libraries itself, so it can build them
        // with debug information too; a shared module is built by whoever put it in `code/`.
        if !ours || !folder.join("src").is_dir() {
            notes.push(format!("Code module `{name}` has no debug information, so it doesn't stop at lines: build it with `debug = true` in its Cargo profile."));
            continue;
        }
        let Some(toolchain) = &toolchain else {
            notes.push(format!("Rust isn't installed, so code module `{name}` can't be built with debug information and doesn't stop at lines: build_code asks the user to allow it."));
            continue;
        };
        match crate::rust::build_for_debugging(toolchain, &folder, crate_name) {
            Ok(crate::rust::Built { wasm: Some(wasm), .. }) => builds.push((name.to_string(), wasm)),
            Ok(_) => notes.push(format!("Code module `{name}` doesn't build with debug information, so it doesn't stop at lines.")),
            Err(message) => notes.push(format!("Code module `{name}` can't be built with debug information, so it doesn't stop at lines: {message}")),
        }
    }
    let library = library.for_debugging(&|name| builds.iter().find(|(built, _)| built == name).map(|(_, wasm)| wasm.clone())).map_err(OperationError::run_error)?;
    Ok((library, sources))
}

fn time(name: &str, typed: Option<&str>) -> Result<Option<SimTime>, OperationError> {
    typed.map(|typed| parse_time(typed).ok_or_else(|| OperationError::invalid_input(format!("`{name}` isn't a time: `{typed}`, such as 2h, 90min or 1:30:00")))).transpose()
}

fn code_of(run: &mut SimulationRun) -> Result<&mut Code, OperationError> {
    run.hooks_mut()
        .and_then(|hooks| hooks.as_any_mut())
        .and_then(|any| any.downcast_mut::<Code>())
        .ok_or_else(|| OperationError::run_error("the run has no code"))
}

fn hook_name(point: HookPoint) -> &'static str {
    match point {
        HookPoint::Entry => "on_entry",
        HookPoint::Exit => "on_exit",
        HookPoint::Distribution => "distribution",
        HookPoint::ProcessTime => "process_time",
        HookPoint::Timer => "timer",
        HookPoint::Changed => "on_change",
    }
}

fn point_name(point: crabsim::TriggerPoint) -> &'static str {
    match point {
        crabsim::TriggerPoint::Front => "front",
        crabsim::TriggerPoint::BookingPoint => "booking_point",
        crabsim::TriggerPoint::Rear => "rear",
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The latest of a stop's log lines, as given.
fn given(lines: Vec<String>, dropped: u64) -> Vec<String> {
    let mut lines = lines;
    let dropped = dropped + lines.len().saturating_sub(LOG_GIVEN) as u64;
    lines.drain(..lines.len().saturating_sub(LOG_GIVEN));
    if dropped > 0 {
        lines.insert(0, format!("… {dropped} earlier lines left out"));
    }
    lines
}

impl Shared {
    fn send(&self, reply: Reply) -> bool {
        self.replies.send(reply).is_ok()
    }

    fn object(&self, name: &str) -> Result<u32, OperationError> {
        self.model
            .instances
            .iter()
            .position(|instance| instance.name == name)
            .map(|id| id as u32)
            .ok_or_else(|| OperationError::not_found(format!("`{}` has no instance called `{name}`", self.path)))
    }

    /// Notes the instances to show from now on, if given.
    fn set_asked(&self, objects: Option<Vec<String>>) -> Result<(), OperationError> {
        if let Some(objects) = objects {
            let ids = objects.iter().map(|name| self.object(name)).collect::<Result<Vec<_>, _>>()?;
            *lock(&self.asked) = ids;
        }
        Ok(())
    }

    /// Works out breakpoints: those before calls for the run, and lines for the code.
    fn resolve(&self, inputs: &[BreakpointInput], debugging: &Debugging) -> Result<(Vec<Breakpoint>, Vec<(String, CodeLine)>), OperationError> {
        let mut breakpoints = Vec::new();
        let mut lines = Vec::new();
        let mut notes = Vec::new();
        for input in inputs {
            if let Some(line) = input.line {
                if input.function.is_some() || input.object.is_some() || input.hook.is_some() || input.attribute.is_some() || input.call.is_some() || input.after.is_some() {
                    return Err(OperationError::invalid_input("a breakpoint at a `line` takes only `file` and `module`"));
                }
                let file = input.file.as_deref().unwrap_or("src/lib.rs");
                let modules = match &input.module {
                    Some(module) => vec![module.clone()],
                    None => debugging.modules(),
                };
                if modules.is_empty() {
                    let why = lock(&self.notes).iter().find(|note| note.contains("doesn't stop at lines")).cloned().unwrap_or_default();
                    return Err(OperationError::invalid_input(format!("no code module of `{}` can stop at lines. {why}", self.path).trim_end().to_string()));
                }
                let mut found = Vec::new();
                let mut refused = Vec::new();
                for module in modules {
                    match debugging.code_line(&module, file, line) {
                        Ok(code_line) => found.push((module, code_line)),
                        Err(message) => refused.push(message),
                    }
                }
                if found.is_empty() || (input.module.is_some() && !refused.is_empty()) {
                    return Err(OperationError::invalid_input(refused.join("; ")));
                }
                for (module, code_line) in &found {
                    if code_line.line != line {
                        notes.push(format!("`{module}`'s {}:{line} has no code, so the breakpoint stops at line {}.", code_line.file, code_line.line));
                    }
                }
                lines.extend(found);
                continue;
            }
            if input.file.is_some() || input.module.is_some() {
                return Err(OperationError::invalid_input("`file` and `module` go with `line`"));
            }
            let object = input.object.as_deref().map(|name| self.object(name)).transpose()?;
            let hook = match input.hook.as_deref() {
                None => None,
                Some("on_entry") => Some(HookPoint::Entry),
                Some("on_exit") => Some(HookPoint::Exit),
                Some("distribution") => Some(HookPoint::Distribution),
                Some("process_time") => Some(HookPoint::ProcessTime),
                Some("timer") => Some(HookPoint::Timer),
                Some("on_change") => Some(HookPoint::Changed),
                Some(other) => return Err(OperationError::invalid_input(format!("`hook` is on_entry, on_exit, distribution, process_time, on_change or timer, not `{other}`"))),
            };
            let attribute = match &input.attribute {
                None => None,
                Some(name) => {
                    if hook.is_some_and(|hook| hook != HookPoint::Changed) {
                        return Err(OperationError::invalid_input(format!("`attribute` names an observer's row, so its `hook` is on_change, not `{}`", input.hook.as_deref().unwrap_or_default())));
                    }
                    Some(self.observed(name, object)?)
                }
            };
            let hook = if attribute.is_some() { Some(HookPoint::Changed) } else { hook };
            let from = time("after", input.after.as_deref())?;
            let nth = match (input.call, from) {
                (Some(0), _) => return Err(OperationError::invalid_input("`call` counts from 1")),
                (Some(nth), _) => Some(nth),
                (None, Some(_)) => Some(1),
                (None, None) => None,
            };
            let base = Breakpoint { function: None, object, hook, attribute, from: from.unwrap_or(SimTime::ZERO), nth };
            match &input.function {
                None => breakpoints.push(base),
                Some(name) => {
                    let bound: Vec<HookFunction> = self.functions.iter().filter(|(_, bound)| bound == name).map(|(function, _)| *function).collect();
                    if bound.is_empty() {
                        let mut known: Vec<&str> = self.functions.iter().map(|(_, name)| name.as_str()).collect();
                        known.sort_unstable();
                        known.dedup();
                        return Err(OperationError::not_found(format!("`{}` calls no `{name}`; it calls {}", self.path, known.join(", "))));
                    }
                    breakpoints.extend(bound.into_iter().map(|function| Breakpoint { function: Some(function), ..base }));
                }
            }
        }
        lock(&self.notes).extend(notes);
        *lock(&self.breakpoints) = inputs.to_vec();
        Ok((breakpoints, lines))
    }

    /// The attribute an observer's row observes, by its name, as the engine knows it: refused
    /// when no row of the model, or of `object`, observes it, naming those that do.
    fn observed(&self, name: &str, object: Option<u32>) -> Result<crabsim::Observed, OperationError> {
        let model = &self.model;
        // Every row that calls, by attribute: the instances' (`object`'s alone if given), then
        // MU classes', which call at the object holding the MU.
        let mut rows: Vec<String> = Vec::new();
        for index in 0..model.instances.len() {
            if object.is_none_or(|object| object as usize == index) {
                rows.extend(model.observer_rows(index).into_iter().filter(|row| row.call.is_some()).map(|row| row.attribute));
            }
        }
        for class in model.classes.iter().filter(|class| model.is_mu_class(&class.name)) {
            rows.extend(model.class_observer_rows(&class.name).into_iter().filter(|row| row.call.is_some()).map(|row| row.attribute));
        }
        rows.sort();
        rows.dedup();
        if !rows.iter().any(|row| row == name) {
            let at = object.map(|object| format!(" at `{}`", self.names.object(object))).unwrap_or_default();
            let observed = if rows.is_empty() { "none is".to_string() } else { format!("rows observe {}", rows.join(", ")) };
            return Err(OperationError::invalid_input(format!("no observer's row{at} observes `{name}`: {observed}")));
        }
        use crabsim_model::State;
        let state = |state: State| match state {
            State::Busy | State::Holding => crabsim::rules::StateName::Busy,
            State::Blocked => crabsim::rules::StateName::Blocked,
            State::Idle => crabsim::rules::StateName::Idle,
            State::Receiving => crabsim::rules::StateName::Receiving,
            State::Loading => crabsim::rules::StateName::Loading,
            State::Unloading => crabsim::rules::StateName::Unloading,
            State::WaitingForParts => crabsim::rules::StateName::WaitingForParts,
            State::Failed | State::Stopped => crabsim::rules::StateName::Failed,
            State::Paused => crabsim::rules::StateName::Paused,
        };
        Ok(match name {
            crabsim_model::observe::STATE => crabsim::Observed::State,
            crabsim_model::observe::MUS => crabsim::Observed::Mus,
            "process_time" => crabsim::Observed::ProcessTime,
            _ => match State::from_name(name) {
                Some(found) => crabsim::Observed::Is(state(found)),
                None => crabsim::Observed::Attribute(model.attribute_table().id(name).ok_or_else(|| OperationError::invalid_input(format!("`{name}` is no attribute an observer's row observes")))?),
            },
        })
    }

    fn mu(&self, run: &SimulationRun, mu: &crabsim::MoveableUnit) -> MuOutput {
        MuOutput { id: mu.id, class: self.names.class(mu.kind()), step: run.next_destination_of(mu).and_then(|step| self.names.destination(step)) }
    }

    fn call(&self, run: &SimulationRun, call: &HookCall) -> CallOutput {
        let function = self.functions.iter().find(|(function, _)| *function == call.function).map(|(_, name)| name.clone()).unwrap_or_else(|| format!("function {}", call.function));
        let hook = HookPoint::of(&call.kind).map_or("lifecycle", hook_name).to_string();
        let mut output = CallOutput { function, hook, object: None, at: None, to: None, mu: None, data: None, changed: None };
        match &call.kind {
            CallKind::Entry { object, mu, at } => {
                output.object = Some(self.names.object(*object));
                output.at = Some(point_name(*at).to_string());
                output.mu = Some(self.mu(run, mu));
            }
            CallKind::Exit { object, mu, at, to } => {
                output.object = Some(self.names.object(*object));
                output.at = Some(point_name(*at).to_string());
                output.to = Some(self.names.object(*to));
                output.mu = Some(self.mu(run, mu));
            }
            CallKind::Distribution { object, mu } | CallKind::ProcessTime { object, mu } => {
                output.object = Some(self.names.object(*object));
                output.mu = Some(self.mu(run, mu));
            }
            CallKind::Timer { data } => output.data = Some(*data),
            CallKind::Changed { object, mu, attribute, old, new } => {
                output.object = Some(self.names.object(*object));
                output.mu = mu.as_ref().map(|mu| self.mu(run, mu));
                let words = self.names.change(*object, *attribute, old, new);
                output.changed = Some(ChangedOutput { attribute: words.attribute, old: words.old, new: words.new });
            }
            CallKind::Lifecycle(_) => {}
        }
        output
    }

    /// The call's object and its neighbours, then those asked for.
    fn objects(&self, run: &SimulationRun, call: Option<&HookCall>) -> Vec<ObjectOutput> {
        let state = run.state();
        let mut shown: Vec<(u32, &str)> = Vec::new();
        let object = call.and_then(|call| match &call.kind {
            CallKind::Entry { object, .. } | CallKind::Exit { object, .. } | CallKind::Distribution { object, .. } | CallKind::ProcessTime { object, .. } | CallKind::Changed { object, .. } => Some(*object),
            _ => None,
        });
        if let Some(object) = object {
            shown.push((object, "call"));
            if let Some(found) = state.objects.get(object as usize) {
                shown.extend(found.successors.iter().map(|&successor| (successor, "successor")));
            }
            shown.extend(state.objects.iter().filter(|other| other.successors.contains(&object)).map(|other| (other.id, "predecessor")));
        }
        shown.extend(lock(&self.asked).iter().map(|&id| (id, "asked")));
        let mut seen = std::collections::HashSet::new();
        shown
            .into_iter()
            .filter(|(id, _)| seen.insert(*id))
            .filter_map(|(id, role)| {
                let object = state.objects.get(id as usize)?;
                Some(ObjectOutput {
                    name: self.names.object(id),
                    role: role.to_string(),
                    state: crabsim::figures::state_name(object).to_string(),
                    holds: object.contents.len(),
                    mus: object.contents.iter().take(MUS_GIVEN).copied().collect(),
                    work_left: object.remaining.map(format_time_exact),
                })
            })
            .collect()
    }

    fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.notes))
    }

    /// The lines of `module`'s `file` around `line`, numbered, from its crate folder.
    fn source(&self, module: &str, file: &str, line: u32) -> Vec<String> {
        let Some((_, folder)) = self.sources.iter().find(|(name, _)| name == module) else { return Vec::new() };
        let relative = std::path::Path::new(file);
        if relative.is_absolute() || relative.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
            return Vec::new();
        }
        let Ok(text) = std::fs::read_to_string(folder.join(relative)) else { return Vec::new() };
        let first = line.saturating_sub(AROUND).max(1);
        text.lines()
            .enumerate()
            .map(|(at, text)| (at as u32 + 1, text))
            .filter(|(number, _)| *number >= first && *number <= line + AROUND)
            .map(|(number, text)| format!("{}{number:>4}  {text}", if number == line { ">" } else { " " }))
            .collect()
    }

    /// Where the run stands at a stop at a line.
    fn line_stop(&self, stop: LineStop, call: &HookCall, run: &SimulationRun) -> StopOutput {
        let mut stack: Vec<String> = stop
            .frames
            .iter()
            .filter(|frame| frame.own)
            .map(|frame| format!("{} at {}:{}", frame.function, frame.file.as_deref().unwrap_or("?"), frame.line.unwrap_or(0)))
            .collect();
        let hidden = stop.frames.iter().filter(|frame| !frame.own).count();
        if hidden > 0 {
            stack.push(format!("… {hidden} frames of crabsim-guest and Rust's library"));
        }
        let source = self.source(&stop.module, &stop.file, stop.line);
        let mut notes = self.take_notes();
        if source.is_empty() {
            notes.push(format!("The sources of `{}` aren't beside its module, so its lines aren't shown.", stop.module));
        }
        let log = given(stop.log.iter().map(ToString::to_string).collect(), 0);
        StopOutput {
            model: self.path.clone(),
            time: format_time_exact(run.time()),
            call: Some(self.call(run, call)),
            line: Some(LineOutput { module: stop.module, at: format!("{}:{}", stop.file, stop.line), source, stack, variables: stop.variables }),
            outcome: None,
            ended: None,
            objects: self.objects(run, Some(call)),
            log,
            notes,
        }
    }
}

/// The debugger the run's code calls at a line: it answers the waiting operation with the stop,
/// then takes commands until one goes on.
struct LineStops(Arc<Shared>);

impl Debugger for LineStops {
    fn stopped(&self, stop: LineStop, debugging: &Debugging, call: &HookCall, run: &mut HookRun<'_>) -> Resume {
        let shared = &self.0;
        if !shared.send(Reply::Stop(Box::new(Ok(shared.line_stop(stop, call, run.simulation()))))) {
            return Resume::Abort;
        }
        loop {
            let command = lock(&shared.commands).recv();
            match command {
                Err(_) => return Resume::Abort,
                Ok(Command::Continue { breakpoints, objects }) => {
                    let set = shared.set_asked(objects).and_then(|()| breakpoints.map(|breakpoints| shared.resolve(&breakpoints, debugging)).transpose());
                    match set {
                        Ok(resolved) => {
                            if let Some((breakpoints, lines)) = resolved {
                                run.set_breakpoints(breakpoints);
                                debugging.set_lines(&lines);
                            }
                            return Resume::Continue;
                        }
                        Err(error) => {
                            shared.send(Reply::Stop(Box::new(Err(error))));
                        }
                    }
                }
                Ok(Command::Step { into, objects }) => match shared.set_asked(objects) {
                    Ok(()) => return Resume::Step { into },
                    Err(error) => {
                        shared.send(Reply::Stop(Box::new(Err(error))));
                    }
                },
                Ok(Command::Try { .. }) => {
                    shared.send(Reply::Tried(Err(OperationError::invalid_input("debug_try works at a stop before a call, and the run is stopped at a line inside one: continue or step on to the next call"))));
                }
                Ok(Command::Stop) => {
                    *lock(&shared.stopped) = true;
                    shared.send(Reply::Stopped);
                    return Resume::Abort;
                }
            }
        }
    }
}

impl Runner {
    fn set_breakpoints(&mut self, inputs: Vec<BreakpointInput>) -> Result<(), OperationError> {
        let (breakpoints, lines) = self.shared.resolve(&inputs, &self.debugging)?;
        self.run.set_breakpoints(breakpoints);
        self.debugging.set_lines(&lines);
        Ok(())
    }

    /// Answers commands until the session ends.
    fn serve(mut self) {
        let first = self.go_on();
        if !self.shared.send(Reply::Stop(Box::new(first))) {
            return;
        }
        loop {
            let command = lock(&self.shared.commands).recv();
            let reply = match command {
                Err(_) => return,
                Ok(Command::Continue { breakpoints, objects }) => {
                    let set = self.shared.set_asked(objects).and_then(|()| breakpoints.map(|breakpoints| self.set_breakpoints(breakpoints)).transpose());
                    Reply::Stop(Box::new(set.and_then(|_| self.go_on())))
                }
                Ok(Command::Step { objects, .. }) => {
                    let set = self.shared.set_asked(objects);
                    if set.is_ok() {
                        // Into the call stopped before, or else to the next call.
                        if self.run.pending_call().is_some() {
                            self.debugging.step_into_next_call();
                        } else {
                            self.run.stop_at_next_call();
                        }
                    }
                    Reply::Stop(Box::new(set.and_then(|()| self.go_on())))
                }
                Ok(Command::Try { function, with }) => Reply::Tried(self.try_call(function, with)),
                Ok(Command::Stop) => {
                    self.shared.send(Reply::Stopped);
                    return;
                }
            };
            // Ended inside a call, debug_stop has had its answer.
            if *lock(&self.shared.stopped) || !self.shared.send(reply) {
                return;
            }
        }
    }

    /// Runs on to the next stop before a call, or the end, and says where it stands. A stop at a
    /// line inside answers on its own.
    fn go_on(&mut self) -> Result<StopOutput, OperationError> {
        // Notes so far go with the next stop, which may be at a line inside.
        let mut notes = Vec::new();
        if let Some(why) = &self.ended {
            notes.push(format!("The run had already ended: {why}"));
        } else {
            loop {
                let to = self.warm_up.map_or(self.end, |warm_up| warm_up.min(self.end));
                match self.run.advance_to(to) {
                    Ok(_) if self.warm_up.is_some_and(|warm_up| warm_up == to) && to < self.end => {
                        self.run.clear_statistics();
                        self.warm_up = None;
                    }
                    Ok(_) => {
                        self.ended = Some(format!("it reached its end at {}", format_time_exact(self.end)));
                        break;
                    }
                    Err(failure) if matches!(failure.error, RunError::Breakpoint(_)) => break,
                    Err(failure) => {
                        self.ended = Some(format!("a run error at {}: {}", format_time_exact(self.run.time()), failure.error));
                        break;
                    }
                }
            }
        }
        notes.splice(0..0, self.shared.take_notes());
        if lock(&self.shared.breakpoints).is_empty() && self.ended.is_some() {
            notes.push("No breakpoints were set.".to_string());
        }
        let log = match code_of(&mut self.run) {
            Ok(code) => {
                let kept = code.take_log();
                given(kept.lines.iter().map(ToString::to_string).collect(), kept.dropped)
            }
            Err(_) => Vec::new(),
        };
        let pending = self.run.pending_call().cloned();
        let call = pending.as_ref().map(|call| self.shared.call(&self.run, call));
        let outcome = call.as_ref().map(|call| outcome(self.run.clone(), None, &self.shared.names, call.function.clone()));
        let objects = self.shared.objects(&self.run, pending.as_ref());
        Ok(StopOutput { model: self.shared.path.clone(), time: format_time_exact(self.run.time()), call, line: None, outcome, ended: self.ended.clone(), objects, log, notes })
    }

    /// Makes the call stopped before on a copy, as another function or with other values.
    fn try_call(&mut self, function: Option<String>, with: serde_json::Map<String, serde_json::Value>) -> Result<Outcome, OperationError> {
        let Some(pending) = self.run.pending_call().cloned() else {
            return Err(OperationError::invalid_input("the run isn't stopped at a call"));
        };
        let own = self.shared.functions.iter().find(|(function, _)| *function == pending.function).map(|(_, name)| name.clone()).unwrap_or_default();
        let function = function.unwrap_or(own);
        let mut copy = self.run.clone();
        let model = &self.shared.model;
        let code = code_of(&mut copy)?;
        // What the hook needs back, as a model naming the function there is checked (ADR 0044). A
        // timer calls back whatever started it.
        let used = match &pending.kind {
            CallKind::Entry { .. } => Some(CodeUse::OnEntry),
            CallKind::Exit { .. } => Some(CodeUse::OnExit),
            CallKind::Distribution { .. } => Some(CodeUse::Distribution),
            CallKind::ProcessTime { .. } => Some(CodeUse::ProcessTime),
            CallKind::Changed { .. } => Some(CodeUse::OnChange),
            CallKind::Lifecycle(_) => Some(CodeUse::Lifecycle),
            CallKind::Timer { .. } => None,
        };
        let signature = function.split_once('.').and_then(|(module, function)| code.library().module(module)?.function(function));
        if let Some(problem) = used.zip(signature).and_then(|(used, signature)| used.gives_problem(&function, signature)) {
            return Err(OperationError::invalid_input(problem));
        }
        let binding = code
            .library()
            .bind(&function, &crabsim_model::values_as_read(code.library(), &function, &with), &|name| model.instances.iter().position(|instance| instance.name == name).map(|id| id as u32))
            .map_err(|problems| {
                OperationError::invalid_input(
                    problems
                        .iter()
                        .map(|problem| match &problem.parameter {
                            Some(parameter) => format!("`{parameter}`: {}", problem.message),
                            None => problem.message.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join("; "),
                )
            })?;
        let other = code.bind_more(binding).map_err(OperationError::run_error)?;
        Ok(outcome(copy, Some(other), &self.shared.names, function))
    }
}

/// Makes the stopped call on `copy`, as `function` if given, and says what it did.
fn outcome(mut copy: SimulationRun, function: Option<HookFunction>, names: &DecisionNames, name: String) -> Outcome {
    if let Ok(code) = code_of(&mut copy) {
        code.take_log();
        code.time_every_call();
    }
    let mut outcome = Outcome { function: name, ..Outcome::default() };
    match copy.make_pending_call(function) {
        Ok(Some(report)) => {
            outcome.answer = report.decision.map(|decision| match decision {
                Decision::Time(time) => format!("a process time of {}", crabsim::time::format_time_exact(time)),
                Decision::Successor(to) => format!("to {}", names.object(to)),
                Decision::Hold => "hold: the object keeps the MU until code moves it".to_string(),
                Decision::Default => "default: the object's own strategy chooses".to_string(),
            });
            outcome.read = report.read.iter().map(|read| names.readout(&read.what)).collect();
            outcome.actions = report.actions.iter().map(|taken| action_words(taken, names)).collect();
        }
        Ok(None) => outcome.error = Some("the run isn't stopped at a call".to_string()),
        Err(error) => outcome.error = Some(error.to_string()),
    }
    if let Ok(code) = code_of(&mut copy) {
        outcome.log = code.take_log().lines.iter().map(|line| line.message.clone()).collect();
        if let Some(last) = code.last_call() {
            outcome.fuel = last.fuel;
            outcome.wall_ms = last.wall.as_secs_f64() * 1000.0;
        }
    }
    outcome
}

fn action_words(taken: &crabsim::ActionTaken, names: &DecisionNames) -> String {
    use crabsim::Action;
    let object = |id: u32| names.object(id);
    let done = match &taken.action {
        Action::MoveMu { mu, to } => format!("move MU {mu} to {}", object(*to)),
        Action::PlaceMu { mu, to, at, point } => format!("place MU {mu} on {} with its {} at {at} m", object(*to), point_name(*point)),
        Action::SetProcessTime { object: id, process_time } => format!("set {}'s process time to {}", object(*id), format_time_exact(*process_time)),
        Action::SetWorkTime { object: id, mu, work } => format!("give MU {mu} at {} {} of work", object(*id), format_time_exact(*work)),
        Action::Pause { object: id, on } => format!("{} {}", if *on { "pause" } else { "end the pause of" }, object(*id)),
        Action::Stop { object: id, on } => format!("{} {}", if *on { "stop" } else { "end the stop of" }, object(*id)),
        Action::CallAt { after, data, .. } => format!("call again after {} with {data}", format_time_exact(*after)),
        Action::SetValue { mu, attribute, value } => format!("set MU {mu}'s {} to {}", names.attribute(*attribute), names.attribute_value(*attribute, *value)),
        Action::SetObjectValue { object: id, attribute, value } => format!("set {}'s {} to {}", object(*id), names.attribute(*attribute), names.attribute_value(*attribute, *value)),
        // By their places, counted from 1 as in `Cycle times[#2, #5]`.
        Action::SetCell { table, column, row, value } => format!("set table #{}[#{}, #{}] to {value}", table + 1, column + 1, row + 1),
        Action::AppendRow { table, values } => format!("append a row of {} values to table #{}", values.len(), table + 1),
        Action::DeleteRow { table, row } => format!("delete row #{} of table #{}", row + 1, table + 1),
        Action::ChangeTable { table, change } => format!("{change} table #{}", table + 1),
        Action::RestoreTable { table } => format!("give table #{} its class's rows again", table + 1),
        Action::LoadOnto { mu, carrier, place: Some(place) } => format!("load MU {mu} onto MU {carrier} at place {place}"),
        Action::LoadOnto { mu, carrier, place: None } => format!("load MU {mu} onto MU {carrier}"),
        Action::UnloadTo { mu, to } => format!("unload MU {mu} into {}", object(*to)),
    };
    match &taken.refused {
        Some(why) => format!("{done}: refused, {why}"),
        None => done,
    }
}
