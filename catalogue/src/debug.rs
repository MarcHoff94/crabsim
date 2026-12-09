//! Debugging user code for agents (spec issue 156, PR 3c-1): a paused run per agent that stops
//! just before a hook is called. `debug_start` builds it, from a model file and a seed or a stored
//! run's observation, and runs to the first stop; `debug_continue` and `debug_step` go on;
//! `debug_try` calls another function, or the same one with other values, at the stop on a copy;
//! `debug_stop` ends it. At each stop the answer shows the situation, the call, and what the call
//! does, worked out on a copy of the run, so the run itself goes on exactly as it would have.
//! Nothing is stored.
//!
//! The run lives in the catalogue, so in the process: an agent over MCP keeps it between calls,
//! the CLI's `crabsim debug` while it runs. It ends after `IDLE` unused.

use crate::error::OperationError;
use crate::jobs::{observation_seed, run_number};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim::time::{format_time_exact, parse_time};
use crabsim::{Breakpoint, CallKind, Decision, HookCall, HookFunction, HookPoint, RunError, SimTime, SimulationRun};
use crabsim_model::crabsim_code::{Code, Options};
use crabsim_model::{DecisionNames, Model};
use rusqlite::OptionalExtension;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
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

/// One agent's paused run.
pub(crate) struct Session {
    path: String,
    model: Model,
    names: DecisionNames,
    run: SimulationRun,
    breakpoints: Vec<BreakpointInput>,
    /// Where statistics are cleared, for a stored run's warm-up, until they are.
    warm_up: Option<SimTime>,
    end: SimTime,
    /// Why it can't go on, once it can't.
    ended: Option<String>,
    used: Instant,
}

// Where the run stops, as `debug_start` describes it.
#[derive(Deserialize, Serialize, JsonSchema, Clone, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct BreakpointInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<String>,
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
    /// The call the run stopped just before: left out once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<CallOutput>,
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

#[derive(Serialize, JsonSchema)]
pub struct CallOutput {
    /// `<module>.<function>`.
    pub function: String,
    /// `on_entry`, `on_exit`, `distribution` or `timer`.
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
    /// A distribution's answer.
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

const START: &str = "Debugs user code: a run paused just before a hook call, ended by debug_stop or 10 min unused. A breakpoint narrows by `function`, `object`, `hook` (on_entry, on_exit, distribution, timer), nth `call` or first call `after` a time; `{}` or none: every call. A stop gives the call, objects near it, and its `outcome` on a copy: answer, reads, actions, log, fuel. Own code: claim holder only.";

impl Operation for DebugStart {
    const NAME: &'static str = "debug_start";
    const DESCRIPTION: &'static str = START;
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugStartInput;
    type Output = StopOutput;

