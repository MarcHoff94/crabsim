//! Scenarios (ADR 0043, ADR 0030): whether a model meets what was agreed, under the conditions the
//! user defined. crabsim works it out from the checks it keeps in the results store, never from the
//! model file, so a check never changes the model. A check is one run of a scenario's model, the
//! model with the scenario's values, judging every line that counts in it: agreed expectations and
//! the drafts of waiting requests alike, of which only the agreed ones make the scenario's verdict.
//!
//! A check is current while the scenario's model, its settings and its lines' texts are as it
//! checked them, whoever agreed what since (ADR 0030, amended on 2026-11-28), so changing one
//! scenario leaves the others current. A scenario that runs by itself does so when an agent
//! releases its claim on the model, when the window opens it and before an experiment, each time
//! only if it wasn't checked as it is now. `get_status` gives an agent or the user everything in
//! one place: each scenario's verdict, the requests with their drafts and thread, each agreed
//! line's verdict in each scenario and the next step.

use crate::edit::quoted;
use crate::error::OperationError;
use crate::expectations::ExpectationResults;
use crate::layout_rules::LayoutRuleStatus;
use crate::jobs::{launch_run, prepare, prepare_model, Launch, Prepared, RanScenario};
use crate::model_files::read_file;
use crate::{entry, Catalogue, Effect, Entry, ModelProblem, Operation};
use crabsim::SimTime;
use crabsim_model::expect::Verdict;
use crabsim_model::agree::MAX_OBSERVATIONS;
use crabsim_model::{Answer, Expectation, LinePlace, Model, Request, RequestState, Scenario, Settings, Standing, WaitingFor};
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<RunScenarios>(), entry::<GetStatus>()]
}

// ---------- A scenario's model, as it is run and checked ----------

/// A scenario's model as crabsim runs it.
pub(crate) struct ToRun {
    /// The model with the scenario's values, holding only the lines that count in it and the
    /// scenario without its changed values, which it has already: read back, it is a sound model
    /// that says what ran.
    pub model: Model,
    pub settings: Settings,
    /// Whether anything can break down in it.
    pub random: bool,
    pub runs_by_itself: bool,
}

/// The scenario `name` of `model` as crabsim runs it, or what is wrong with its changed values.
/// `None` without such a scenario. A draft whose own request proposes another version of the
/// scenario isn't in it: it is meant for that one, which crabsim runs once it is accepted.
pub(crate) fn to_run(model: &Model, name: &str) -> Option<Result<ToRun, Vec<crabsim_model::Problem>>> {
    let run = match model.scenario(name).and(model.in_scenario(name))? {
        Ok(run) => run,
        Err(problems) => return Some(Err(problems)),
    };
    let own = model.scenario(name).expect("found above");
    let mut inside = run.model;
    let lines = inside.lines();
    let counted = |place: LinePlace| run.lines.iter().any(|&index| lines[index].place == place);
    let agreed: Vec<bool> = (0..inside.expectations.len()).map(|index| counted(LinePlace::Agreed(index))).collect();
    let drafts: Vec<Vec<bool>> = inside
        .requests
        .iter()
        .enumerate()
        .map(|(request, own)| (0..own.drafts.len()).map(|draft| !proposes(own, name) && counted(LinePlace::Draft { request, draft })).collect())
        .collect();
    let mut agreed = agreed.into_iter();
    inside.expectations.retain(|_| agreed.next().unwrap_or_default());
    for (request, drafts) in inside.requests.iter_mut().zip(drafts).filter(|(request, _)| request.state == RequestState::Waiting) {
        let mut drafts = drafts.into_iter();
        request.drafts.retain(|_| drafts.next().unwrap_or_default());
        request.scenarios.clear();
        // The line it replaces may count in other scenarios alone, and isn't in this model then.
        request.drafts.iter_mut().for_each(|draft| draft.replaces = None);
    }
    let waiting = |request: &&mut Request| request.state == RequestState::Waiting;
    let drafted = inside.requests.iter_mut().filter(waiting).flat_map(|request| request.drafts.iter_mut()).filter_map(|draft| draft.line.as_mut());
    for line in inside.expectations.iter_mut().chain(drafted) {
        line.scenarios = vec![name.to_string()];
    }
    inside.requests.retain(|request| request.state != RequestState::Waiting || !request.drafts.is_empty());
    inside.scenarios = vec![Scenario { changes: Vec::new(), ..own.clone() }];
    Some(Ok(ToRun { model: inside, settings: run.settings, random: run.random, runs_by_itself: run.runs_by_itself }))
}

/// Whether the request proposes the scenario called `name`, or another in its place.
fn proposes(request: &Request, name: &str) -> bool {
    request.scenarios.iter().any(|draft| draft.replaces.as_deref() == Some(name) || draft.scenario.as_ref().is_some_and(|scenario| scenario.name == name))
}

/// The scenario `name` of the prepared model at `path` prepared for running, `what` naming the
/// model in a refusal, with how it runs.
pub(crate) fn prepare_scenario(catalogue: &Catalogue, path: &str, what: &str, prepared: &Prepared, name: &str) -> Result<(Prepared, ToRun, RanScenario), OperationError> {
    let run = match to_run(&prepared.model, name) {
        Some(Ok(run)) => run,
        Some(Err(problems)) => return Err(OperationError::invalid_model(&format!("the scenario `{name}` of {what}"), &problems)),
        None => {
            let names: Vec<String> = prepared.model.scenarios.iter().map(|scenario| scenario.name.clone()).collect();
            let there = if names.is_empty() { "it has none".to_string() } else { format!("it has {}", quoted(&names)) };
            return Err(OperationError::not_found(format!("{what} has no scenario `{name}`: {there}")));
        }
    };
    let ready = prepare_model(catalogue, path, &format!("the scenario `{name}` of {what}"), run.model.clone(), prepared.changed_outside)?;
    // The scenario as the file writes it, whole, which the run keeps beside the model it made.
    let file: serde_json::Value = serde_json::from_str(&prepared.canonical).expect("a saved model is JSON");
    let text = file["scenarios"].as_array().into_iter().flatten().find(|scenario| scenario["name"] == name).map(ToString::to_string).unwrap_or_default();
    Ok((ready, run, RanScenario { name: name.to_string(), text, base_hash: prepared.hash.clone() }))
}

/// What a check's being current rests on: the scenario's model but for its requests, lines,
/// scenarios, layout and what it notes of CSV files that no result rests on, as a hash; its settings; and its lines, each by id with its text.
#[derive(Debug, Clone, PartialEq)]
struct Checked {
    part: String,
    settings: Settings,
    lines: HashMap<String, String>,
}

impl Checked {
    /// What the model `inside` a scenario, run with `settings`, gives a check to see.
    fn of(inside: &Model, settings: Settings) -> Checked {
        let lines = inside.lines().iter().map(|line| (line.expectation.id.clone(), line.expectation.text.clone())).collect();
        let mut part = inside.clone();
        part.requests.clear();
        part.expectations.clear();
        part.scenarios.clear();
        // What the scenario took away, which only reading a line asks for.
        part.texts_replaced.clear();
        // Where it stands, which no run reads (ADR 0046).
        part.layout = None;
        // Where code's files go changes no result, and the CSV file a table came from only what code
        // reads that names none (ADR 0047).
        let has_code = part.has_code();
        let attributes = part.classes.iter_mut().map(|class| &mut class.attributes).chain(part.instances.iter_mut().map(|instance| &mut instance.attributes));
        for attributes in attributes {
            attributes.csv_writes = None;
            attributes.csv_file.take_if(|_| !has_code);
            for own in attributes.own_attributes.iter_mut().flatten() {
                if let Some(table) = own.table.as_mut().filter(|table| table.csv_writes.is_some()) {
                    std::sync::Arc::make_mut(table).csv_writes = None;
                }
            }
        }
        Checked { part: crate::edit::hash(&part.save()), settings, lines }
    }

    /// Whether a check that saw `self` is of `now`: the same model and settings, and every line
    /// there is now with the same text. A line taken out since doesn't matter, its verdict just
    /// isn't needed.
    fn covers(&self, now: &Checked) -> bool {
        self.part == now.part && self.settings == now.settings && now.lines.iter().all(|(id, text)| self.lines.get(id) == Some(text))
    }
}

/// A scenario as the model is now, worked out without running it.
#[derive(Debug, Clone)]
struct Now {
    checked: Checked,
    runs_by_itself: bool,
    /// Each line's bound by id, as `Model::scenario_bounds` warns of it.
    bounds: HashMap<String, String>,
}

/// What a request's proposed scenarios come to if it is accepted.
#[derive(Debug, Clone, Default)]
struct Proposed {
    /// What is wrong with them, or what keeps the request from being accepted.
    problems: Vec<crabsim_model::Problem>,
    /// For its lines counting in them, by id, why one can't be met.
    bounds: HashMap<String, String>,
}

