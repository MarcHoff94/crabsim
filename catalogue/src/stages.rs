//! Stages (ADR 0030): how far a model is checked, draft, verified or validated, which crabsim
//! works out from the checks it keeps in the results store, never from the model file, so a check
//! never changes the model. A check of a stage is one run for each set of settings its lines are
//! checked with, agreed expectations and the drafts of waiting requests alike: deterministic for
//! verification, with randomness for validation. Only agreed lines count for a stage.
//!
//! A check is current while the model and its lines' text and settings are as it checked them,
//! whoever agreed what since (ADR 0030, amended on 2026-11-28): the user's answer to a request
//! never makes it stale. Verification runs on request, when an agent releases its claim on a
//! model, when the window opens one and before an experiment, each time only if the model wasn't
//! checked as it is now. Validation runs on request. `get_status` gives an agent or the user
//! everything in one place: the stage, the requests with their drafts and thread, each agreed
//! line's verdict and the next step.

use crate::error::OperationError;
use crate::expectations::ExpectationResults;
use crate::jobs::{launch_run, prepare, CheckPart, Launch, Prepared};
use crate::model_files::read_file;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim::SimTime;
use crabsim_model::expect::Verdict;
use crabsim_model::{Answer, CheckStage, Expectation, Model, RequestState, Settings, Standing, WaitingFor};
use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<CheckStageOperation>(), entry::<GetStatus>()]
}

/// How far a model is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Not verified: unchecked, or a verification expectation not met.
    Draft,
    /// Its latest verification met every accepted verification expectation.
    Verified,
    /// Verified, and its latest validation met every accepted validation expectation.
    Validated,
}

/// A stage's latest finished check, from the store.
struct Finished {
    runs: Vec<String>,
    /// The model the check ran, as the store keeps it.
    model: Option<Model>,
    change: Option<i64>,
    /// When its last run ended, UTC.
    at: Option<String>,
    /// Each line's verdict, by id.
    verdicts: HashMap<String, ExpectationResults>,
    /// The run that judged each line, by id.
    judged_by: HashMap<String, String>,
    /// A run of it used a library draft: its verdicts show, but no stage rests on a draft, which
    /// can change under them (ADR 0040, spec issue 339, question 4).
    drafts: bool,
}

/// A run of an earlier finished check: its id, the model it ran, whether deterministic, and its
/// length.
type EarlierRun = (String, String, bool, f64);

/// A stage's checks of a model file: the latest finished one, the earlier finished ones newest
/// first, and the runs still going.
struct Checks {
    finished: Option<Finished>,
    earlier: Vec<Vec<EarlierRun>>,
    running: Vec<String>,
}

/// How many earlier checks a request's line is looked for in, to say whether it was met before.
const EARLIER_CHECKS: usize = 20;

/// The checks of `stage` of the model file whose key is `key`.
fn checks(catalogue: &Catalogue, key: &str, stage: CheckStage) -> Result<Checks, OperationError> {
    let store = catalogue.swept_store()?;
    let connection = store.connection();
    let mut statement = connection.prepare(
        "SELECT id, check_number, state, model_text, model_hash, deterministic, length_s, checked_change, finished FROM runs WHERE model_path = ?1 AND stage = ?2 AND check_number IS NOT NULL ORDER BY check_number DESC, number",
    )?;
    type Row = (String, i64, String, String, String, bool, f64, Option<i64>, Option<String>);
    let rows: Vec<Row> = statement
        .query_map(params![key, stage.name()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?)))?
        .collect::<Result<_, _>>()?;
    let mut checks = Checks { finished: None, earlier: Vec::new(), running: Vec::new() };
    let mut at = 0;
    while at < rows.len() {
        let number = rows[at].1;
        let check: Vec<&Row> = rows[at..].iter().take_while(|row| row.1 == number).collect();
        at += check.len();
        let states: Vec<&str> = check.iter().map(|row| row.2.as_str()).collect();
        if states.iter().any(|state| matches!(*state, "queued" | "running")) {
            if checks.finished.is_none() {
                checks.running.extend(check.iter().map(|row| row.0.clone()));
            }
            continue;
        }
        // Cancelled or interrupted, it checked nothing.
        if states.iter().any(|state| !matches!(*state, "done" | "failed")) {
            continue;
        }
        if checks.finished.is_some() {
            if checks.earlier.len() < EARLIER_CHECKS {
                checks.earlier.push(check.iter().map(|row| (row.0.clone(), row.3.clone(), row.5, row.6)).collect());
            }
            continue;
        }
        let mut verdicts = HashMap::new();
        let mut judged_by = HashMap::new();
        for row in &check {
            for result in crate::expectations::verdicts(connection, &row.0, &row.3, row.5, SimTime::from_secs_f64(row.6))? {
                judged_by.insert(result.id.clone(), row.0.clone());
                verdicts.insert(result.id.clone(), result);
            }
            // A run that failed judged nothing, which is an error for each of its lines.
        }
        let first = check[0];
        let at = check.iter().filter_map(|row| row.8.clone()).max();
        let drafts = check.iter().any(|row| connection.query_row("SELECT count(*) FROM run_libraries WHERE run = ?1 AND draft_hash IS NOT NULL", [&row.0], |count| count.get::<_, i64>(0)).unwrap_or(0) > 0);
        checks.finished = Some(Finished { runs: check.iter().map(|row| row.0.clone()).collect(), model: crate::libraries::load(catalogue, Some(key), &first.3).ok(), change: first.7, at, verdicts, judged_by, drafts });
    }
    Ok(checks)
}