    fn run(catalogue: &Catalogue, input: DebugStartInput) -> Result<StopOutput, OperationError> {
        let mut notes = Vec::new();
        let (path, model, description, seed, deterministic, warm_up, end) = match (&input.path, &input.run) {
            (Some(path), None) => {
                if input.observation.is_some() {
                    return Err(OperationError::invalid_input("`observation` goes with `run`"));
                }
                let (_, text) = crate::model_files::read_file(catalogue, path)?;
                if let Ok(model) = crabsim_model::load(&text) {
                    own_code(catalogue, path, &model)?;
                }
                let prepared = crate::jobs::prepare(catalogue, path, &text)?;
                let end = time("to", input.to.as_deref())?.unwrap_or(SimTime::from_secs(86_400));
                (path.clone(), prepared.model, prepared.description, input.seed.unwrap_or(0), input.deterministic.unwrap_or(false), None, end)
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
                let model = crabsim_model::load(&model_text).map_err(|problems| OperationError::invalid_model(&format!("`{id}`'s model"), &problems))?;
                own_code(catalogue, &model_path, &model)?;
                let options = Options { keep_log: LOG_KEPT, ..Options::default() };
                let description = model
                    .to_description_in(catalogue.folder().root(), Some(&model_path), options)
                    .map_err(|problems| OperationError::invalid_model(&format!("`{id}`'s model with the code in `code/` now"), &problems))?;
                notes.push("The run's model runs with its code as it is in `code/` now.".to_string());
                let seed: u64 = seed.parse().map_err(|_| OperationError::invalid_input(format!("`{id}`'s seed `{seed}` isn't a number")))?;
                let warm_up = SimTime::from_secs_f64(warm_up);
                let end = warm_up + SimTime::from_secs_f64(length);
                let end = time("to", input.to.as_deref())?.map_or(end, |to| to.min(end));
                (model_path, model, description, observation_seed(seed, observation), deterministic, Some(warm_up).filter(|&at| at > SimTime::ZERO), end)
            }
            _ => return Err(OperationError::invalid_input("give either `path` or `run`")),
        };
        if !model.has_code() {
            return Err(OperationError::invalid_input(format!("`{path}` calls no user code, so there is nothing to stop at")));
        }
        let mut run = if deterministic { description.build_deterministic(seed) } else { description.build(seed) };
        let names = model.decision_names();
        run.init().map_err(|error| OperationError::run_error(format!("Init failed: {error}")))?;
        run.set_break_before(true);
        let mut session = Session { path, model, names, run, breakpoints: Vec::new(), warm_up, end, ended: None, used: Instant::now() };
        session.set_breakpoints(input.breakpoints.unwrap_or_else(|| vec![BreakpointInput::default()]))?;
        let mut output = session.go_on(input.objects.as_deref())?;
        output.notes.splice(0..0, notes);
        *catalogue.debugging() = Some(session);
        Ok(output)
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
        with_session(catalogue, |session| {
            if let Some(breakpoints) = input.breakpoints {
                let breakpoints = breakpoints
                    .into_iter()
                    .map(|breakpoint| serde_json::from_value(breakpoint).map_err(|error| OperationError::invalid_input(format!("a breakpoint has `function`, `object`, `hook`, `call` and `after`: {error}"))))
                    .collect::<Result<Vec<BreakpointInput>, _>>()?;
                session.set_breakpoints(breakpoints)?;
            }
            session.go_on(input.objects.as_deref())
        })
    }
}

impl Operation for DebugStep {
    const FIELD_PROSE: bool = false;
    const NAME: &'static str = "debug_step";
    const DESCRIPTION: &'static str = "Runs the paused run on to the next call of user code, whatever it is.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugStepInput;
    type Output = StopOutput;

    fn run(catalogue: &Catalogue, input: DebugStepInput) -> Result<StopOutput, OperationError> {
        with_session(catalogue, |session| {
            session.run.stop_at_next_call();
            session.go_on(input.objects.as_deref())
        })
    }
}

impl Operation for DebugTry {
    const FIELD_PROSE: bool = false;
    const NAME: &'static str = "debug_try";
    const DESCRIPTION: &'static str = "At the stop, makes the call as another `function` (`module.fn`) or with other `with` values, on a copy: neither run nor model changes.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = DebugTryInput;
    type Output = Outcome;