/// Every scenario of a model as it is now, by name, with what is wrong with its changed values
/// instead when it can't run; and what waiting requests propose, by their id.
#[derive(Clone, Default)]
struct Worked {
    scenarios: HashMap<String, Result<Now, Vec<crabsim_model::Problem>>>,
    proposed: HashMap<String, Proposed>,
}

/// The model's scenarios worked out, kept for the last few models by their hash: the window reads
/// the status every few seconds, and they change only with the model, while working them out on a
/// large one takes a good part of a second.
fn worked_out(hash: &str, model: &Model) -> std::sync::Arc<Worked> {
    const KEPT: usize = 8;
    type Known = Vec<(String, std::sync::Arc<Worked>)>;
    static KNOWN: std::sync::Mutex<Known> = std::sync::Mutex::new(Vec::new());
    if let Some((_, worked)) = KNOWN.lock().expect("never poisoned").iter().find(|(known, _)| known == hash) {
        return worked.clone();
    }
    let scenarios = model
        .scenarios
        .iter()
        .filter_map(|scenario| {
            let now = to_run(model, &scenario.name)?.map(|run| Now {
                checked: Checked::of(&run.model, run.settings),
                runs_by_itself: run.runs_by_itself,
                bounds: bounds_in(model, &scenario.name),
            });
            Some((scenario.name.clone(), now))
        })
        .collect();
    let proposed = model
        .requests
        .iter()
        .filter(|request| request.state == RequestState::Waiting && !request.scenarios.is_empty())
        .map(|request| (request.id.clone(), proposed_by(model, request)))
        .collect();
    let worked = std::sync::Arc::new(Worked { scenarios, proposed });
    let mut known = KNOWN.lock().expect("never poisoned");
    if known.len() >= KEPT {
        known.remove(0);
    }
    known.push((hash.to_string(), worked.clone()));
    worked
}

/// Why each line that can't be met in the scenario `name` can't, by id.
fn bounds_in(model: &Model, name: &str) -> HashMap<String, String> {
    let mut bounds = HashMap::new();
    for warning in model.scenario_bounds(name) {
        if let Some(id) = warning.name {
            bounds.entry(id).or_insert(warning.message);
        }
    }
    bounds
}

/// What the waiting `request`'s scenarios come to, worked out by accepting it on a copy.
fn proposed_by(model: &Model, request: &Request) -> Proposed {
    let mut accepted = model.clone();
    if let Err(message) = accepted.answer(&request.id, Answer::Accept, None, "") {
        return Proposed { problems: vec![crabsim_model::Problem { pointer: String::new(), name: Some(request.id.clone()), message }], bounds: HashMap::new() };
    }
    let names = || request.scenarios.iter().filter_map(|draft| draft.scenario.as_ref()).map(|scenario| scenario.name.as_str());
    let place = model.requests.iter().position(|other| other.id == request.id).unwrap_or_default();
    let problems = model.scenario_problems().into_iter().filter(|problem| problem.pointer.starts_with(&format!("/requests/{place}/"))).collect();
    let bounds = names().flat_map(|name| bounds_in(&accepted, name)).collect();
    Proposed { problems, bounds }
}

// ---------- Checks ----------

/// A scenario's latest finished check, from the store.
struct Finished {
    run: String,
    /// What it checked: `None` when the model it ran can't be read back.
    checked: Option<Checked>,
    change: Option<i64>,
    /// When it ended, UTC.
    at: Option<String>,
    /// Each line's verdict, by id.
    verdicts: HashMap<String, ExpectationResults>,
    /// It used a library draft: its verdicts show, but the scenario isn't met on a draft, which
    /// can change under it (ADR 0040, spec issue 339, question 4).
    on_draft: bool,
    /// The files its code read (ADR 0047) and the code modules it ran (issue 464) that aren't as
    /// they were, by name.
    changed_files: Vec<String>,
}

/// A scenario's checks of a model file: the latest finished one, the earlier finished ones newest
/// first, and the runs still going.
#[derive(Default)]
struct Checks {
    finished: Option<Finished>,
    earlier: Vec<String>,
    running: Vec<String>,
}

/// How many earlier checks a request's line is looked for in, to say whether it was met before.
const EARLIER_CHECKS: usize = 20;

/// What a stored run ran: its model's text, whether without randomness, its length, warm-up and
/// observations.
type Ran = (String, bool, f64, f64, u32);

fn ran(connection: &rusqlite::Connection, run: &str) -> rusqlite::Result<Option<Ran>> {
    connection
        .query_row("SELECT model_text, deterministic, length_s, warm_up_s, observations FROM runs WHERE id = ?1", [run], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))
        .optional()
}

/// The checks of the scenario `name` of the model file whose key is `key`.
fn checks(catalogue: &Catalogue, key: &str, name: &str) -> Result<Checks, OperationError> {
    let store = catalogue.swept_store()?;
    let connection = store.connection();
    let mut statement =
        connection.prepare("SELECT id, state, checked_change, finished FROM runs WHERE model_path = ?1 AND scenario = ?2 AND check_number IS NOT NULL ORDER BY number DESC")?;
    type Row = (String, String, Option<i64>, Option<String>);
    let rows: Vec<Row> = statement.query_map(params![key, name], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?.collect::<Result<_, _>>()?;
    let mut checks = Checks::default();
    for (run, state, change, at) in rows {
        match state.as_str() {
            "queued" | "running" => {
                if checks.finished.is_none() {
                    checks.running.push(run);
                }
            }
            "done" | "failed" if checks.finished.is_some() => {
                checks.earlier.push(run);
                if checks.earlier.len() == EARLIER_CHECKS {
                    break;
                }
            }
            // One that failed judged nothing, which is an error for each of its lines.
            "done" | "failed" => {
                let Some((text, deterministic, length, warm_up, observations)) = ran(connection, &run)? else { continue };
                let length = SimTime::from_secs_f64(length);
                let verdicts = crate::expectations::verdicts(catalogue, connection, &run, &text, deterministic, length)?.into_iter().map(|result| (result.id.clone(), result)).collect();
                let on_draft = connection.query_row("SELECT count(*) FROM run_libraries WHERE run = ?1 AND draft_hash IS NOT NULL", [&run], |count| count.get::<_, i64>(0))? > 0;
                let settings = Settings { length, warm_up: SimTime::from_secs_f64(warm_up), observations };
                // A draft changed or thrown away since leaves the model's text as it was, but not what
                // the check ran.
                let as_ran = !on_draft || crate::libraries::same_drafts(catalogue, connection, &run, key).is_ok();
                let model = crate::libraries::load(catalogue, Some(key), &text).ok();
                let mut changed_files = crate::run_files::changed_since(connection, catalogue.folder(), &run)?;
                if let Some(model) = &model {
                    changed_files.extend(crate::run_files::changed_modules(connection, catalogue.folder(), &run, key, model)?);
                }
                let checked = model.filter(|_| as_ran).map(|model| Checked::of(&model, settings));
                checks.finished = Some(Finished { changed_files, run, checked, change, at, verdicts, on_draft });
            }
            // Cancelled or interrupted, it checked nothing.
            _ => {}
        }
    }
    Ok(checks)
}

impl Checks {
    /// Whether an earlier finished check met the line `id` as `text` reads it.
    fn met_earlier(&self, catalogue: &Catalogue, id: &str, text: &str) -> bool {
        let Ok(store) = catalogue.swept_store() else { return false };
        let connection = store.connection();
        self.earlier.iter().any(|run| {
            let Ok(Some((model_text, deterministic, length, _, _))) = ran(connection, run) else { return false };
            crate::expectations::verdicts(catalogue, connection, run, &model_text, deterministic, SimTime::from_secs_f64(length))
                .is_ok_and(|verdicts| verdicts.iter().any(|result| result.id == id && result.text == text && result.verdict == Verdict::Met))
        })
    }

    /// Whether the latest finished check is of the scenario as it is `now`, and the files its code
    /// read and its code itself are as they were.
    fn current(&self, now: &Checked) -> bool {
        self.of_model(now) && self.finished.as_ref().is_some_and(|finished| finished.changed_files.is_empty())
    }

    /// Whether it is of the scenario as the model file has it `now`.
    fn of_model(&self, now: &Checked) -> bool {
        self.finished.as_ref().and_then(|finished| finished.checked.as_ref()).is_some_and(|checked| checked.covers(now))
    }
}

/// The worst of several verdicts, an error first, then not met, undecided and met: `None` of none.
fn worst(verdicts: impl Iterator<Item = Verdict>) -> Option<Verdict> {
    verdicts.max_by_key(|verdict| match verdict {
        Verdict::Met => 0,
        Verdict::Undecided => 1,
        Verdict::NotMet => 2,
        Verdict::Error => 3,
    })
}

/// A scenario's run, as its check starts it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ScenarioRun {
    pub scenario: String,
    pub run: String,
}