impl Checks {
    /// Whether an earlier finished check met the line `id` as `text` reads it.
    fn met_earlier(&self, catalogue: &Catalogue, id: &str, text: &str) -> bool {
        let Ok(store) = catalogue.swept_store() else { return false };
        self.earlier.iter().flatten().any(|(run, model_text, deterministic, length)| {
            crate::expectations::verdicts(store.connection(), run, model_text, *deterministic, SimTime::from_secs_f64(*length))
                .is_ok_and(|verdicts| verdicts.iter().any(|result| result.id == id && result.text == text && result.verdict == Verdict::Met))
        })
    }
}

/// What a check's being current rests on, beyond its lines: the model but for its requests,
/// expectations and stage settings, as a hash.
fn model_part(model: &Model) -> String {
    let mut part = model.clone();
    part.requests.clear();
    part.expectations.clear();
    part.stages = Default::default();
    crate::edit::hash(&part.save())
}

/// The lines of `stage` in `model`, agreed and drafts alike, each by id with its text and settings.
fn stage_lines(model: &Model, stage: CheckStage) -> HashMap<String, (String, Settings)> {
    model
        .lines()
        .iter()
        .enumerate()
        .filter(|(_, line)| line.expectation.stage == stage)
        .map(|(index, line)| (line.expectation.id.clone(), (line.expectation.text.clone(), model.settings_of(index))))
        .collect()
}

impl Finished {
    /// Whether the check is of `now` at `stage`: the same model, `part` being its hash, and every
    /// line of the stage it has now checked with the same text and settings. Who agreed what
    /// doesn't matter, nor a line taken out since, whose verdict just isn't needed.
    fn current_for(&self, now: &Model, part: &str, stage: CheckStage) -> bool {
        let Some(checked) = &self.model else { return false };
        if model_part(checked) != part {
            return false;
        }
        let then = stage_lines(checked, stage);
        stage_lines(now, stage).iter().all(|(id, line)| then.get(id) == Some(line))
    }

    /// How this check went for `stage` as the model is now, for its summary, and whether nothing
    /// of the stage is agreed: met or not met by the agreed lines it judged; with nothing agreed,
    /// how the waiting drafts it judged went, since drafts count for no stage, so "not met" would
    /// say a line failed when none had.
    fn outcome(&self, now: &Model, stage: CheckStage) -> (&'static str, bool) {
        let agreed = now.expectations.iter().filter(|expectation| expectation.stage == stage);
        if agreed.clone().next().is_some() {
            let judged = agreed.clone().any(|expectation| self.verdicts.contains_key(&expectation.id));
            return (
                if !judged {
                    "checked"
                } else if self.passed(now, stage) {
                    "met"
                } else if self.drafts && self.all_met(now, stage) {
                    "met on a library draft"
                } else {
                    "not met"
                },
                false,
            );
        }
        let lines = now.lines();
        let drafts: Vec<Verdict> = lines
            .iter()
            .filter(|line| matches!(line.place, crabsim_model::LinePlace::Draft { .. }) && line.expectation.stage == stage)
            .filter_map(|line| self.verdicts.get(&line.expectation.id).map(|result| result.verdict))
            .collect();
        let outcome = if drafts.is_empty() {
            "checked"
        } else if drafts.iter().all(|verdict| *verdict == Verdict::Met) {
            "drafts met"
        } else {
            "drafts not all met"
        };
        (outcome, true)
    }