    fn run(catalogue: &Catalogue, input: DebugTryInput) -> Result<Outcome, OperationError> {
        with_session(catalogue, |session| {
            let Some(pending) = session.run.pending_call().cloned() else {
                return Err(OperationError::invalid_input("the run isn't stopped at a call"));
            };
            let own = session.run.hooks().and_then(|hooks| hooks.function_name(pending.function)).unwrap_or_default();
            let function = input.function.unwrap_or(own);
            let with = input.with.unwrap_or_default();
            let mut copy = session.run.clone();
            let model = &session.model;
            let code = code_of(&mut copy)?;
            let binding = code
                .library()
                .bind(&function, &with, &|name| model.instances.iter().position(|instance| instance.name == name).map(|id| id as u32))
                .map_err(|problems| OperationError::invalid_input(problems.iter().map(|problem| match &problem.parameter {
                    Some(parameter) => format!("`{parameter}`: {}", problem.message),
                    None => problem.message.clone(),
                }).collect::<Vec<_>>().join("; ")))?;
            let other = code.bind_more(binding).map_err(OperationError::run_error)?;
            Ok(outcome(copy, Some(other), &session.names, function))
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
        Ok(DebugStopOutput { stopped: catalogue.debugging().take().is_some() })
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
    session.used = Instant::now();
    act(session)
}

/// Refuses a model whose own code the caller may not read (spec issue 156: only the user and the
/// agent holding the model's claim debug it; shared modules and libraries anyone).
fn own_code(catalogue: &Catalogue, path: &str, model: &Model) -> Result<(), OperationError> {
    let own = catalogue.folder().root().join(crabsim_model::model_code_folder(path));
    let uses_own = model.code_modules().iter().any(|module| own.join(format!("{module}.wasm")).is_file() || own.join(module).is_dir());
    if uses_own { crate::code_files::may_read(catalogue, path) } else { Ok(()) }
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
        HookPoint::Timer => "timer",
    }
}

fn point_name(point: crabsim::TriggerPoint) -> &'static str {
    match point {
        crabsim::TriggerPoint::Front => "front",
        crabsim::TriggerPoint::BookingPoint => "booking_point",
        crabsim::TriggerPoint::Rear => "rear",
    }
}

impl Session {
    /// The run's hook functions by name, each binding of one.
    fn functions(&self) -> Vec<(HookFunction, String)> {
        let Some(hooks) = self.run.hooks() else { return Vec::new() };
        (0..).map_while(|function: HookFunction| hooks.function_name(function).map(|name| (function, name))).collect()
    }

    fn object(&self, name: &str) -> Result<u32, OperationError> {
        self.model
            .instances
            .iter()
            .position(|instance| instance.name == name)
            .map(|id| id as u32)
            .ok_or_else(|| OperationError::not_found(format!("`{}` has no instance called `{name}`", self.path)))
    }

    fn set_breakpoints(&mut self, inputs: Vec<BreakpointInput>) -> Result<(), OperationError> {
        let functions = self.functions();
        let mut breakpoints = Vec::new();
        for input in &inputs {
            let object = input.object.as_deref().map(|name| self.object(name)).transpose()?;
            let hook = match input.hook.as_deref() {
                None => None,
                Some("on_entry") => Some(HookPoint::Entry),
                Some("on_exit") => Some(HookPoint::Exit),
                Some("distribution") => Some(HookPoint::Distribution),
                Some("timer") => Some(HookPoint::Timer),
                Some(other) => return Err(OperationError::invalid_input(format!("`hook` is on_entry, on_exit, distribution or timer, not `{other}`"))),
            };
            let from = time("after", input.after.as_deref())?;
            let nth = match (input.call, from) {
                (Some(0), _) => return Err(OperationError::invalid_input("`call` counts from 1")),
                (Some(nth), _) => Some(nth),
                (None, Some(_)) => Some(1),
                (None, None) => None,
            };
            let base = Breakpoint { function: None, object, hook, from: from.unwrap_or(SimTime::ZERO), nth };
            match &input.function {
                None => breakpoints.push(base),
                Some(name) => {
                    let bound: Vec<HookFunction> = functions.iter().filter(|(_, bound)| bound == name).map(|(function, _)| *function).collect();
                    if bound.is_empty() {
                        let mut known: Vec<&str> = functions.iter().map(|(_, name)| name.as_str()).collect();
                        known.sort_unstable();
                        known.dedup();
                        return Err(OperationError::not_found(format!("`{}` calls no `{name}`; it calls {}", self.path, known.join(", "))));
                    }
                    breakpoints.extend(bound.into_iter().map(|function| Breakpoint { function: Some(function), ..base }));
                }
            }
        }
        self.run.set_breakpoints(breakpoints);
        self.breakpoints = inputs;
        Ok(())
    }