/// Starts a check of the scenario `name` of the prepared model at `path`, giving its run.
fn start_check(catalogue: &Catalogue, path: &str, prepared: &Prepared, name: &str) -> Result<String, OperationError> {
    let key = crate::editing::key_of(catalogue, path)?;
    let (ready, run, scenario) = prepare_scenario(catalogue, path, &format!("`{path}`"), prepared, name)?;
    let launch = Launch {
        seed: 0,
        length: run.settings.length,
        warm_up: run.settings.warm_up,
        observations: run.settings.observations,
        deterministic: decided_by_one(&run),
        label: Some(name.to_string()),
        scenario: Some(scenario),
        check: Some(crate::history::newest(catalogue, &key)),
        code_log: false,
        experiment: None,
        variant: None,
        quick: false,
        files: crate::run_files::SharedFiles::new(catalogue.folder()),
    };
    launch_run(catalogue, &key, &ready, launch)
}

/// Whether the scenario's one run decides, as every run would be the same. crabsim can't see
/// whether code draws random numbers, so a scenario given more runs is judged by their intervals.
pub(crate) fn decided_by_one(run: &ToRun) -> bool {
    !run.random && run.settings.observations == 1
}

/// Starts every scenario of the prepared model at `path` that runs by itself, has a line to
/// judge, can run, and wasn't checked, or isn't being checked, as it is now, giving the runs.
pub(crate) fn run_by_themselves(catalogue: &Catalogue, path: &str, prepared: &Prepared) -> Result<Vec<ScenarioRun>, OperationError> {
    let key = crate::editing::key_of(catalogue, path)?;
    let mut started = Vec::new();
    for scenario in &prepared.model.scenarios {
        let Some(Ok(run)) = to_run(&prepared.model, &scenario.name) else { continue };
        if !run.runs_by_itself || run.model.lines().is_empty() {
            continue;
        }
        let checks = checks(catalogue, &key, &scenario.name)?;
        if checks.running.is_empty() && !checks.current(&Checked::of(&run.model, run.settings)) {
            started.push(ScenarioRun { scenario: scenario.name.clone(), run: start_check(catalogue, path, prepared, &scenario.name)? });
        }
    }
    Ok(started)
}

/// As `run_by_themselves`, for a model file that may not be valid, which it leaves alone. A
/// milestone such as releasing a claim never fails for it.
pub(crate) fn run_at_milestone(catalogue: &Catalogue, path: &str) -> Vec<ScenarioRun> {
    let Ok((_, text)) = read_file(catalogue, path) else { return Vec::new() };
    let Ok(prepared) = prepare(catalogue, path, &text) else { return Vec::new() };
    run_by_themselves(catalogue, path, &prepared).unwrap_or_else(|error| {
        log::warn!("`{path}`'s scenarios weren't run: {error}");
        Vec::new()
    })
}

// ---------- The status ----------

/// A scenario as the status gives it.
#[derive(Serialize, JsonSchema)]
pub struct ScenarioStatus {
    pub name: String,
    /// The worst verdict of the agreed lines counting in it, in its latest check: an error, then
    /// not met, undecided and met. Left out while none counts in it or none was judged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// Its latest check was of the scenario as it is now: its model, settings and lines' texts,
    /// whoever agreed what since, and its code and the files that read are as they were.
    pub current: bool,
    /// The run of its latest finished check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// The runs of checks still going.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<String>,
    /// The number of the change in the file's history its latest check saw, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_change: Option<i64>,
    /// When its latest check ended, UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
    /// Not checked since this change, by its number in the history, the oldest made since.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_checked_since: Option<i64>,
    /// What its latest check used that isn't as it was, so it isn't current: CSV files its code
    /// read, and code modules, each by its `.wasm` or by the folder of its edited sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<String>,
    /// How each check of it runs, every default filled in: left out while it can't run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    /// Whether it runs by itself, when the model is opened or released and before an experiment.
    pub runs_by_itself: bool,
    /// In a few words, such as "met by run-4, not checked since change 12".
    pub summary: String,
    /// About how many runs in all would decide its undecided agreed lines, where one would need
    /// more than it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observations_needed: Option<u32>,
    /// What is wrong with its changed values, such as a name nothing has, so it can't run. The
    /// model itself can.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<ModelProblem>,
    /// Its latest check ran on a library draft, on which nothing counts as met.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_library_draft: bool,
    /// crabsim's own notes on its latest check's run, never verdicts (ADR 0030): a gridlock,
    /// objects stuck for good in a cycle, or a timer of user code firing often for the model's
    /// events.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<crate::findings::Finding>,
}

/// A line in one of the scenarios it counts in.
#[derive(Serialize, JsonSchema)]
pub struct LineInScenario {
    pub scenario: String,
    /// Its verdict in the scenario's latest check, if that judged it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// The verdict is of the scenario as it is now, the line unchanged.
    pub current: bool,
    /// What the check found, in the line's unit: the mean, for a limit the extreme, or with
    /// `every` how many instances met it, such as "2 of 12 met".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
    /// Why it couldn't be judged, or what to do next, such as run more observations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Why crabsim works out from the scenario's model, without running it, that it can't be met,
    /// or that it contradicts another expectation, such as a throughput above what a Station can
    /// pass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cannot_be_met: Option<String>,
    /// The run that judged it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// The mean's 95% interval over several observations, in the line's unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci95: Option<[String; 2]>,
    /// About how many runs in all would decide it, when it is undecided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observations_needed: Option<u32>,
    /// For a limit, where it was first broken: when, where, which MU, and for which MUs an object
    /// takes, the MU's class and step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub violation: Option<crate::expectations::ViolationResult>,
    /// Its own request proposes this scenario, or another version of it, which is run once the
    /// request is accepted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub proposed: bool,
}