    /// Whether every line of `stage` agreed in `now` that this check judged is met, and there is
    /// one at least, on published library versions. Drafts, of lines or libraries, count for no
    /// stage.
    fn passed(&self, now: &Model, stage: CheckStage) -> bool {
        !self.drafts && self.all_met(now, stage)
    }

    /// Whether every line of `stage` agreed in `now` that this check judged is met, and there is
    /// one at least.
    fn all_met(&self, now: &Model, stage: CheckStage) -> bool {
        let judged: Vec<&ExpectationResults> = now.expectations.iter().filter(|expectation| expectation.stage == stage).filter_map(|expectation| self.verdicts.get(&expectation.id)).collect();
        !judged.is_empty() && judged.iter().all(|result| result.verdict == Verdict::Met)
    }
}

/// Starts a check of `stage` of the prepared model at `path`, one run for each of its settings,
/// giving the runs. Refused if the stage has no expectations.
pub(crate) fn start_check(catalogue: &Catalogue, path: &str, prepared: &Prepared, stage: CheckStage) -> Result<Vec<String>, OperationError> {
    let key = crate::editing::key_of(catalogue, path)?;
    let groups = prepared.model.checks_of(stage);
    if groups.is_empty() {
        return Err(OperationError::invalid_input(format!(
            "`{path}` has no {} expectations to check, agreed or drafts of a waiting request: propose them in a request (add_request){}",
            stage.name(),
            if stage == CheckStage::Validation { ", with `stage` validation" } else { "" }
        )));
    }
    let change = crate::history::newest(catalogue, &key);
    let mut runs = Vec::new();
    let mut number = None;
    for (settings, judged) in groups {
        let launch = Launch {
            seed: 0,
            length: settings.length,
            warm_up: settings.warm_up,
            observations: settings.observations,
            deterministic: stage == CheckStage::Verification,
            label: Some(stage.name().to_string()),
            check: Some(CheckPart { stage, number, change, judged }),
            code_log: false,
            experiment: None,
            variant: None,
            quick: false,
        };
        let id = launch_run(catalogue, &key, prepared, launch)?;
        number = number.or_else(|| crate::jobs::run_number(&id).ok());
        runs.push(id);
    }
    Ok(runs)
}

/// Starts verifying the prepared model at `path` if it has verification expectations and isn't
/// verified, or being verified, as it is now, giving the runs started.
pub(crate) fn verify_if_unchecked(catalogue: &Catalogue, path: &str, prepared: &Prepared) -> Result<Vec<String>, OperationError> {
    if prepared.model.checks_of(CheckStage::Verification).is_empty() {
        return Ok(Vec::new());
    }
    let key = crate::editing::key_of(catalogue, path)?;
    let checks = checks(catalogue, &key, CheckStage::Verification)?;
    let part = model_part(&prepared.model);
    if !checks.running.is_empty() || checks.finished.as_ref().is_some_and(|finished| finished.current_for(&prepared.model, &part, CheckStage::Verification)) {
        return Ok(Vec::new());
    }
    start_check(catalogue, path, prepared, CheckStage::Verification)
}

/// As `verify_if_unchecked`, for a model file that may not be valid, which it leaves alone. A
/// milestone such as releasing a claim never fails for it.
pub(crate) fn verify_at_milestone(catalogue: &Catalogue, path: &str) -> Vec<String> {
    let Ok((_, text)) = read_file(catalogue, path) else { return Vec::new() };
    let Ok(prepared) = prepare(catalogue, path, &text) else { return Vec::new() };
    verify_if_unchecked(catalogue, path, &prepared).unwrap_or_else(|error| {
        log::warn!("`{path}` wasn't verified: {error}");
        Vec::new()
    })
}

// ---------- The status ----------

/// A stage's check as the status gives it.
#[derive(Serialize, JsonSchema)]
pub struct StageCheck {
    /// Its latest check met every line of the stage agreed now that it judged.
    pub passed: bool,
    /// The runs of its latest finished check, one for each of its settings.
    pub runs: Vec<String>,
    /// The runs of a check still going.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<String>,
    /// The latest check was of the model as it is now, with its lines' text and settings, whoever
    /// agreed what since.
    pub current: bool,
    /// The number of the change in the file's history the latest check saw, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_change: Option<i64>,
    /// When the latest check ended, UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
    /// Not checked since this change, by its number in the history, the oldest made since.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_checked_since: Option<i64>,
    /// How many changes were made since the latest check.
    pub changes_since: u32,
    /// How the stage's checks run, where its lines don't say otherwise.
    pub settings: Settings,
    /// In a few words, such as "met by run-4, not checked since change 12".
    pub summary: String,
    /// crabsim's own notes on its latest check's runs, never verdicts (ADR 0030): a gridlock,
    /// objects stuck for good in a cycle, or a timer of user code firing often for the model's
    /// events. They change no stage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<crate::findings::Finding>,
}