    /// Runs on to the next stop or the end, and says where it stands.
    fn go_on(&mut self, asked: Option<&[String]>) -> Result<StopOutput, OperationError> {
        let asked = asked.unwrap_or_default().iter().map(|name| self.object(name)).collect::<Result<Vec<_>, _>>()?;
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
        if self.breakpoints.is_empty() && self.ended.is_some() {
            notes.push("No breakpoints were set.".to_string());
        }
        let log = self.take_log();
        let pending = self.run.pending_call().cloned();
        let call = pending.as_ref().map(|call| self.call(call));
        let outcome = call.as_ref().map(|call| outcome(self.run.clone(), None, &self.names, call.function.clone()));
        let objects = self.objects(pending.as_ref(), &asked);
        Ok(StopOutput { model: self.path.clone(), time: format_time_exact(self.run.time()), call, outcome, ended: self.ended.clone(), objects, log, notes })
    }

    /// The latest lines logged since the last stop.
    fn take_log(&mut self) -> Vec<String> {
        let Ok(code) = code_of(&mut self.run) else { return Vec::new() };
        let kept = code.take_log();
        let mut lines: Vec<String> = kept.lines.iter().map(ToString::to_string).collect();
        let dropped = kept.dropped + lines.len().saturating_sub(LOG_GIVEN) as u64;
        lines.drain(..lines.len().saturating_sub(LOG_GIVEN));
        if dropped > 0 {
            lines.insert(0, format!("… {dropped} earlier lines left out"));
        }
        lines
    }

    fn mu(&self, mu: &crabsim::MoveableUnit) -> MuOutput {
        MuOutput { id: mu.id, class: self.names.class(mu.kind()), step: self.run.next_destination_of(mu).and_then(|step| self.names.destination(step)) }
    }

    fn call(&self, call: &HookCall) -> CallOutput {
        let function = self.run.hooks().and_then(|hooks| hooks.function_name(call.function)).unwrap_or_else(|| format!("function {}", call.function));
        let hook = HookPoint::of(&call.kind).map_or("lifecycle", hook_name).to_string();
        let mut output = CallOutput { function, hook, object: None, at: None, to: None, mu: None, data: None };
        match &call.kind {
            CallKind::Entry { object, mu, at } => {
                output.object = Some(self.names.object(*object));
                output.at = Some(point_name(*at).to_string());
                output.mu = Some(self.mu(mu));
            }
            CallKind::Exit { object, mu, at, to } => {
                output.object = Some(self.names.object(*object));
                output.at = Some(point_name(*at).to_string());
                output.to = Some(self.names.object(*to));
                output.mu = Some(self.mu(mu));
            }
            CallKind::Distribution { object, mu } => {
                output.object = Some(self.names.object(*object));
                output.mu = Some(self.mu(mu));
            }
            CallKind::Timer { data } => output.data = Some(*data),
            CallKind::Lifecycle(_) => {}
        }
        output
    }

    /// The call's object and its neighbours, then those asked for.
    fn objects(&self, call: Option<&HookCall>, asked: &[u32]) -> Vec<ObjectOutput> {
        let state = self.run.state();
        let mut shown: Vec<(u32, &str)> = Vec::new();
        let object = call.and_then(|call| match &call.kind {
            CallKind::Entry { object, .. } | CallKind::Exit { object, .. } | CallKind::Distribution { object, .. } => Some(*object),
            _ => None,
        });
        if let Some(object) = object {
            shown.push((object, "call"));
            if let Some(found) = state.objects.get(object as usize) {
                shown.extend(found.successors.iter().map(|&successor| (successor, "successor")));
            }
            shown.extend(state.objects.iter().filter(|other| other.successors.contains(&object)).map(|other| (other.id, "predecessor")));
        }
        shown.extend(asked.iter().map(|&id| (id, "asked")));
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
    };
    match &taken.refused {
        Some(why) => format!("{done}: refused, {why}"),
        None => done,
    }
}