/// A line as the status gives it: an agreed expectation, or a draft of a request.
#[derive(Serialize, JsonSchema)]
pub struct ExpectationStatus {
    pub id: String,
    pub text: String,
    /// The worst of its verdicts in the scenarios it counts in: left out while one hasn't judged
    /// it, unless another found it not met.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// Every verdict is of its scenario as it is now, the line unchanged.
    pub current: bool,
    /// The scenarios it counts in, with its verdict in each: none for a layout rule.
    pub scenarios: Vec<LineInScenario>,
    /// Of a layout rule, a line about the model itself, judged as it is now without a run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_rule: Option<LayoutRuleStatus>,
    /// Where it comes from; for a reference figure, where it was measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What it takes for granted, such as "two shifts a day".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assumptions: Option<String>,
    /// A reference figure's lowest and highest values that meet its tolerance, in its unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band: Option<[String; 2]>,
    /// An agreed line's request, the one it came from: none for the user's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// A draft's agreed line it replaces once accepted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

impl ExpectationStatus {
    /// The scenarios it can't be met in, as crabsim works out without a run.
    fn cannot(&self) -> impl Iterator<Item = &LineInScenario> {
        self.scenarios.iter().filter(|inside| inside.cannot_be_met.is_some())
    }
}

/// A scenario a request proposes, as the status gives it.
#[derive(Serialize, JsonSchema)]
pub struct ScenarioProposal {
    /// As the model file writes a scenario: its name and what differs from the defaults.
    pub scenario: serde_json::Value,
    /// The scenario it takes the place of once accepted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

/// A scenario as a model file writes it, or a request proposes it, in words for a person: how it
/// runs and its changed values, such as "30d after a warm-up of 1d, 20 runs; Press except Press B:
/// availability 94%".
pub fn scenario_words(scenario: &serde_json::Value) -> String {
    let mut text = scenario["length"].as_str().unwrap_or("1d").to_string();
    if let Some(warm_up) = scenario["warm_up"].as_str() {
        text += &format!(" after a warm-up of {warm_up}");
    }
    text += &match scenario["observations"].as_u64() {
        Some(1) => ", 1 run".to_string(),
        Some(runs) => format!(", {runs} runs"),
        None => ", 10 runs, or 1 where nothing is random".to_string(),
    };
    match scenario["runs_by_itself"].as_bool() {
        Some(true) => text += ", running by itself",
        Some(false) => text += ", not running by itself",
        None => {}
    }
    for row in scenario["changes"].as_array().into_iter().flatten() {
        text += &format!("; {}", changed_value_words(row));
    }
    text
}

/// A scenario's row of changed values in words: which objects, the attribute and its value, such as
/// "Press except Press B: availability 94%".
pub fn changed_value_words(row: &serde_json::Value) -> String {
    let names = |of: &serde_json::Value| -> Vec<String> { ["objects", "classes"].iter().flat_map(|list| of[*list].as_array().into_iter().flatten()).filter_map(|name| Some(name.as_str()?.to_string())).collect() };
    let mut text = if row["all"] == true { "every object".to_string() } else { names(row).join(", ") };
    let except = names(&row["except"]);
    if !except.is_empty() {
        text += &format!(" except {}", except.join(", "));
    }
    text += &format!(": {}", row["attribute"].as_str().unwrap_or("?").replace('_', " "));
    if let Some(profile) = row["profile"].as_str() {
        text += &format!(" of {profile}");
    }
    let value = row["value"].as_str().map_or_else(|| row["value"].to_string(), str::to_string);
    text + " " + &value
}

/// An answer or a note in a request's thread.
#[derive(Serialize, JsonSchema)]
pub struct SaidStatus {
    /// When, UTC.
    pub at: String,
    /// `user`, or the agent by its name.
    pub by: String,
    /// The user's answer: accept, ask_for_changes or decline. Left out for a note of what changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    /// The user's comment or reason, or what a note says changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// A request as the status gives it.
#[derive(Serialize, JsonSchema)]
pub struct RequestStatus {
    pub id: String,
    /// The user's own words, when the user asked for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// Why, when it is an agent's own suggestion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The agent that wrote it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restatement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<crabsim_model::Publish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_library: Option<crabsim_model::UseLibrary>,
    /// The library the agent asks the right to edit, in the model's draft of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<crabsim_model::Grant>,
    /// The `.crablib` or folder whose libraries the agent asks the user to import, with its
    /// choice for each clash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_library: Option<crabsim_model::ImportLibrary>,
    /// The library whose draft of the model's the agent asks the user to throw away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discard_library_draft: Option<crabsim_model::DiscardLibraryDraft>,
    /// waiting, declined, superseded, or once accepted, met when every line of it is met in the
    /// latest check of each scenario it counts in, broken when one met in an earlier check isn't in
    /// the latest, and not_met_yet otherwise.
    pub state: Standing,
    /// Whom a waiting request waits for: the user's answer, or its agent to revise it as asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<WaitingFor>,
    /// Its draft lines: judged while it waits, its record once answered.
    pub drafts: Vec<ExpectationStatus>,
    /// The agreed lines its drafts remove, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removes: Vec<String>,
    /// The scenarios it proposes, new or in the place of the model's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<ScenarioProposal>,
    /// The scenarios it removes, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removes_scenarios: Vec<String>,
    /// What is wrong with its scenarios, or keeps it from being accepted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<ModelProblem>,
    /// Once accepted, the agreed lines that came from it, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    /// Once superseded, the requests that replaced or removed its lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_by: Vec<String>,
    /// The user's answers and the notes of what changed since, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread: Vec<SaidStatus>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetStatusOutput {
    pub path: String,
    /// How many scenarios are met, such as "2 of 3 scenarios met", from the latest checks, which
    /// may be of an earlier version: see `current` in each. One in which no agreed line counts
    /// isn't counted. Then how many agreed layout rules are met, if there are any.
    pub summary: String,
    /// The model has no problems, so it can be checked.
    pub valid: bool,
    /// How many problems it has: validate_model lists them.
    pub problems: usize,
    /// The model's scenarios, the conditions it is checked under, in the model's order.
    pub scenarios: Vec<ScenarioStatus>,
    /// The requests given whole: those waiting, and those `show` names. Every one with `full`.
    pub requests: Vec<RequestStatus>,
    /// The agreed expectations, the only ones a scenario's verdict rests on, given whole: those not met,
    /// undecided, unchecked or that `cannot_be_met`, and those `show` names. Every one with `full`.
    pub expectations: Vec<ExpectationStatus>,
    /// The other requests, declined or accepted, one line each, such as `r3: met, lines e4, e5`:
    /// `show` gives one whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folded_requests: Vec<String>,
    /// The other agreed expectations, met, one line each, such as
    /// `e4: Drain.mus_in since start >= 1440; met in "Without breakdowns": 1440`: `show` gives one
    /// whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folded_expectations: Vec<String>,
    /// For an agent: what the user said in its requests that it hadn't been given, oldest first,
    /// each answer and each change the user made to its drafts. Each is given once, here or by
    /// wait_for_answer. Always empty for the user.
    pub unseen_answers: Vec<crate::answers::NewAnswer>,
    /// For an agent: that changes and runs of the project wait for the user to save them or throw
    /// them away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsaved: Option<String>,
    /// What to do next, in a sentence.
    pub next: String,
    /// The next step as data: its kind, whose move it is, and what it is about, for a front-end
    /// to word it for its reader.
    pub next_step: NextStep,
}

/// Refuses `show` naming an id that is neither a request nor an agreed expectation of `model`.
fn check_show(model: &Model, path: &str, show: &[String]) -> Result<(), OperationError> {
    let unknown: Vec<&str> = show
        .iter()
        .filter(|id| model.request(id).is_none() && !model.expectations.iter().any(|line| &line.id == *id))
        .map(String::as_str)
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    Err(OperationError::invalid_input(format!(
        "`show` names {}, which {} neither a request nor an agreed expectation of `{path}`",
        unknown.join(", "),
        if unknown.len() == 1 { "is" } else { "are" }
    )))
}

/// The status of the model file at `path`, folded unless `full`, with what `show` names whole:
/// folded before an agent is given the answers it hadn't been, so a refusal of `show` takes none.
pub(crate) fn status(catalogue: &Catalogue, path: &str, show: &[String], full: bool) -> Result<GetStatusOutput, OperationError> {
    let (_, text) = read_file(catalogue, path)?;
    crate::editing::note_read(catalogue, path, &text);
    let key = crate::editing::key_of(catalogue, path)?;
    let (model, problems) = crate::libraries::load_what_can_be_read(catalogue, Some(path), &text);
    check_show(&model, path, show)?;
    let hash = crate::edit::model_hash(catalogue, Some(path), &text);
    // The scenarios are worked out only for a model that can run.
    let worked = match &hash {
        Some(hash) if problems.is_empty() => worked_out(hash, &model),
        _ => Default::default(),
    };
    let mut scenarios = Vec::new();
    let mut checked: HashMap<&str, Checks> = HashMap::new();
    for scenario in &model.scenarios {
        let checks = checks(catalogue, &key, &scenario.name)?;
        scenarios.push(scenario_status(catalogue, &key, &model, scenario, worked.scenarios.get(&scenario.name), &checks)?);
        checked.insert(&scenario.name, checks);
    }
    let counted: Vec<&ScenarioStatus> = scenarios.iter().filter(|scenario| model.expectations.iter().any(|line| line.scenarios.contains(&scenario.name))).collect();
    let met = counted.iter().filter(|scenario| scenario.met()).count();
    // The layout rules are judged now, on a model without problems.
    let rules = match &hash {
        Some(hash) if problems.is_empty() => crate::layout_rules::judged(catalogue, &model, hash),
        _ => Default::default(),
    };
    let agreed_rules: Vec<usize> = (0..model.expectations.len()).filter(|&index| model.expectations[index].is_layout_rule()).collect();
    let rules_met = agreed_rules.iter().filter(|&&index| rules.at(LinePlace::Agreed(index)).is_some_and(|judged| judged.verdict == Verdict::Met)).count();
    let told = |met: usize, count: usize, what: &str| (count > 0).then(|| format!("{met} of {count} {what}{} met", if count == 1 { "" } else { "s" }));
    let parts: Vec<String> = [told(met, counted.len(), "scenario"), told(rules_met, agreed_rules.len(), "layout rule")].into_iter().flatten().collect();
    let summary = if parts.is_empty() { "nothing agreed yet".to_string() } else { parts.join(", ") };
    let is_current = |name: &str| scenarios.iter().any(|scenario| scenario.name == name && scenario.current);
    // A line's verdict in a scenario's latest check, if that judged it as it reads now.
    let result_in = |line: &Expectation, name: &str| -> Option<&ExpectationResults> {
        checked.get(name)?.finished.as_ref()?.verdicts.get(&line.id).filter(|result| result.text == line.text)
    };
    // Its verdict over its scenarios, once each judged it.
    let result_of = |line: &Expectation| -> Option<Verdict> {
        if line.is_layout_rule() {
            let index = model.expectations.iter().position(|agreed| agreed.id == line.id)?;
            return rules.at(LinePlace::Agreed(index)).map(|judged| judged.verdict);
        }
        overall(line.scenarios.iter().map(|name| result_in(line, name).map(|result| result.verdict)))
    };
    // `place` is where a line crabsim judges is in the file, none for one that is only a record.
    let line_status = |line: &Expectation, place: Option<LinePlace>, replaces: Option<String>, request: Option<&Request>| {
        let judged = place.is_some();
        let rule = place.and_then(|place| rules.at(place));
        let bounds_of = |name: &str, proposed: bool| -> Option<String> {
            if proposed {
                return worked.proposed.get(&request?.id)?.bounds.get(&line.id).cloned();
            }
            worked.scenarios.get(name)?.as_ref().ok()?.bounds.get(&line.id).cloned()
        };
        let mut band = None;
        let scenarios: Vec<LineInScenario> = line
            .scenarios
            .iter()
            .map(|name| {
                let proposed = judged && request.is_some_and(|request| proposes(request, name));
                let finished = checked.get(name.as_str()).and_then(|checks| checks.finished.as_ref()).filter(|_| judged && !proposed);
                let result = finished.and_then(|finished| finished.verdicts.get(&line.id));
                band = band.take().or_else(|| result.and_then(|result| result.band.clone()));
                LineInScenario {
                    scenario: name.clone(),
                    verdict: result.map(|result| result.verdict),
                    current: is_current(name) && result.is_some_and(|result| result.text == line.text),
                    found: result.and_then(|result| result.extreme.clone().or_else(|| result.mean.clone()).or_else(|| result.met.as_ref().map(|met| format!("{met} met")))),
                    note: result.and_then(|result| result.why.clone().or_else(|| result.advice.clone())),
                    cannot_be_met: if judged { bounds_of(name, proposed) } else { None },
                    run: result.and(finished).map(|finished| finished.run.clone()),
                    ci95: result.and_then(|result| result.ci95.clone()),
                    observations_needed: result.and_then(|result| result.observations_needed),
                    violation: result.and_then(|result| result.violation.clone()),
                    proposed,
                }
            })
            .collect();
        ExpectationStatus {
            id: line.id.clone(),
            text: line.text.clone(),
            verdict: rule.map(|judged| judged.verdict).or_else(|| overall(scenarios.iter().map(|inside| inside.verdict))),
            current: rule.is_some() || !scenarios.is_empty() && scenarios.iter().all(|inside| inside.current),
            scenarios,
            layout_rule: line.is_layout_rule().then(|| rule.map(|judged| LayoutRuleStatus { found: judged.found.clone(), why: judged.why.clone() }).unwrap_or_default()),
            source: line.source.clone(),
            assumptions: line.assumptions.clone(),
            band,
            request: line.request.clone(),
            replaces,
        }
    };
    let expectations: Vec<ExpectationStatus> = model.expectations.iter().enumerate().map(|(index, expectation)| line_status(expectation, Some(LinePlace::Agreed(index)), None, None)).collect();
    // The scenarios requests propose are shown as the file writes them.
    let file: serde_json::Value = if model.requests.iter().any(|request| !request.scenarios.is_empty()) { serde_json::from_str(&model.save()).expect("a saved model is JSON") } else { serde_json::Value::Null };
    let requests: Vec<RequestStatus> = model
        .requests
        .iter()
        .enumerate()
        .map(|(at, request)| {
            let waiting = request.state == RequestState::Waiting;
            let met_before = |line: &Expectation| line.scenarios.iter().any(|name| checked.get(name.as_str()).is_some_and(|checks| checks.met_earlier(catalogue, &line.id, &line.text)));
            let state = model.standing(&request.id, result_of, met_before);
            RequestStatus {
                id: request.id.clone(),
                words: request.words.clone(),
                reason: request.reason.clone(),
                agent: request.agent.clone(),
                restatement: request.restatement.clone(),
                publish: request.publish.clone(),
                use_library: request.use_library.clone(),
                grant: request.grant.clone(),
                import_library: request.import_library.clone(),
                discard_library_draft: request.discard_library_draft.clone(),
                state,
                waiting_for: request.waiting_for(),
                drafts: request
                    .drafts
                    .iter()
                    .enumerate()
                    .filter_map(|(draft, given)| Some(line_status(given.line.as_ref()?, waiting.then_some(LinePlace::Draft { request: at, draft }), given.replaces.clone(), Some(request))))
                    .collect(),
                removes: request.drafts.iter().filter(|draft| draft.line.is_none()).filter_map(|draft| draft.replaces.clone()).collect(),
                scenarios: request
                    .scenarios
                    .iter()
                    .enumerate()
                    .filter_map(|(place, draft)| {
                        draft.scenario.as_ref()?;
                        let mut scenario = file["requests"][model.requests.iter().position(|other| other.id == request.id)?]["scenarios"][place].clone();
                        scenario.as_object_mut()?.remove("replaces");
                        Some(ScenarioProposal { scenario, replaces: draft.replaces.clone() })
                    })
                    .collect(),
                removes_scenarios: request.scenarios.iter().filter(|draft| draft.scenario.is_none()).filter_map(|draft| draft.replaces.clone()).collect(),
                problems: worked.proposed.get(&request.id).map(|proposed| proposed.problems.iter().map(ModelProblem::from).collect()).unwrap_or_default(),
                lines: if request.state == RequestState::Accepted { model.lines_of(&request.id).iter().map(|line| line.id.clone()).collect() } else { Vec::new() },
                superseded_by: if state == Standing::Superseded { model.superseded_by(&request.id) } else { Vec::new() },
                thread: request.thread.iter().map(|said| SaidStatus { at: said.at.clone(), by: said.by.clone(), answer: said.answer, comment: said.comment.clone() }).collect(),
            }
        })
        .collect();
    // An agent checks a model validate_model found valid since its last change (spec issue 353, PR E5).
    let validated = catalogue.source().is_user() || problems.is_empty() && crate::validated::is_marked(catalogue, path, &text)?;
    let (next, next_step) = next_step(catalogue, &model, problems.len(), validated, &scenarios, &requests, &expectations);
    let mut status = GetStatusOutput {
        path: path.to_string(),
        summary,
        valid: problems.is_empty(),
        problems: problems.len(),
        scenarios,
        requests,
        expectations,
        folded_requests: Vec::new(),
        folded_expectations: Vec::new(),
        unseen_answers: Vec::new(),
        unsaved: None,
        next,
        next_step,
    };
    if !full {
        status.fold(show);
    }
    if !catalogue.source().is_user() {
        status.unsaved = catalogue.unsaved_note()?;
        status.unseen_answers = crate::answers::take_unseen(catalogue, path, &model, &catalogue.client_name())?;
    }
    Ok(status)
}

/// The worst of a line's verdicts over its scenarios: none while one hasn't judged it, unless
/// another found it wanting.
fn overall(verdicts: impl Iterator<Item = Option<Verdict>>) -> Option<Verdict> {
    let verdicts: Vec<Option<Verdict>> = verdicts.collect();
    let worst = worst(verdicts.iter().flatten().copied())?;
    (matches!(worst, Verdict::NotMet | Verdict::Error) || verdicts.iter().all(Option::is_some)).then_some(worst)
}

impl ScenarioStatus {
    /// Whether its latest check met every agreed line that counts in it, on published library
    /// versions.
    fn met(&self) -> bool {
        self.verdict == Some(Verdict::Met) && !self.on_library_draft
    }
}

/// The status of `scenario` of `model`, as worked out `now` and as its `checks` found it.
fn scenario_status(catalogue: &Catalogue, key: &str, model: &Model, scenario: &Scenario, now: Option<&Result<Now, Vec<crabsim_model::Problem>>>, checks: &Checks) -> Result<ScenarioStatus, OperationError> {
    let (now, problems) = match now {
        Some(Ok(now)) => (Some(now), Vec::new()),
        Some(Err(problems)) => (None, problems.iter().map(ModelProblem::from).collect()),
        None => (None, Vec::new()),
    };
    let current = now.is_some_and(|now| checks.current(&now.checked));
    let of_model = now.is_some_and(|now| checks.of_model(&now.checked));
    let agreed: Vec<&Expectation> = model.expectations.iter().filter(|line| line.scenarios.contains(&scenario.name)).collect();
    let finished = checks.finished.as_ref();
    let judged = |line: &&Expectation| finished.and_then(|finished| finished.verdicts.get(&line.id));
    let verdict = worst(agreed.iter().filter_map(judged).map(|result| result.verdict));
    let on_library_draft = finished.is_some_and(|finished| finished.on_draft);
    let (not_checked_since, _) = if finished.is_some() && !of_model { crate::history::since(catalogue, key, finished.and_then(|finished| finished.change)) } else { (None, 0) };
    let summary = match finished {
        _ if !problems.is_empty() => "can't run".to_string(),
        None if checks.running.is_empty() => "never run".to_string(),
        None => format!("being run by {}", checks.running.join(", ")),
        Some(finished) => {
            let outcome = match verdict {
                Some(Verdict::Met) if on_library_draft => "met on a library draft".to_string(),
                Some(verdict) => verdict.name().to_string(),
                None if !agreed.is_empty() => "run".to_string(),
                // Drafts count for no scenario's verdict, so "not met" would say a line failed when
                // none had.
                None => match worst(finished.verdicts.values().map(|result| result.verdict)) {
                    None => "run".to_string(),
                    Some(Verdict::Met) => "drafts met".to_string(),
                    Some(_) => "drafts not all met".to_string(),
                },
            };
            let mut summary = format!("{outcome} by {}", finished.run);
            match (of_model, not_checked_since) {
                (true, _) => {}
                (false, Some(change)) => summary += &format!(", not checked since change {change}"),
                (false, None) => summary += ", not checked since it changed",
            }
            if let Some(changed) = crate::run_files::changed_words(&finished.changed_files) {
                summary += &format!(", {changed}");
            }
            if agreed.is_empty() {
                summary += "; nothing agreed counts in it yet";
            }
            if !checks.running.is_empty() {
                summary += &format!("; being run again by {}", checks.running.join(", "));
            }
            summary
        }
    };
    let findings = match finished {
        Some(finished) => crate::findings::of_runs(catalogue.store()?.connection(), std::slice::from_ref(&finished.run))?,
        None => Vec::new(),
    };
    Ok(ScenarioStatus {
        name: scenario.name.clone(),
        verdict,
        current,
        run: finished.map(|finished| finished.run.clone()),
        running: checks.running.clone(),
        checked_change: finished.and_then(|finished| finished.change),
        checked_at: finished.and_then(|finished| finished.at.clone()),
        not_checked_since,
        changed_files: finished.map(|finished| finished.changed_files.clone()).unwrap_or_default(),
        settings: now.map(|now| now.checked.settings),
        runs_by_itself: now.map_or(scenario.runs_by_itself.unwrap_or_default(), |now| now.runs_by_itself),
        summary,
        observations_needed: agreed.iter().filter_map(judged).filter(|result| result.verdict == Verdict::Undecided).filter_map(|result| result.observations_needed).max(),
        problems,
        on_library_draft,
        findings,
    })
}

impl GetStatusOutput {
    /// Folds what is finished into one line each, so an agent reading the status again and again
    /// isn't given every answered request and met line whole each time (issue 58): a declined or
    /// accepted request, and an agreed line met that crabsim doesn't work out can't be met. What
    /// `show` names stays whole.
    fn fold(&mut self, show: &[String]) {
        let shown = |id: &str| show.iter().any(|named| named == id);
        let (whole, folded): (Vec<RequestStatus>, Vec<RequestStatus>) =
            std::mem::take(&mut self.requests).into_iter().partition(|request| request.state == Standing::Waiting || shown(&request.id));
        self.requests = whole;
        self.folded_requests = folded.iter().map(RequestStatus::one_line).collect();
        let (whole, folded): (Vec<ExpectationStatus>, Vec<ExpectationStatus>) = std::mem::take(&mut self.expectations)
            .into_iter()
            .partition(|line| line.verdict != Some(Verdict::Met) || line.cannot().next().is_some() || shown(&line.id));
        self.expectations = whole;
        self.folded_expectations = folded.iter().map(ExpectationStatus::one_line).collect();
    }
}

impl RequestStatus {
    /// A request no longer waiting, in one line: `r3: met, lines e4, e5`, `r5: declined` or
    /// `r2: superseded by r6`.
    fn one_line(&self) -> String {
        let state = match self.state {
            Standing::Waiting => "waiting",
            Standing::Declined => "declined",
            Standing::Superseded => "superseded",
            Standing::Met => "met",
            Standing::Broken => "broken",
            Standing::NotMetYet => "not met yet",
        };
        let mut line = format!("{}: {state}", self.id);
        if !self.superseded_by.is_empty() {
            line += &format!(" by {}", self.superseded_by.join(", "));
        }
        if !self.lines.is_empty() {
            line += &format!(", lines {}", self.lines.join(", "));
        }
        line
    }
}

impl ExpectationStatus {
    /// A line in one line: `e4: Drain.mus_in since start >= 1440; met in "Without breakdowns":
    /// 1440, met in "With breakdowns": 1432`.
    fn one_line(&self) -> String {
        if let Some(rule) = &self.layout_rule {
            let found = rule.found.as_ref().map(|found| format!(": {found}")).unwrap_or_default();
            return format!("{}: {}; {}{found}", self.id, self.text, self.verdict.map_or("not checked", Verdict::name));
        }
        let each: Vec<String> = self
            .scenarios
            .iter()
            .map(|inside| {
                let found = inside.found.as_ref().map(|found| format!(": {found}")).unwrap_or_default();
                format!("{} in \"{}\"{found}", inside.verdict.map_or("not checked", Verdict::name), inside.scenario)
            })
            .collect();
        format!("{}: {}; {}", self.id, self.text, each.join(", "))
    }
}

/// What kind of step the next one is (spec issue 172, PR 4), for a front-end to word it for its
/// reader: get_status's `next` is a sentence for whoever asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NextKind {
    /// The model has problems, which stop it running: validate_model lists them.
    FixProblems,
    /// Nothing is agreed or proposed: agree what the model must achieve.
    Agree,
    /// Drafts of waiting requests, `lines`, can't be met as the model is, as their
    /// `cannot_be_met` says: revise them, or answer the `requests` they are in.
    DraftsCannotBeMet,
    /// Agreed `lines` can't be met as the model is: change the model, or the lines.
    CannotBeMet,
    /// The `requests` wait for their `agent` to revise them as the user asked.
    Revise,
    /// The `requests` wait for the user's answer.
    Answer,
    /// Changed values of `scenarios` are wrong, so these can't run: correct them.
    FixScenario,
    /// The model breaks the agreed layout rules `lines`, or can't be judged by them, as their
    /// `layout_rule` says: change it until it meets them.
    LayoutRules,
    /// Checks of `scenarios` are going.
    WaitForCheck,
    /// Validate the model before running `scenarios`: it changed since validate_model last found
    /// it valid (spec issue 353, PR E5).
    Validate,
    /// Run `scenarios`: they weren't checked as they are now.
    Check,
    /// `lines` are undecided in `scenarios`: more runs would tell, about `observations` in all, or
    /// where that is left out, their figures lie too close to their limits for runs to decide.
    ObserveMore,
    /// `lines` aren't met in `scenarios`: change the model until they are, or the lines if they
    /// can't be.
    ChangeModel,
    /// The latest check of `scenarios` found a gridlock: objects stuck for good in a cycle, as
    /// their `findings` say. Every line may be met, but the model is probably wrong.
    Gridlock,
    /// Every line is met, but on a library draft in `scenarios`: publish it, or use a published
    /// version.
    PublishDraft,
    /// Every agreed line is met in every scenario it counts in.
    Done,
}

/// Whose move the next step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Whose {
    /// The user's: an answer.
    User,
    /// An agent's, named in `agent`: revising its request.
    Agent,
    /// Whoever works on the model, the user or an agent.
    Anyone,
    /// crabsim's: a check is running.
    Crabsim,
    /// Nobody's: there is nothing left to do.
    Nobody,
}

/// The next step as data, beside its sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NextStep {
    pub kind: NextKind,
    pub whose: Whose,
    /// The agent whose move it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The requests it is about, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<String>,
    /// The lines it is about, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    /// The scenarios it is about, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<String>,
    /// About how many runs in all would decide what is undecided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observations: Option<u32>,
}