/// A line as the status gives it: an agreed expectation, or a draft of a request.
#[derive(Serialize, JsonSchema)]
pub struct ExpectationStatus {
    pub id: String,
    pub text: String,
    pub stage: CheckStage,
    /// Its verdict in its stage's latest check, if that judged it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// The verdict is of the model as it is now, the line unchanged.
    pub current: bool,
    /// What the check found, in the line's unit: the mean, for a limit the extreme, or with
    /// `every` how many instances met it, such as "2 of 12 met".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
    /// Why it couldn't be judged, or what to do next, such as run more observations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Why crabsim works out from the model, without running it, that it can't be met, or that
    /// it contradicts another expectation, such as a throughput above what a Station can pass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cannot_be_met: Option<String>,
    /// Where it comes from; for a reference figure, where it was measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What it takes for granted, such as "two shifts a day".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assumptions: Option<String>,
    /// How its check runs, given only where the line's own settings differ from its stage's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    /// The run of its stage's latest check that judged it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// An experiment's 95% interval of the mean, in the line's unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci95: Option<[String; 2]>,
    /// A reference figure's lowest and highest values that meet its tolerance, in its unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band: Option<[String; 2]>,
    /// For a limit, where it was first broken: when, where, which MU, and for which MUs an object
    /// takes, the MU's class and step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub violation: Option<crate::expectations::ViolationResult>,
    /// An agreed line's request, the one it came from: none for the user's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// A draft's agreed line it replaces once accepted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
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
    /// waiting, declined, superseded, or once accepted, met when every line of it is met in its
    /// stage's latest check, broken when one met in an earlier check isn't in the latest, and
    /// not_met_yet otherwise.
    pub state: Standing,
    /// Whom a waiting request waits for: the user's answer, or its agent to revise it as asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<WaitingFor>,
    /// Its draft lines: judged while it waits, its record once answered.
    pub drafts: Vec<ExpectationStatus>,
    /// The agreed lines its drafts remove, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removes: Vec<String>,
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
    /// draft, verified or validated, from the latest checks, which may be of an earlier version:
    /// see `current` in each.
    pub stage: Stage,
    /// The model has no problems, so it can be checked.
    pub valid: bool,
    /// How many problems it has: validate_model lists them.
    pub problems: usize,
    pub verification: StageCheck,
    pub validation: StageCheck,
    /// The requests given whole: those waiting, and those `show` names. Every one with `full`.
    pub requests: Vec<RequestStatus>,
    /// The agreed expectations, the only ones a stage rests on, given whole: those not met,
    /// undecided, unchecked or that `cannot_be_met`, and those `show` names. Every one with `full`.
    pub expectations: Vec<ExpectationStatus>,
    /// The other requests, declined or accepted, one line each, such as `r3: met, lines e4, e5`:
    /// `show` gives one whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folded_requests: Vec<String>,
    /// The other agreed expectations, met, one line each, such as
    /// `e4: Drain.mus_in since start >= 1440; met: 1440`: `show` gives one whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folded_expectations: Vec<String>,
    /// For an agent: what the user said in its requests that it hadn't been given, oldest first,
    /// each answer and each change the user made to its drafts. Each is given once, here or by
    /// wait_for_answer. Always empty for the user.
    pub unseen_answers: Vec<crate::answers::NewAnswer>,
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
    let part = problems.is_empty().then(|| model_part(&model));
    let mut stages = Vec::new();
    for stage in [CheckStage::Verification, CheckStage::Validation] {
        let checks = checks(catalogue, &key, stage)?;
        let current = match (&checks.finished, &part) {
            (Some(finished), Some(part)) => finished.current_for(&model, part, stage),
            _ => false,
        };
        let checked_change = checks.finished.as_ref().and_then(|finished| finished.change);
        let (not_checked_since, changes_since) = match &checks.finished {
            Some(_) if !current => crate::history::since(catalogue, &key, checked_change),
            _ => (None, 0),
        };
        let passed = checks.finished.as_ref().is_some_and(|finished| finished.passed(&model, stage));
        let summary = match &checks.finished {
            None if checks.running.is_empty() => "never checked".to_string(),
            None => format!("being checked by {}", checks.running.join(", ")),
            Some(finished) => {
                let (outcome, nothing_agreed) = finished.outcome(&model, stage);
                let mut summary = format!("{outcome} by {}", finished.runs.join(", "));
                match (current, not_checked_since) {
                    (true, _) => {}
                    (false, Some(change)) => summary += &format!(", not checked since change {change}"),
                    (false, None) => summary += ", not checked since the file changed",
                }
                if nothing_agreed {
                    summary += "; nothing agreed yet";
                }
                if !checks.running.is_empty() {
                    summary += &format!("; being checked again by {}", checks.running.join(", "));
                }
                summary
            }
        };
        let findings = match &checks.finished {
            Some(finished) => {
                let store = catalogue.store()?;
                crate::findings::of_runs(store.connection(), &finished.runs)?
            }
            None => Vec::new(),
        };
        let check = StageCheck {
            findings,
            passed,
            runs: checks.finished.as_ref().map(|finished| finished.runs.clone()).unwrap_or_default(),
            running: checks.running.clone(),
            current,
            checked_change,
            checked_at: checks.finished.as_ref().and_then(|finished| finished.at.clone()),
            not_checked_since,
            changes_since,
            settings: model.stages.settings(stage),
            summary,
        };
        stages.push((check, checks));
    }
    let (validation, validated) = stages.pop().expect("two stages");
    let (verification, verified) = stages.pop().expect("two stages");
    let stage = match (verification.passed, validation.passed) {
        (true, true) => Stage::Validated,
        (true, false) => Stage::Verified,
        _ => Stage::Draft,
    };
    // What crabsim works out without a run, for a model that can run.
    let bounds: HashMap<String, String> = match &hash {
        Some(hash) if problems.is_empty() => bounds_of(hash, &model),
        _ => HashMap::new(),
    };
    let checks_of = |stage: CheckStage| if stage == CheckStage::Verification { (&verified, verification.current) } else { (&validated, validation.current) };
    // A line's verdict in its stage's latest check, if that judged it as it reads now.
    let result_of = |line: &Expectation| -> Option<&ExpectationResults> {
        let (checks, _) = checks_of(line.stage);
        checks.finished.as_ref().and_then(|finished| finished.verdicts.get(&line.id)).filter(|result| result.text == line.text)
    };
    let line_status = |line: &Expectation, judged: bool, replaces: Option<String>| {
        let (checks, check_current) = checks_of(line.stage);
        let result = if judged { checks.finished.as_ref().and_then(|finished| finished.verdicts.get(&line.id)) } else { None };
        let run = if result.is_some() { checks.finished.as_ref().and_then(|finished| finished.judged_by.get(&line.id).cloned()) } else { None };
        let same_line = result.is_some_and(|result| result.text == line.text);
        ExpectationStatus {
            id: line.id.clone(),
            text: line.text.clone(),
            stage: line.stage,
            verdict: result.map(|result| result.verdict),
            current: check_current && same_line,
            found: result.and_then(|result| result.extreme.clone().or_else(|| result.mean.clone()).or_else(|| result.met.as_ref().map(|met| format!("{met} met")))),
            note: result.and_then(|result| result.why.clone().or_else(|| result.advice.clone())),
            cannot_be_met: if judged { bounds.get(&line.id).cloned() } else { None },
            source: line.source.clone(),
            assumptions: line.assumptions.clone(),
            settings: (!line.run.is_empty()).then(|| line.run.over(model.stages.settings(line.stage))),
            run,
            ci95: result.and_then(|result| result.ci95.clone()),
            band: result.and_then(|result| result.band.clone()),
            violation: result.and_then(|result| result.violation.clone()),
            request: line.request.clone(),
            replaces,
        }
    };
    let expectations: Vec<ExpectationStatus> = model.expectations.iter().map(|expectation| line_status(expectation, true, None)).collect();
    let requests: Vec<RequestStatus> = model
        .requests
        .iter()
        .map(|request| {
            let waiting = request.state == RequestState::Waiting;
            let state = model.standing(&request.id, |line| result_of(line).map(|result| result.verdict), |line| checks_of(line.stage).0.met_earlier(catalogue, &line.id, &line.text));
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
                state,
                waiting_for: request.waiting_for(),
                drafts: request.drafts.iter().filter_map(|draft| draft.line.as_ref().map(|line| line_status(line, waiting, draft.replaces.clone()))).collect(),
                removes: request.drafts.iter().filter(|draft| draft.line.is_none()).filter_map(|draft| draft.replaces.clone()).collect(),
                lines: if request.state == RequestState::Accepted { model.lines_of(&request.id).iter().map(|line| line.id.clone()).collect() } else { Vec::new() },
                superseded_by: if state == Standing::Superseded { model.superseded_by(&request.id) } else { Vec::new() },
                thread: request.thread.iter().map(|said| SaidStatus { at: said.at.clone(), by: said.by.clone(), answer: said.answer, comment: said.comment.clone() }).collect(),
            }
        })
        .collect();
    // An agent checks a model validate_model found valid since its last change (spec issue 353, PR E5).
    let validated = catalogue.source().is_user() || problems.is_empty() && crate::validated::is_marked(catalogue, path, &text)?;
    let (next, next_step) = next_step(catalogue, path, &model, problems.len(), validated, &verification, &validation, &requests, &expectations);
    let mut status = GetStatusOutput {
        path: path.to_string(),
        stage,
        valid: problems.is_empty(),
        problems: problems.len(),
        verification,
        validation,
        requests,
        expectations,
        folded_requests: Vec::new(),
        folded_expectations: Vec::new(),
        unseen_answers: Vec::new(),
        next,
        next_step,
    };
    if !full {
        status.fold(show);
    }
    if !catalogue.source().is_user() {
        status.unseen_answers = crate::answers::take_unseen(catalogue, path, &model, &catalogue.client_name())?;
    }
    Ok(status)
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
            .partition(|line| line.verdict != Some(Verdict::Met) || line.cannot_be_met.is_some() || shown(&line.id));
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
    /// A line in one line: `e4: Drain.mus_in since start >= 1440; met: 1440`, its stage named
    /// when it is validation.
    fn one_line(&self) -> String {
        let mut line = format!("{}: {};", self.id, self.text);
        if self.stage == CheckStage::Validation {
            line += " validation,";
        }
        line += &format!(" {}", self.verdict.map_or("not checked", Verdict::name));
        if let Some(found) = &self.found {
            line += &format!(": {found}");
        }
        line
    }
}

