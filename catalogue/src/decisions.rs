//! Reading the decision record (ADR 0030, spec issue 162's PR 6): `get_decisions` runs one
//! observation of a stored run again, exactly, with the record on, and gives the decisions asked
//! for, each worded with the model's names. Runs record no decisions, so nothing is stored and a
//! run without the record pays nothing; the store keeps each run's model text and seed, which is
//! all a run again needs.

use crate::error::OperationError;
use crate::jobs::{observation_seed, run_number};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim::decisions::{moved, Made};
use crabsim::time::{format_time_exact, parse_time};
use crabsim::{OccurrenceKind, OccurrenceType, Recording, SimTime, SimulationRun};
use rusqlite::OptionalExtension;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetDecisions>()]
}

/// How many decisions `get_decisions` gives if not told, and at most.
pub const DECISIONS_GIVEN: usize = 20;
pub const DECISIONS_MOST: usize = 200;

/// How many events a run again processes before it looks at what it recorded.
const CHUNK_EVENTS: usize = 10_000;

pub struct GetDecisions;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetDecisionsInput {
    /// The run, such as `run-3`: an experiment or a scenario's check.
    pub run: String,
    /// Which of its observations, from 1: 1 if left out.
    pub observation: Option<u32>,
    /// The MU whose decisions to give, by its id, as `run_results` and limits' violations name it.
    pub mu: Option<u32>,
    /// The instance whose decisions to give: those it made passing MUs on, or as a Station's
    /// process time for each MU entering it.
    pub object: Option<String>,
    /// From this simulated time since Init on, in any form a time is written in, such as `2h` or
    /// `1:30:00`.
    pub from: Option<String>,
    /// Up to this simulated time: the run again stops there rather than at the observation's end.
    pub to: Option<String>,
    /// The most decisions to give, the latest that many: 20 if left out, at most 200.
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetDecisionsOutput {
    pub run: String,
    pub observation: u32,
    /// The latest decisions asked for, oldest first.
    pub decisions: Vec<DecisionOutput>,
    /// How many more were made before those given, left out for the limit.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub earlier: u64,
    /// Up to when the observation ran again, in simulated time since Init: its end, `to`, a little
    /// after the MU asked about left the run, or a run error, which `notes` say.
    pub ran_to: String,
    /// Anything to know about the answer, such as that it was run with the code as it is now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

/// One decision in words.
#[derive(Serialize, JsonSchema)]
pub struct DecisionOutput {
    /// When it was made, in simulated time since Init.
    pub time: String,
    /// The instance deciding: passing the MU on, or the Station whose process time it is.
    pub object: String,
    pub mu: u32,
    /// The MU's class.
    pub class: String,
    /// The MU's current step, where it was going next, if it had one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// `rules` (a distribution's), `process_time` (a Station's process-time lines), `code` (a
    /// distribution hook), `process_time_code` (a Station's process time by code) or `strategy` (the object's own: round robin, weighted, by destination,
    /// or a cross conveyor's choice of exit).
    pub by: String,
    /// The line that held, from 1, and its text as the model writes it: left out when none held,
    /// so the object's own strategy or the Station's own time decided, and for code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_text: Option<String>,
    /// What it read, in the order read, each with what it found in the figure's own unit, and for
    /// rules the line it was reading: `line 2: Line A.working_share last 30min = 62.5%`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
    /// What it answered, such as `to Line B`.
    pub answer: String,
    /// Where the MU went from the deciding object after it, if it moved on before the object
    /// decided for it again: left out while it waited, and for a process time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub went_to: Option<String>,
}

impl Operation for GetDecisions {
    const NAME: &'static str = "get_decisions";
    const DESCRIPTION: &'static str = "The decision record: why an MU went where it went, or took the process time it took. Runs one observation of a stored run again, with the seed and model the run stored, recording each decision by rules (a distribution's when/then lines, read again on every retry while an MU waits), by a Station's process-time lines (as each MU enters), by user code (a distribution's or a process time's), and by the objects' own strategies (with the successors in the order offered, each refusal with why, and for a cross conveyor the exits listing the MU's destination), and gives the latest decisions asked for: by `mu`, by `object` (the instance deciding), between `from` and `to`, or all, at most `limit` (20, at most 200). Each gives the MU, its class and step, what decided, the line that held with its text, what it read with each value found (`line 2: Line A.working_share last 30min = 62.5%`), its answer, and where the MU went next from that object. Runs again for as long as it takes to get there: until the MU asked about has left, `to`, or the observation's end; a model with code runs with its code as it is in `code/` now.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetDecisionsInput;
    type Output = GetDecisionsOutput;

    fn run(catalogue: &Catalogue, input: GetDecisionsInput) -> Result<GetDecisionsOutput, OperationError> {
        let number = run_number(&input.run)?;
        let id = input.run;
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
        let limit = input.limit.unwrap_or(DECISIONS_GIVEN);
        if limit == 0 || limit > DECISIONS_MOST {
            return Err(OperationError::invalid_input(format!("`limit` is 1 to {DECISIONS_MOST}, not {limit}")));
        }
        let time = |name: &str, typed: &Option<String>| -> Result<Option<SimTime>, OperationError> {
            typed
                .as_deref()
                .map(|typed| parse_time(typed).ok_or_else(|| OperationError::invalid_input(format!("`{name}` isn't a time: `{typed}`, such as 2h, 90min or 1:30:00"))))
                .transpose()
        };
        let from = time("from", &input.from)?.unwrap_or(SimTime::ZERO);
        let warm_up = SimTime::from_secs_f64(warm_up);
        let end = warm_up + SimTime::from_secs_f64(length);
        let until = time("to", &input.to)?.map_or(end, |to| to.min(end));

        crate::libraries::same_drafts(catalogue, catalogue.store()?.connection(), &id, &model_path)?;
        let model = crate::libraries::load(catalogue, Some(&model_path), &model_text).map_err(|problems| OperationError::invalid_model(&format!("`{id}`'s model"), &problems))?;
        let object = match &input.object {
            None => None,
            Some(name) => Some(
                model
                    .instances
                    .iter()
                    .position(|instance| instance.name == *name)
                    .ok_or_else(|| OperationError::not_found(format!("`{id}`'s model has no instance called `{name}`")))? as u32,
            ),
        };
        let mut notes = Vec::new();
        let mut description = model
            .to_description_in(catalogue.project().tree(), Some(&model_path), crabsim_model::crabsim_code::Options::default())
            .map_err(|problems| OperationError::invalid_model(&format!("`{id}`'s model with the code in `code/` now"), &problems))?;
        if model.has_code() {
            notes.push("The model has code, which ran as it is in `code/` now: if it changed since the run, so may its decisions.".to_string());
        }
        // What its code read of files then, whatever has become of them (ADR 0047).
        let (files, kept_files) = crate::run_files::read_by(catalogue, &id)?;
        description.set_files(files);
        let seed: u64 = seed.parse().map_err(|_| OperationError::invalid_input(format!("`{id}`'s seed `{seed}` isn't a number")))?;
        let seed = observation_seed(seed, observation);
        let mut run = if deterministic { description.build_deterministic(seed) } else { description.build(seed) };
        run.set_recording(Recording::only(&[OccurrenceType::Decided, OccurrenceType::MuMoved, OccurrenceType::MuLeft]));

        let mut kept = Kept { wanted: Wanted { mu: input.mu, object, from }, made: VecDeque::new(), limit, earlier: 0, seen_mu: false, left: None };
        match again(&mut run, &mut kept, warm_up, until) {
            Ok(Stop::End) => {}
            Ok(Stop::Left) => notes.push(format!("MU {} left the run at {}, so it ran no further.", input.mu.unwrap_or_default(), format_time_exact(kept.left.unwrap_or(run.time())))),
            Err((error, at)) => notes.push(format!("The run stopped at {} with an error, as the observation did: {error}", format_time_exact(at))),
        }
        let ran_to = format_time_exact(run.time());
        notes.extend(crate::run_files::not_kept(run.files_read(), &kept_files));
        if let Some(mu) = input.mu.filter(|_| !kept.seen_mu) {
            notes.push(format!("MU {mu} wasn't in the run by {}.", format_time_exact(run.time())));
        }
        if kept.made.is_empty() {
            notes.push("Nothing asked for was decided.".to_string());
        }
        let names = model.decision_names();
        let decisions = kept.made.iter().map(|made| output(names.words(made))).collect();
        Ok(GetDecisionsOutput { run: id, observation, decisions, earlier: kept.earlier, ran_to, notes })
    }
}

fn output(words: crabsim_model::DecisionWords) -> DecisionOutput {
    let (line, line_text) = match words.line {
        Some((number, text)) => (Some(number), Some(text)),
        None => (None, None),
    };
    DecisionOutput {
        time: format_time_exact(words.time),
        object: words.object,
        mu: words.mu,
        class: words.class,
        step: words.step,
        by: words.by.to_string(),
        line,
        line_text,
        read: words.read,
        answer: words.answer,
        went_to: words.went_to,
    }
}

/// Which decisions are asked for.
struct Wanted {
    mu: Option<u32>,
    object: Option<u32>,
    from: SimTime,
}

/// The latest decisions asked for, with where each MU went.
struct Kept {
    wanted: Wanted,
    made: VecDeque<Made>,
    limit: usize,
    /// How many were dropped for the limit.
    earlier: u64,
    /// Whether the MU asked about has come into the run.
    seen_mu: bool,
    /// When the MU asked about left the run, into a Drain.
    left: Option<SimTime>,
}

impl Kept {
    /// Keeps what is asked for of these occurrences and the decisions their `Decided` occurrences
    /// stand for, in order.
    fn take(&mut self, occurrences: Vec<crabsim::Occurrence>, decisions: Vec<crabsim::RecordedDecision>) {
        let mut decisions = decisions.into_iter();
        for occurrence in occurrences {
            match occurrence.kind {
                OccurrenceKind::Decided { .. } => {
                    let Some(decision) = decisions.next() else { continue };
                    let wanted = &self.wanted;
                    if wanted.mu.is_some_and(|mu| mu == decision.mu) {
                        self.seen_mu = true;
                    }
                    if occurrence.time < wanted.from || wanted.mu.is_some_and(|mu| mu != decision.mu) || wanted.object.is_some_and(|object| object != decision.object) {
                        continue;
                    }
                    if self.made.len() == self.limit {
                        self.made.pop_front();
                        self.earlier += 1;
                    }
                    self.made.push_back(Made { time: occurrence.time, decision, went_to: None });
                }
                OccurrenceKind::MuMoved { mu_id, from, to } => {
                    if self.wanted.mu == Some(mu_id) {
                        self.seen_mu = true;
                    }
                    moved(self.made.make_contiguous(), mu_id, from, to);
                }
                OccurrenceKind::MuLeft { mu_id, .. } if self.wanted.mu == Some(mu_id) => self.left = Some(occurrence.time),
                _ => {}
            }
        }
    }
}

/// Why a run again stopped.
enum Stop {
    End,
    /// The MU asked about left the run.
    Left,
}

/// Runs the observation again as `start_run` ran it, to `until`, its statistics cleared at the
/// warm-up as then, since rules read them, keeping what is asked for as it goes.
fn again(run: &mut SimulationRun, kept: &mut Kept, warm_up: SimTime, until: SimTime) -> Result<Stop, (String, SimTime)> {
    let occurrences = run.init().map_err(|error| (error.to_string(), SimTime::ZERO))?;
    kept.take(occurrences, run.take_decisions());
    if let Some(mu) = kept.wanted.mu {
        kept.seen_mu |= run.location_of(mu).is_some();
    }
    let mut cleared = warm_up == SimTime::ZERO;
    loop {
        let stop = if cleared { until } else { warm_up.min(until) };
        let advanced = match run.advance_bounded(stop, CHUNK_EVENTS) {
            Ok(advanced) => advanced,
            Err(failure) => {
                kept.take(failure.occurrences, run.take_decisions());
                return Err((failure.error.to_string(), run.time()));
            }
        };
        kept.take(advanced.occurrences, run.take_decisions());
        if let Some(mu) = kept.wanted.mu {
            kept.seen_mu |= run.location_of(mu).is_some();
            if kept.seen_mu && run.location_of(mu).is_none() {
                return Ok(Stop::Left);
            }
        }
        if advanced.reached {
            if stop == until {
                return Ok(Stop::End);
            }
            run.clear_statistics();
            cleared = true;
        }
    }
}