impl NextStep {
    fn of(kind: NextKind, whose: Whose) -> NextStep {
        NextStep { kind, whose, agent: None, requests: Vec::new(), lines: Vec::new(), scenarios: Vec::new(), observations: None }
    }

    fn requests(mut self, requests: &[&str]) -> NextStep {
        self.requests = requests.iter().map(|id| id.to_string()).collect();
        self
    }

    fn lines(mut self, lines: &[&str]) -> NextStep {
        self.lines = lines.iter().map(|id| id.to_string()).collect();
        self
    }

    fn at(mut self, scenarios: &[&str]) -> NextStep {
        self.scenarios = scenarios.iter().map(|name| name.to_string()).collect();
        self
    }

    fn by(mut self, agent: Option<&str>) -> NextStep {
        self.agent = agent.map(str::to_string);
        self
    }
}

/// What to do next, the first thing that holds the model back: a sentence for whoever asked, and
/// the step as data.
#[allow(clippy::too_many_arguments)]
fn next_step(
    catalogue: &Catalogue,
    model: &Model,
    problems: usize,
    validated: bool,
    scenarios: &[ScenarioStatus],
    requests: &[RequestStatus],
    expectations: &[ExpectationStatus],
) -> (String, NextStep) {
    let agent = !catalogue.source().is_user();
    let me = catalogue.client_name();
    let ids = |found: &[&str]| found.join(", ");
    let them = |found: &[&str]| if found.len() == 1 { "it" } else { "them" };
    if problems > 0 {
        let next = format!("fix the model's {problems} problem{}: validate_model lists them, and syntax gives the form of each kind of line or value", if problems == 1 { "" } else { "s" });
        return (next, NextStep::of(NextKind::FixProblems, Whose::Anyone));
    }
    let waiting: Vec<&RequestStatus> = requests.iter().filter(|request| request.state == Standing::Waiting).collect();
    if expectations.is_empty() && waiting.is_empty() {
        let next = if agent {
            "agree what the model must achieve: propose a request (add_request) with the user's own `words`, or your own suggestion with its `reason`, your restatement and `drafts` crabsim can judge (syntax gives the form of a line, with `kind` expectation or entering_mu, and list_figures the figures), and ask the user to answer it".to_string()
        } else {
            "agree what the model must achieve: write expectations (add_expectations), or tell an agent what you want, and answer the request it proposes".to_string()
        };
        return (next, NextStep::of(NextKind::Agree, Whose::Anyone));
    }
    let named = |names: &[&str]| names.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ");
    let broken: Vec<&ScenarioStatus> = scenarios.iter().filter(|scenario| !scenario.problems.is_empty()).collect();
    if let Some(first) = broken.first() {
        let names: Vec<&str> = broken.iter().map(|scenario| scenario.name.as_str()).collect();
        let how = if agent { "propose its correction in a request (add_request with `scenarios`, `replaces` naming it), or change the model so it fits" } else { "correct it (set_scenario), or change the model so it fits" };
        let next = format!("{} can't run: {}. {how}", named(&names), first.problems[0].message);
        return (next, NextStep::of(NextKind::FixScenario, Whose::Anyone).at(&names));
    }
    // What can't be accepted or met is better revised before the user answers, and replaced once
    // agreed.
    if let Some(request) = waiting.iter().find(|request| !request.problems.is_empty()) {
        let next = format!("{} can't be accepted, or run once it is, as it stands: {}. {}", request.id, request.problems[0].message, if agent { "Revise it (set_draft, remove_draft, add_draft) before the user answers" } else { "Ask for changes, or decline it" });
        let step = if request.waiting_for == Some(WaitingFor::User) { NextStep::of(NextKind::DraftsCannotBeMet, Whose::User) } else { NextStep::of(NextKind::DraftsCannotBeMet, Whose::Agent).by(request.agent.as_deref()) };
        return (next, step.requests(&[request.id.as_str()]));
    }
    let drafts_cannot: Vec<(&str, &RequestStatus)> =
        waiting.iter().flat_map(|request| request.drafts.iter().filter(|draft| draft.cannot().next().is_some()).map(move |draft| (draft.id.as_str(), *request))).collect();
    if !drafts_cannot.is_empty() {
        let lines: Vec<&str> = drafts_cannot.iter().map(|(line, _)| *line).collect();
        let mut of: Vec<&str> = drafts_cannot.iter().map(|(_, request)| request.id.as_str()).collect();
        of.dedup();
        let (these, it) = (ids(&lines), them(&lines));
        let next = if agent {
            format!("crabsim works out that {these}, drafted in {}, can't be met as the model is, as `cannot_be_met` says: change the model or revise {it} (set_draft; syntax gives the form of a line) before the user answers", ids(&of))
        } else {
            format!("crabsim works out that {these}, which {} proposes, can't be met as the model is, as `cannot_be_met` says: ask for changes, decline it, or change the model", ids(&of))
        };
        // The user's move while one of them waits for an answer, its agent's while it revises.
        let step = if drafts_cannot.iter().any(|(_, request)| request.waiting_for == Some(WaitingFor::User)) {
            NextStep::of(NextKind::DraftsCannotBeMet, Whose::User)
        } else {
            NextStep::of(NextKind::DraftsCannotBeMet, Whose::Agent).by(drafts_cannot[0].1.agent.as_deref())
        };
        return (next, step.requests(&of).lines(&lines));
    }
    let agreed_cannot: Vec<&str> = expectations.iter().filter(|expectation| expectation.cannot().next().is_some()).map(|expectation| expectation.id.as_str()).collect();
    if !agreed_cannot.is_empty() {
        let (these, it) = (ids(&agreed_cannot), them(&agreed_cannot));
        let next = if agent {
            format!("crabsim works out that {these} can't be met as the model is, as `cannot_be_met` says: change the model, or propose a request whose drafts replace or remove {it}, giving your reason, and tell your user")
        } else {
            format!("crabsim works out that {these} can't be met as the model is, as `cannot_be_met` says: change the model, or change or remove {it}")
        };
        return (next, NextStep::of(NextKind::CannotBeMet, Whose::Anyone).lines(&agreed_cannot));
    }
    let for_agent: Vec<&RequestStatus> = waiting.iter().copied().filter(|request| request.waiting_for == Some(WaitingFor::Agent)).collect();
    if agent && let Some(request) = for_agent.iter().find(|request| request.agent.as_deref().is_none_or(|author| author == me)) {
        let asked = model.request(&request.id).and_then(|request| request.changes_asked()).unwrap_or_default();
        let next = format!("revise {} as the user asked: \"{asked}\" (revise_request, add_draft, set_draft, remove_draft; syntax gives the form of a line); then it waits for the user's answer again", request.id);
        return (next, NextStep::of(NextKind::Revise, Whose::Agent).by(request.agent.as_deref()).requests(&[request.id.as_str()]));
    }
    let for_user: Vec<&str> = waiting.iter().filter(|request| request.waiting_for == Some(WaitingFor::User)).map(|request| request.id.as_str()).collect();
    if !for_user.is_empty() {
        let these = ids(&for_user);
        let next = if agent {
            format!("ask the user to answer {these}: accept, ask for changes or decline, in crabsim's Status window or with `crabsim answer`, then call wait_for_answer, which returns as soon as the user answers. Building may go on meanwhile")
        } else {
            format!("answer {these}: accept if it says what you want, ask for changes, or decline it, saying why")
        };
        return (next, NextStep::of(NextKind::Answer, Whose::User).requests(&for_user));
    }
    if model.expectations.is_empty() {
        let these: Vec<&str> = for_agent.iter().map(|request| request.id.as_str()).collect();
        let waits = if these.len() == 1 { "waits" } else { "wait" };
        let next = if agent {
            format!("{} {waits} for the agent that wrote it to revise it, and nothing is agreed yet: propose what you want as a request of your own", ids(&these))
        } else {
            format!("{} {waits} for the agent that wrote it to work in the changes you asked for", ids(&these))
        };
        let author = for_agent.first().and_then(|request| request.agent.as_deref());
        return (next, NextStep::of(NextKind::Revise, Whose::Agent).by(author).requests(&these));
    }
    // Known without a run, and mending one changes what a run would find.
    let rules: Vec<&ExpectationStatus> = expectations.iter().filter(|line| line.layout_rule.is_some() && line.verdict != Some(Verdict::Met)).collect();
    if let Some(first) = rules.first() {
        let lines: Vec<&str> = rules.iter().map(|line| line.id.as_str()).collect();
        let (is, it) = if lines.len() == 1 { ("is", "it") } else { ("are", "them") };
        let rule = first.layout_rule.as_ref().expect("filtered above");
        let otherwise = if agent { format!("propose a request replacing {it}, saying why") } else { format!("change {it}") };
        let next = format!("change the model until the layout rule{} {} {is} met, or if that can't be, {otherwise}. {}", if lines.len() == 1 { "" } else { "s" }, ids(&lines), crate::layout_rules::unmet(&first.text, rule.found.as_deref(), rule.why.as_deref()));
        return (next, NextStep::of(NextKind::LayoutRules, Whose::Anyone).lines(&lines));
    }
    // Only the scenarios an agreed line counts in hold the model back.
    let counted: Vec<&ScenarioStatus> = scenarios.iter().filter(|scenario| model.expectations.iter().any(|line| line.scenarios.contains(&scenario.name))).collect();
    let names_of = |of: &[&ScenarioStatus]| -> Vec<String> { of.iter().map(|scenario| scenario.name.clone()).collect() };
    let running: Vec<&ScenarioStatus> = counted.iter().copied().filter(|scenario| !scenario.running.is_empty()).collect();
    if !running.is_empty() {
        let names = names_of(&running);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let runs: Vec<&str> = running.iter().flat_map(|scenario| scenario.running.iter().map(String::as_str)).collect();
        let next = format!("wait for {} of {} to end (run_status), then read get_status again", ids(&runs), named(&names));
        return (next, NextStep::of(NextKind::WaitForCheck, Whose::Crabsim).at(&names));
    }
    // The lines wanting in the scenarios whose checks are of the model as it is.
    let wanting = |of: &[Verdict]| -> (Vec<String>, Vec<&str>) {
        let inside = |line: &ExpectationStatus, name: &str| line.scenarios.iter().any(|inside| inside.scenario == name && inside.verdict.is_some_and(|verdict| of.contains(&verdict)));
        let at: Vec<&ScenarioStatus> = counted.iter().copied().filter(|scenario| scenario.current && expectations.iter().any(|line| inside(line, &scenario.name))).collect();
        let lines = expectations.iter().filter(|line| at.iter().any(|scenario| inside(line, &scenario.name))).map(|line| line.id.as_str()).collect();
        (names_of(&at), lines)
    };
    let gridlock = |names: &[&str]| counted.iter().filter(|scenario| names.contains(&scenario.name.as_str())).flat_map(|scenario| &scenario.findings).find(|finding| finding.kind == "gridlock");
    let (at, failing) = wanting(&[Verdict::NotMet, Verdict::Error]);
    if !failing.is_empty() {
        let at: Vec<&str> = at.iter().map(String::as_str).collect();
        let (is, it) = if failing.len() == 1 { ("is", "it") } else { ("are", "them") };
        let mut next = if agent {
            format!("change the model until {} {is} met in {}, or if it can't be, propose a request replacing {it}, saying why", ids(&failing), named(&at))
        } else {
            format!("change the model until {} {is} met in {}, or change {it} if it can't be", ids(&failing), named(&at))
        };
        if let Some(finding) = gridlock(&at) {
            next += &format!(". Its check found a {}", finding.says);
        }
        return (next, NextStep::of(NextKind::ChangeModel, Whose::Anyone).at(&at).lines(&failing));
    }
    let stale: Vec<&ScenarioStatus> = counted.iter().copied().filter(|scenario| !scenario.current).collect();
    if !stale.is_empty() {
        let names = names_of(&stale);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        if !validated {
            let next = format!("validate the model: validate_model with its `path` checks it and its code whole, as it changed since it was last found valid; then run {} with run_scenarios", named(&names));
            return (next, NextStep::of(NextKind::Validate, Whose::Anyone).at(&names));
        }
        let next = format!("run {}: run_scenarios with `names`, or without for every scenario", named(&names));
        return (next, NextStep::of(NextKind::Check, Whose::Anyone).at(&names));
    }
    let (at, undecided) = wanting(&[Verdict::Undecided]);
    if !undecided.is_empty() {
        let at: Vec<&str> = at.iter().map(String::as_str).collect();
        let needed = counted.iter().filter(|scenario| at.contains(&scenario.name.as_str())).filter_map(|scenario| scenario.observations_needed).max();
        let is = if undecided.len() == 1 { "is" } else { "are" };
        let what = format!("{} {is} undecided in {}", ids(&undecided), named(&at));
        let (next, observations) = match needed.filter(|needed| *needed <= MAX_OBSERVATIONS) {
            Some(needed) if agent => (format!("{what}: about {needed} runs in all would decide it. Propose that many in a request (add_request with a scenario whose `replaces` names it and `observations` {needed})"), Some(needed)),
            Some(needed) => (format!("{what}: about {needed} runs in all would decide it. Give the scenario that many (set_scenario) and run it"), Some(needed)),
            None if needed.is_some() => (format!("{what}: its figure lies too close to its limit for 10,000 runs to decide. Change the model, or ask the user about the limit"), None),
            None => (format!("{what}: it holds in some runs and not in others. Change the model until it holds in all, or ask the user about the line"), None),
        };
        let mut step = NextStep::of(NextKind::ObserveMore, Whose::Anyone).at(&at).lines(&undecided);
        step.observations = observations;
        return (next, step);
    }
    let all = names_of(&counted);
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    if let Some(finding) = gridlock(&all) {
        let at: Vec<&str> = counted.iter().filter(|scenario| scenario.findings.iter().any(|finding| finding.kind == "gridlock")).map(|scenario| scenario.name.as_str()).collect();
        let next = format!("every line is met, but the check of {} found a {}. Change the model so the cycle can't jam, such as with a buffer or by keeping the flows apart, unless it is meant to", named(&at), finding.says);
        return (next, NextStep::of(NextKind::Gridlock, Whose::Anyone).at(&at));
    }
    let on_draft: Vec<&str> = counted.iter().filter(|scenario| scenario.on_library_draft).map(|scenario| scenario.name.as_str()).collect();
    if !on_draft.is_empty() {
        let next = format!("every line is met in {}, but on a library draft, which can still change: publish it, then run them again", named(&on_draft));
        return (next, NextStep::of(NextKind::PublishDraft, Whose::Anyone).at(&on_draft));
    }
    let everywhere = if counted.is_empty() { "" } else { " in every scenario it counts in" };
    (format!("nothing: every agreed expectation is met{everywhere}"), NextStep::of(NextKind::Done, Whose::Nobody))
}