/// Each line's bound by id, as `Model::expectation_bounds` warns of it, kept for the last few
/// models by their hash: the window reads the status every few seconds, and a bound changes only
/// with the model, while working it out on a large one takes a good part of a second.
fn bounds_of(hash: &str, model: &Model) -> HashMap<String, String> {
    const KEPT: usize = 8;
    static KNOWN: std::sync::Mutex<Vec<(String, HashMap<String, String>)>> = std::sync::Mutex::new(Vec::new());
    if let Some((_, bounds)) = KNOWN.lock().expect("never poisoned").iter().find(|(known, _)| known == hash) {
        return bounds.clone();
    }
    let mut bounds: HashMap<String, String> = HashMap::new();
    for warning in model.expectation_bounds() {
        if let Some(id) = warning.name {
            bounds.entry(id).or_insert(warning.message);
        }
    }
    let mut known = KNOWN.lock().expect("never poisoned");
    if known.len() >= KEPT {
        known.remove(0);
    }
    known.push((hash.to_string(), bounds.clone()));
    bounds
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
    /// A check of `stage` is going.
    WaitForCheck,
    /// Validate the model before checking `stage`: it changed since validate_model last found it
    /// valid (spec issue 353, PR E5).
    Validate,
    /// Check `stage`: it wasn't checked as the model is now.
    Check,
    /// `lines` of `stage` are undecided: run more observations.
    ObserveMore,
    /// `lines` of `stage` aren't met: change the model until they are, or the lines if they can't be.
    ChangeModel,
    /// Verified, with nothing to validate: add randomness and reference figures.
    AddValidation,
    /// The `stage`'s latest check found a gridlock: objects stuck for good in a cycle, as its
    /// `findings` say. Every line may be met, but the model is probably wrong.
    Gridlock,
    /// Every agreed line is met, and the model is validated.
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
    /// The stage it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<CheckStage>,
}