// --- run_scenarios ---

pub struct RunScenarios;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunScenariosInput {
    /// Such as `line.json`.
    pub path: String,
    /// The scenarios to run, such as `["With breakdowns"]`: every one when left out.
    #[serde(default)]
    pub names: Vec<String>,
    /// Seconds to wait, from 1 to 60, for the runs to end before answering. Left out, the answer
    /// comes at once.
    pub wait: Option<u32>,
    /// Requests and agreed expectations to give whole in `status`, by id, as get_status's `show`.
    #[serde(default)]
    pub show: Vec<String>,
    /// Gives every request and expectation in `status` whole, as get_status's `full`.
    #[serde(default)]
    pub full: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct RunScenariosOutput {
    /// Each scenario's run: run_results gives its figures and verdicts.
    pub runs: Vec<ScenarioRun>,
    /// Those started now, by scenario: the others were already checked, or being checked, as they
    /// are.
    pub started: Vec<String>,
    /// Where the model stands, as get_status says, once the runs ended or the wait was up.
    pub status: GetStatusOutput,
}

impl Operation for RunScenarios {
    const NAME: &'static str = "run_scenarios";
    const DESCRIPTION: &'static str = "Checks a model file in its scenarios (ADR 0043), the conditions the user defined: each has a length, a warm-up, a number of runs and changed values, such as breakdowns off. Each one is a run of the model with its values, judging every line that counts in it, agreed or a waiting request's draft, though only agreed ones make its verdict, the worst of theirs. A scenario already checked as it is now gives that run rather than a new one. Scenarios that run by themselves, by default those where nothing is random, also run when an agent releases its claim and before an experiment. Its `status` is get_status's.";
    const EFFECT: Effect = Effect::Additive;
    type Input = RunScenariosInput;
    type Output = RunScenariosOutput;

    fn run(catalogue: &Catalogue, input: RunScenariosInput) -> Result<RunScenariosOutput, OperationError> {
        if input.wait.is_some_and(|wait| !(1..=60).contains(&wait)) {
            return Err(OperationError::invalid_input("`wait` must be from 1 to 60 seconds"));
        }
        let (_, text) = read_file(catalogue, &input.path)?;
        let prepared = prepare(catalogue, &input.path, &text)?;
        check_show(&prepared.model, &input.path, &input.show)?;
        let key = crate::editing::key_of(catalogue, &input.path)?;
        let all: Vec<String> = prepared.model.scenarios.iter().map(|scenario| scenario.name.clone()).collect();
        if all.is_empty() {
            return Err(OperationError::invalid_input(format!("`{}` has no scenario to run: propose one in a request (add_request with `scenarios`)", input.path)));
        }
        let mut names = if input.names.is_empty() { all } else { input.names.clone() };
        let mut seen = std::collections::HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
        // What each comes to, every one looked at before any starts, so a refusal starts none.
        let mut planned: Vec<(String, Option<String>)> = Vec::new();
        for name in names {
            let known = match to_run(&prepared.model, &name) {
                Some(Ok(run)) => {
                    let mut checks = checks(catalogue, &key, &name)?;
                    match checks.running.pop() {
                        Some(run) => Some(run),
                        None if checks.current(&Checked::of(&run.model, run.settings)) => checks.finished.map(|finished| finished.run),
                        None => None,
                    }
                }
                // Refused as running it would be, naming what is wrong.
                _ => {
                    prepare_scenario(catalogue, &input.path, &format!("`{}`", input.path), &prepared, &name)?;
                    None
                }
            };
            planned.push((name, known));
        }
        if planned.iter().any(|(_, known)| known.is_none()) {
            // A new check is of a model validate_model found valid since its last change (spec
            // issue 353, PR E5); one running or current is given as it is.
            crate::validated::needed(catalogue, &input.path, &text, "running its scenarios")?;
        }
        let mut runs = Vec::new();
        let mut started = Vec::new();
        for (scenario, known) in planned {
            let run = match known {
                Some(run) => run,
                None => {
                    started.push(scenario.clone());
                    start_check(catalogue, &input.path, &prepared, &scenario)?
                }
            };
            runs.push(ScenarioRun { scenario, run });
        }
        if let Some(wait) = input.wait {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(u64::from(wait));
            while runs.iter().any(|run| catalogue.jobs_status(&run.run).is_some_and(|state| matches!(state, crate::RunState::Queued | crate::RunState::Running)))
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        Ok(RunScenariosOutput { runs, started, status: status(catalogue, &input.path, &input.show, input.full)? })
    }
}

// --- get_status ---

pub struct GetStatus;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetStatusInput {
    /// Such as `line.json`.
    pub path: String,
    /// Requests and agreed expectations to give whole, by id, such as `["r3", "e7"]`, which are
    /// otherwise folded into one line each once finished.
    #[serde(default)]
    pub show: Vec<String>,
    /// Gives every request and expectation whole, folding none, as crabsim's window does.
    #[serde(default)]
    pub full: bool,
}

impl Operation for GetStatus {
    const NAME: &'static str = "get_status";
    const DESCRIPTION: &'static str = "Says where a model file stands (ADR 0030), in one call to start a session with: how many of its scenarios are met, each scenario (ADR 0043) with its verdict, its latest check's run, whether that was of the scenario as it is now or `not_checked_since` which change, and how it runs, every request with its state (waiting, for the user or for its agent to revise it; declined; superseded; or once accepted met, broken or not_met_yet), its drafts with their verdicts, the scenarios it proposes and its thread of the user's answers, every agreed expectation with its verdict in each of its scenarios, a layout rule's of the model itself, and, for lines and drafts alike, where crabsim works out without running it that one can't be met there or contradicts another, `cannot_be_met` with why, and `next`, what to do next. What is finished comes folded, one line each: a declined or accepted request in `folded_requests`, an agreed expectation met in `folded_expectations`; `show` gives the ones it names whole, and `full` every one. Reading the status counts as reading the model again after someone else changed it.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetStatusInput;
    type Output = GetStatusOutput;

    fn run(catalogue: &Catalogue, input: GetStatusInput) -> Result<GetStatusOutput, OperationError> {
        status(catalogue, &input.path, &input.show, input.full)
    }
}