impl NextStep {
    fn of(kind: NextKind, whose: Whose) -> NextStep {
        NextStep { kind, whose, agent: None, requests: Vec::new(), lines: Vec::new(), stage: None }
    }

    fn requests(mut self, requests: &[&str]) -> NextStep {
        self.requests = requests.iter().map(|id| id.to_string()).collect();
        self
    }

    fn lines(mut self, lines: &[&str]) -> NextStep {
        self.lines = lines.iter().map(|id| id.to_string()).collect();
        self
    }

    fn at(mut self, stage: CheckStage) -> NextStep {
        self.stage = Some(stage);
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
    path: &str,
    model: &Model,
    problems: usize,
    validated: bool,
    verification: &StageCheck,
    validation: &StageCheck,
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
    // What can't be met is better revised before the user answers, and replaced once agreed.
    let drafts_cannot: Vec<(&str, &RequestStatus)> =
        waiting.iter().flat_map(|request| request.drafts.iter().filter(|draft| draft.cannot_be_met.is_some()).map(move |draft| (draft.id.as_str(), *request))).collect();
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
    let agreed_cannot: Vec<&str> = expectations.iter().filter(|expectation| expectation.cannot_be_met.is_some()).map(|expectation| expectation.id.as_str()).collect();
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
    let has = |stage: CheckStage| model.expectations.iter().any(|expectation| expectation.stage == stage);
    if !has(CheckStage::Verification) && !has(CheckStage::Validation) {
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
    let check = |stage: CheckStage, check: &StageCheck| -> Option<(String, NextStep)> {
        if !check.running.is_empty() {
            let next = format!("wait for the {} runs {} to end (run_status), then read get_status again", stage.name(), check.running.join(", "));
            return Some((next, NextStep::of(NextKind::WaitForCheck, Whose::Crabsim).at(stage)));
        }
        if !check.current && !validated {
            let next = format!("validate the model: validate_model with its `path` checks it and its code whole, as it changed since it was last found valid; then check the {} stage with check_stage", stage.name());
            return Some((next, NextStep::of(NextKind::Validate, Whose::Anyone).at(stage)));
        }
        if !check.current {
            let next = format!("check the {} stage: check_stage with `stage` {}", stage.name(), stage.name());
            return Some((next, NextStep::of(NextKind::Check, Whose::Anyone).at(stage)));
        }
        if !check.passed {
            let failing: Vec<&str> = expectations.iter().filter(|expectation| expectation.stage == stage && expectation.verdict != Some(Verdict::Met)).map(|expectation| expectation.id.as_str()).collect();
            if expectations.iter().any(|expectation| expectation.stage == stage && expectation.verdict == Some(Verdict::Undecided)) {
                let next = format!("{} is undecided: run more observations, with set_stage_settings or the expectation's own `observations`", ids(&failing));
                return Some((next, NextStep::of(NextKind::ObserveMore, Whose::Anyone).at(stage).lines(&failing)));
            }
            let (is, it) = if failing.len() == 1 { ("is", "it") } else { ("are", "them") };
            let next = if agent {
                format!("change the model until {} {is} met, or if it can't be, propose a request replacing {it}, saying why", ids(&failing))
            } else {
                format!("change the model until {} {is} met, or change {it} if it can't be", ids(&failing))
            };
            let next = match check.findings.iter().find(|finding| finding.kind == "gridlock") {
                Some(finding) => format!("{next}. Its check found a {}", finding.says),
                None => next,
            };
            return Some((next, NextStep::of(NextKind::ChangeModel, Whose::Anyone).at(stage).lines(&failing)));
        }
        if let Some(finding) = check.findings.iter().find(|finding| finding.kind == "gridlock") {
            let next = format!(
                "every {} line is met, but its check found a {}. Change the model so the cycle can't jam, such as with a buffer or by keeping the flows apart, unless it is meant to",
                stage.name(),
                finding.says
            );
            return Some((next, NextStep::of(NextKind::Gridlock, Whose::Anyone).at(stage)));
        }
        None
    };
    if has(CheckStage::Verification)
        && let Some(next) = check(CheckStage::Verification, verification)
    {
        return next;
    }
    if !has(CheckStage::Validation) {
        let next = format!("validate `{path}`: add randomness, such as failures, and reference figures from the real line to check it against, expectations at the validation stage with a tolerance and their `source`, such as `Drain.throughput_per_hour since start = 4100/d ± 3%`");
        return (next, NextStep::of(NextKind::AddValidation, Whose::Anyone));
    }
    if let Some(next) = check(CheckStage::Validation, validation) {
        return next;
    }
    ("nothing: every agreed expectation is met, and the model is validated".to_string(), NextStep::of(NextKind::Done, Whose::Nobody))
}

// --- check_stage ---

pub struct CheckStageOperation;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckStageInput {
    /// The model file, in the models folder, such as `line.json`.
    pub path: String,
    /// `verification`, the default, or `validation`.
    #[serde(default)]
    pub stage: Option<CheckStage>,
    /// Seconds to wait, from 1 to 60, for the check to end before answering. Left out, the
    /// answer comes at once.
    pub wait: Option<u32>,
    /// Requests and agreed expectations to give whole in `status`, by id, as get_status's `show`.
    #[serde(default)]
    pub show: Vec<String>,
    /// Gives every request and expectation in `status` whole, as get_status's `full`.
    #[serde(default)]
    pub full: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckStageOutput {
    /// The check's runs, one for each of the stage's settings: run_results gives each one's
    /// verdicts.
    pub runs: Vec<String>,
    /// The check was started now, rather than one of the model as it is already done or going.
    pub started: bool,
    /// Where the model stands, as get_status says, once the check ended or the wait was up.
    pub status: GetStatusOutput,
}

impl Operation for CheckStageOperation {
    const NAME: &'static str = "check_stage";
    const DESCRIPTION: &'static str = "Checks a model file's stage (ADR 0030): `verification`, the default, runs it deterministically, without failures, and judges its verification lines; `validation` runs an experiment with randomness and judges its validation lines by their 95% intervals. Agreed expectations and the drafts of waiting requests are judged alike, but only agreed ones count for the stage. Each check is one run for each of the stage's settings (set_stage_settings, or a line's own length, warm-up and observations), recorded in the results store, so get_status works out the stage from it: verified when every agreed verification expectation is met, validated when every agreed validation expectation is met too. A check of the model as it is now, its lines' text and settings unchanged, whoever agreed what since, that is already done or going is given rather than started again. crabsim also verifies by itself when an agent releases its claim on the file and before an experiment. Give `wait`, up to 60 seconds, to have the check's end waited for. Its `status` is get_status's, folded alike, with `show` and `full` as there.";
    const EFFECT: Effect = Effect::Additive;
    type Input = CheckStageInput;
    type Output = CheckStageOutput;

    fn run(catalogue: &Catalogue, input: CheckStageInput) -> Result<CheckStageOutput, OperationError> {
        if input.wait.is_some_and(|wait| !(1..=60).contains(&wait)) {
            return Err(OperationError::invalid_input("`wait` must be from 1 to 60 seconds"));
        }
        let stage = input.stage.unwrap_or_default();
        let (_, text) = read_file(catalogue, &input.path)?;
        let prepared = prepare(catalogue, &input.path, &text)?;
        check_show(&prepared.model, &input.path, &input.show)?;
        let key = crate::editing::key_of(catalogue, &input.path)?;
        let checks = checks(catalogue, &key, stage)?;
        let part = model_part(&prepared.model);
        let (runs, started) = if !checks.running.is_empty() {
            (checks.running, false)
        } else if let Some(finished) = checks.finished.filter(|finished| finished.current_for(&prepared.model, &part, stage)) {
            (finished.runs, false)
        } else {
            // A new check is of a model validate_model found valid since its last change (spec
            // issue 353, PR E5); one running or current is given as it is.
            crate::validated::needed(catalogue, &input.path, &text, "checking it")?;
            (start_check(catalogue, &input.path, &prepared, stage)?, true)
        };
        if let Some(wait) = input.wait {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(u64::from(wait));
            while runs.iter().any(|run| catalogue.jobs_status(run).is_some_and(|state| matches!(state, crate::RunState::Queued | crate::RunState::Running)))
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        Ok(CheckStageOutput { runs, started, status: status(catalogue, &input.path, &input.show, input.full)? })
    }
}

// --- get_status ---

pub struct GetStatus;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetStatusInput {
    /// The model file, in the models folder, such as `line.json`.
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
    const DESCRIPTION: &'static str = "Says where a model file stands (ADR 0030), in one call to start a session with: its stage (draft, verified or validated), each stage's latest check with whether it was of the model as it is now or `not_checked_since` which change, every request with the user's words or the agent's reason, its agent, its state (waiting, for the user or for its agent to revise it; declined; superseded; or once accepted met, broken or not_met_yet), its drafts with their verdicts and its thread of the user's answers, every agreed expectation with its verdict and, for agreed lines and drafts alike, where crabsim works out without running it that one can't be met or contradicts another, `cannot_be_met` with why, and `next`, what to do next. Stages and verdicts come from the checks crabsim keeps, never from the model file, which a check never changes; only agreed expectations count for a stage. What is finished comes folded, one line each: a declined or accepted request in `folded_requests`, an agreed expectation met in `folded_expectations`; `show` gives the ones it names whole, and `full` every one. Reading the status counts as reading the model again after someone else changed it.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetStatusInput;
    type Output = GetStatusOutput;

    fn run(catalogue: &Catalogue, input: GetStatusInput) -> Result<GetStatusOutput, OperationError> {
        status(catalogue, &input.path, &input.show, input.full)
    }
}
