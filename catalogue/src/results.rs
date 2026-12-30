//! Reading a run's results from the store: the figures each observation keeps, and the mean,
//! 95% confidence interval, minimum and maximum over the observations. Also labelling and
//! forgetting runs.

use crate::store::FINISHED;
use crate::error::OperationError;
use crate::jobs::{run_number, RunState};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim::time::format_time_exact;
use crabsim::{ObjectState, SimTime};
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<RunResults>(), entry::<LabelRun>(), entry::<ForgetRun>()]
}

/// Every statistic the store keeps, in the order results show them.
pub const STATISTICS: [&str; 33] = [
    "mus_in",
    "mus_out",
    "working_share",
    "working_full_share",
    "working_not_full_share",
    "working_partly_blocked_share",
    "blocked_share",
    "idle_share",
    "receiving_share",
    "loading_share",
    "unloading_share",
    "failed_share",
    "paused_share",
    "failures",
    "availability",
    "throughput_per_hour",
    "mean_lead_time_s",
    "mean_mus",
    "min_mus",
    "max_mus",
    "median_mus",
    "full_share",
    "mean_length_taken_share",
    "max_length_taken_share",
    "mean_crossing_time_s",
    "max_crossing_time_s",
    "mus_on_plan",
    "mus_off_plan",
    "switching_share",
    "mus_out_front",
    "mus_out_back",
    "mus_out_left",
    "mus_out_right",
];

/// How many of the busiest, the most blocked and the most failed objects a summary shows.
const SUMMARY_TOP: usize = 10;

/// A model with at most this many instances is shown whole in a summary, since picking the most
/// of anything from so few would pick nearly all of them anyway.
const SMALL_MODEL: usize = 20;

/// The blocked share below which an object isn't worth showing as most blocked.
const BLOCKED_FLOOR: f64 = 0.01;

/// An object's figures at the end of an observation, by their names in the store: the figures of
/// the vocabulary (`crabsim::figures`) the store keeps, as `crabsim::figures::Figure::stored` says. A figure that
/// doesn't exist, such as a share before any time was measured, is left out.
pub(crate) fn figures(object: &ObjectState) -> Vec<(&'static str, f64)> {
    crabsim::figures::Figure::ALL.into_iter().filter_map(|figure| figure.stored(object).map(|value| (figure.name(), value))).collect()
}

pub(crate) use crabsim::statistics::t_quantile;

/// `value` as results show it: to 4 significant digits, but never fewer than its whole number, so
/// 0.74604 is 0.746, 182.85 is 182.9 and 131650.75 is 131651. The store keeps every digit.
pub(crate) fn shown(value: f64) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    let decimals = 3 - value.abs().log10().floor() as i32;
    if decimals <= 0 {
        return value.round();
    }
    let scale = 10f64.powi(decimals);
    (value * scale).round() / scale
}

/// The mean of `values` and its 95% confidence interval (Student's t), the interval `None` for
/// fewer than two values.
pub(crate) fn mean_and_interval(values: &[f64]) -> (f64, Option<[f64; 2]>) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let interval = (values.len() >= 2).then(|| {
        let variance = values.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / (n - 1.0);
        let half = t_quantile(values.len() - 1) * (variance / n).sqrt();
        [mean - half, mean + half]
    });
    (mean, interval)
}

/// One figure over a run's observations, to 4 significant digits: for a run of one observation
/// its value alone, and otherwise its mean and interval.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Figure {
    /// A run of one observation, such as a deterministic one: its value.
    One(f64),
    /// A run of several observations.
    Over(Spread),
}

/// A figure over several observations.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Spread {
    /// The mean over the observations that have this figure.
    pub mean: f64,
    /// The 95% confidence interval of the mean (Student's t), with fewer than two values none.
    pub ci95: Option<[f64; 2]>,
    /// The fewest over the observations. Only when asked for with `min_max`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The most over the observations. Only when asked for with `min_max`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Each observation's own value, in order from observation 1, null where it has none, such as
    /// a failed observation. Only when asked for with `values`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<Option<f64>>>,
}

impl Figure {
    /// The figure from each observation's value, with each one's own value if `each` and the
    /// fewest and most if `min_max`, or `None` if no observation has one, or every one has 0. A
    /// run of one observation gives its value alone.
    fn of(values: &[Option<f64>], each: bool, min_max: bool) -> Option<Figure> {
        let present: Vec<f64> = values.iter().flatten().copied().collect();
        if present.iter().all(|value| *value == 0.0) {
            return None;
        }
        if values.len() == 1 {
            return Some(Figure::One(shown(present[0])));
        }
        let (mean, interval) = mean_and_interval(&present);
        let min = present.iter().copied().fold(f64::INFINITY, f64::min);
        let max = present.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let values = each.then(|| values.iter().map(|value| value.map(shown)).collect());
        Some(Figure::Over(Spread {
            mean: shown(mean),
            ci95: interval.map(|[low, high]| [shown(low), shown(high)]),
            min: min_max.then(|| shown(min)),
            max: min_max.then(|| shown(max)),
            values,
        }))
    }
}

/// Why an object is in a summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The model is small enough to show whole.
    All,
    Drain,
    /// Among the 10 with the highest working share: where a bottleneck is.
    Busiest,
    /// Among the 10 with the highest blocked share, above 1%.
    MostBlocked,
    /// Among the 10 whose failed share's 95% interval lies above that of the median object.
    MostFailed,
    Chosen,
}

/// One object's figures over a run's observations.
#[derive(Serialize, JsonSchema)]
pub struct ObjectResults {
    pub name: String,
    pub class: String,
    pub built_in_class: String,
    /// Why it's in these results.
    pub why: Vec<Why>,
    /// By statistic: mus_in, mus_out, working_share, blocked_share, idle_share, failed_share,
    /// paused_share, receiving_share, failures, availability, for Stations loading_share and unloading_share, for Drains throughput_per_hour and
    /// mean_lead_time_s, for Buffers and Conveyors mean_mus, min_mus, max_mus and median_mus, for Buffers full_share, and for Conveyors working_full_share, working_not_full_share, working_partly_blocked_share, mean_length_taken_share, max_length_taken_share, mean_crossing_time_s and max_crossing_time_s, for CrossConveyors switching_share (part of working_share) and mus_out_front, mus_out_back, mus_out_left and mus_out_right,
    /// named as in the store. Shares and availability are from 0 to 1, times in seconds. A figure
    /// that is 0 in every observation is left out.
    pub figures: BTreeMap<String, Figure>,
    /// For a Buffer or Conveyor named in `objects`: how long it held each number of MUs, as the mean share
    /// of each observation's measured time, the bars with any time in order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub histogram: Option<Vec<HistogramBar>>,
}

/// One bar of a Buffer's fill histogram over a run's observations.
#[derive(Serialize, JsonSchema, Debug, Clone, PartialEq)]
pub struct HistogramBar {
    /// The fewest MUs it covers.
    pub from_mus: u64,
    /// The most, or none for the last bar of a set width, which covers everything from `from_mus`.
    pub to_mus: Option<u64>,
    /// The mean share of the measured time it held that many, from 0 to 1.
    pub share: f64,
}

/// A Buffer's histogram over a run's observations, from each observation's bars as the store
/// keeps them: (observation, from, to, seconds). An automatic width can differ between
/// observations, always a power of 2, so every observation's bars are merged to the widest.
pub(crate) fn mean_histogram(rows: &[(u32, u64, Option<u64>, f64)]) -> Vec<HistogramBar> {
    let width = rows.iter().filter_map(|&(_, from, to, _)| to.map(|to| to - from + 1)).max().unwrap_or(1);
    let mut observations: BTreeMap<u32, f64> = BTreeMap::new();
    for &(observation, _, _, seconds) in rows {
        *observations.entry(observation).or_default() += seconds;
    }
    let mut bars: BTreeMap<u64, (Option<u64>, f64)> = BTreeMap::new();
    for &(observation, from, to, seconds) in rows {
        let total = observations[&observation];
        if total <= 0.0 {
            continue;
        }
        let start = from / width * width;
        let end = to.map(|_| start + width - 1);
        let bar = bars.entry(start).or_insert((end, 0.0));
        if end.is_none() {
            bar.0 = None;
        }
        bar.1 += seconds / total;
    }
    let count = observations.values().filter(|&&total| total > 0.0).count().max(1) as f64;
    bars.into_iter().map(|(from_mus, (to_mus, share))| HistogramBar { from_mus, to_mus, share: shown(share / count) }).collect()
}

/// One observation of a run.
#[derive(Clone, Serialize, JsonSchema)]
pub struct ObservationResults {
    /// From 1.
    pub observation: u32,
    /// Its own seed: `crabsim --model <file> --seed <seed>` reruns it alone.
    pub seed: String,
    pub events: u64,
    pub wall_time_s: f64,
    /// The run error that ended it, if one did.
    pub error: Option<String>,
    /// The simulated time of the error.
    pub error_time: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct RunResultsOutput {
    pub run: String,
    pub label: Option<String>,
    pub state: RunState,
    /// The model file it ran, as it was then.
    pub model: String,
    /// SHA-256 of the canonical model it ran: equal hashes mean the same model.
    pub model_hash: String,
    pub seed: String,
    pub length: String,
    pub warm_up: String,
    pub observations: u32,
    /// A run without randomness, no object failing (ADR 0030).
    pub deterministic: bool,
    /// The scenario it ran (ADR 0043), by its name then: `model_hash` is of the model with the
    /// scenario's values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    /// The scenario as it was: how it ran and its changed values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario_as_run: Option<serde_json::Value>,
    /// For a check from before scenarios, its stage: verification or validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// A quick run, of a model not validated since its last change (start_run's `quick`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quick: bool,
    /// The libraries it ran from the model's drafts of them rather than published versions
    /// (ADR 0040): results of a draft, which may have changed since.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drafts: Vec<String>,
    /// Who started it: mcp or cli.
    pub source: String,
    pub crabsim_version: String,
    /// The git commit crabsim was built from, `-dirty` with uncommitted changes, or unknown.
    pub crabsim_build: String,
    /// Who started it: such as `agent-3 (claude-code)`, or the user. Unknown for older runs.
    pub agent: String,
    pub started: String,
    pub finished: Option<String>,
    /// The events of every observation that ended, added up.
    pub events: u64,
    /// The wall time of every observation that ended, added up, in seconds. They run in
    /// parallel, so the run took less.
    pub wall_time_s: f64,
    /// Every observation that ended with a run error, in order, usually none.
    pub failed_observations: Vec<ObservationResults>,
    /// Every observation that ended, in order. Only when asked for with `values`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation_runs: Option<Vec<ObservationResults>>,
    /// The objects asked for, in model order: by default every Drain with its throughput and
    /// mean lead time alone, with `figures: "all"` a summary of every figure.
    pub objects: Vec<ObjectResults>,
    /// By default, the likely bottleneck, as find_bottleneck names it, with its neighbours'
    /// blocked and idle shares as evidence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottleneck: Option<crate::bottleneck::Likely>,
    /// The verdict on each expectation counting in the run's scenario, judged on the
    /// observations that ran to their end, in the model's order. Left out for a run without a
    /// scenario, which judges nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expectations: Vec<crate::expectations::ExpectationResults>,
    /// crabsim's own notes on the run, never verdicts (ADR 0030): a gridlock, objects stuck for
    /// good in a cycle, with when it began and the MUs held, or a timer of user code firing often
    /// for the model's events. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<crate::findings::Finding>,
    /// The CSV files its code read (ADR 0047), the first 20.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files_read: Vec<crate::run_files::FileReadResult>,
    /// The CSV files its code wrote, the first 20.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files_written: Vec<crate::run_files::FileWrittenResult>,
    /// How many more files it read or wrote: the store's `files_read` and `files_written` have all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_files: Option<usize>,
    /// The folder on disk with what each observation wrote, `1/orders-left.csv` and so on, until the
    /// run is forgotten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_folder: Option<String>,
}

// --- run_results ---

pub struct RunResults;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunResultsInput {
    /// The run's id, such as `run-3`.
    pub run: String,
    /// Instance names to show instead of the summary.
    pub objects: Option<Vec<String>>,
    /// Classes whose instances to show instead, those of derived classes too, such as Drain.
    pub classes: Option<Vec<String>>,
    /// Also each observation's own figures, seed, events and wall time.
    #[serde(default)]
    pub values: bool,
    /// Also each figure's minimum and maximum over the observations.
    #[serde(default)]
    pub min_max: bool,
    /// `all` for a summary of every figure. Left out, only what decides.
    pub figures: Option<FiguresWanted>,
}

// Which figures run_results gives when no objects or classes are named.
#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FiguresWanted {
    All,
}

/// What run_results gives of each Drain by default (spec issue 258, PR 3).
const DECIDING: [&str; 2] = ["throughput_per_hour", "mean_lead_time_s"];

impl Operation for RunResults {
    const NAME: &'static str = "run_results";
    const DESCRIPTION: &'static str = "Reads a run's results from the results store: its settings, `events` and `wall_time_s` (every observation's, added up: they run in parallel, so the run took less), any observation that failed with its error, and per object every figure to 4 significant digits: for a run of one observation, such as a deterministic one, its value alone, and otherwise its mean over the observations and 95% confidence interval, with `min_max` its minimum and maximum too. Figures are named as in the store, such as blocked_share (0 to 1) and mean_lead_time_s (seconds), and those that are 0 in every observation are left out. By default only what decides: each Drain's throughput_per_hour and mean_lead_time_s, the expectations' verdicts and the likely `bottleneck` with its neighbours' blocked and idle shares. `figures: \"all\"` gives a summary of every figure whatever the model's size: a model of 20 or fewer instances whole, and otherwise every Drain, the 10 busiest, the 10 most blocked above 1%, and the objects whose failed share is clearly above the rest, `why` saying which. Give `objects` or `classes` to read exactly those instead, and `values` for each observation's own figures and seed. `expectations` gives, for a run of a scenario, the verdict on each expectation counting in it (ADR 0043): met, not_met, undecided when the 95% interval straddles its value, with how many observations would decide it, or error, with the mean and interval in the line's own unit, and for a limit with `always` where and by which MU it was first broken. `findings` are crabsim's own notes, never verdicts: a gridlock, objects stuck for good in a cycle at an observation's end, with the MUs they hold and when it began, or a `timer` of code firing over once per 200 events, likely polling. For anything else, use query_results.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = RunResultsInput;
    type Output = RunResultsOutput;

    fn run(catalogue: &Catalogue, input: RunResultsInput) -> Result<RunResultsOutput, OperationError> {
        let number = run_number(&input.run)?;
        let id = input.run;
        let store = catalogue.store()?;
        let connection = store.connection();
        let run = connection
            .query_row(
                "SELECT label, state, model_path, model_text, model_hash, seed, length_s, warm_up_s, observations, source, crabsim_version, started, finished, coalesce(crabsim_build, 'unknown'), coalesce(agent, 'unknown'), deterministic, quick FROM runs WHERE number = ?1",
                [number],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, f64>(6)?,
                        row.get::<_, f64>(7)?,
                        row.get::<_, u32>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, String>(10)?,
                        row.get::<_, String>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, String>(13)?,
                        row.get::<_, String>(14)?,
                        row.get::<_, bool>(15)?,
                        row.get::<_, bool>(16)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| OperationError::not_found(format!("there is no run `{id}` in the results store")))?;
        let (label, state, model_path, model_text, model_hash, seed, length, warm_up, observations, source, version, started, finished, build, agent, deterministic, quick) = run;
        let state = catalogue.jobs_status(&id).unwrap_or(RunState::from_name(&state));

        let mut statement =
            connection.prepare("SELECT number, seed, events, wall_time_s, error, error_time_s FROM observations WHERE run = ?1 ORDER BY number")?;
        let observation_runs = statement
            .query_map([&id], |row| {
                Ok(ObservationResults {
                    observation: row.get(0)?,
                    seed: row.get(1)?,
                    events: row.get::<_, i64>(2)? as u64,
                    wall_time_s: row.get(3)?,
                    error: row.get(4)?,
                    error_time: row.get::<_, Option<f64>>(5)?.map(|secs| format_time_exact(SimTime::from_secs_f64(secs))),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let events = observation_runs.iter().map(|observation| observation.events).sum();
        let wall_time_s = shown(observation_runs.iter().map(|observation| observation.wall_time_s).sum());
        let failed_observations: Vec<ObservationResults> = observation_runs.iter().filter(|observation| observation.error.is_some()).cloned().collect();
        let observation_runs = input.values.then_some(observation_runs);

        // Which objects, and why: by default only the Drains, with what decides.
        let deciding = input.objects.is_none() && input.classes.is_none() && input.figures.is_none();
        let chosen = if deciding {
            drains(connection, &id)?.into_iter().map(|name| (name, Why::Drain)).collect()
        } else {
            choose_objects(catalogue, connection, &id, &model_text, input.objects.as_deref(), input.classes.as_deref())?
        };
        let mut why: HashMap<String, Vec<Why>> = HashMap::new();
        for (name, reason) in chosen {
            let reasons = why.entry(name).or_default();
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }

        // Their figures, in model order: the order they were written in.
        let mut rows = connection.prepare(&format!(
            "SELECT object, class, built_in_class, observation, statistic, value FROM statistics WHERE run = ?1 AND object = ?2 AND built_in_class != 'MU' AND {FINISHED} ORDER BY rowid"
        ))?;
        let order = model_order(&model_text);
        let mut names: Vec<&String> = why.keys().collect();
        names.sort_by_key(|name| order.get(name.as_str()).copied().unwrap_or(usize::MAX));
        let mut objects = Vec::new();
        for name in names {
            let mut class = String::new();
            let mut built_in = String::new();
            let mut values: HashMap<String, Vec<Option<f64>>> = HashMap::new();
            let found = rows.query_map(params![id, name], |row| {
                Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, u32>(3)?, row.get::<_, String>(4)?, row.get::<_, f64>(5)?))
            })?;
            for row in found {
                let (row_class, row_built_in, observation, statistic, value) = row?;
                class = row_class;
                built_in = row_built_in;
                let slot = values.entry(statistic).or_insert_with(|| vec![None; observations as usize]);
                if let Some(slot) = slot.get_mut(observation as usize - 1) {
                    *slot = Some(value);
                }
            }
            if class.is_empty() {
                // A chosen object with no figures, as when every observation failed.
                let model = crate::libraries::load(catalogue, Some(&model_path), &model_text).ok();
                if let Some(index) = model.as_ref().and_then(|model| model.instances.iter().position(|instance| &instance.name == name)) {
                    let model = model.as_ref().expect("loaded above");
                    class = model.instances[index].class.clone();
                    built_in = model.resolve(index).map_or("", |resolved| resolved.built_in).to_string();
                }
            }
            let mut figures = BTreeMap::new();
            for statistic in STATISTICS {
                if deciding && !DECIDING.contains(&statistic) {
                    continue;
                }
                let Some(values) = values.get(statistic) else { continue };
                if let Some(figure) = Figure::of(values, input.values, input.min_max) {
                    figures.insert(statistic.to_string(), figure);
                }
            }
            let histogram = if (built_in == "Buffer" || built_in == "Conveyor") && why[name].contains(&Why::Chosen) {
                let mut bars = connection.prepare(&format!("SELECT observation, from_mus, to_mus, time_s FROM histograms WHERE run = ?1 AND object = ?2 AND {FINISHED}"))?;
                let rows = bars
                    .query_map(params![id, name], |row| Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)? as u64, row.get::<_, Option<i64>>(2)?.map(|to| to as u64), row.get::<_, f64>(3)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                Some(mean_histogram(&rows))
            } else {
                None
            };
            objects.push(ObjectResults { name: name.clone(), class, built_in_class: built_in, why: why[name].clone(), figures, histogram });
        }

        let expectations = crate::expectations::verdicts(catalogue, connection, &id, &model_text, deterministic, SimTime::from_secs_f64(length))?;
        let (scenario, scenario_text, stage): (Option<String>, Option<String>, Option<String>) =
            connection.query_row("SELECT scenario, scenario_text, stage FROM runs WHERE number = ?1", [number], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        let findings = crate::findings::of_runs(connection, std::slice::from_ref(&id))?;
        let bottleneck = if deciding { crate::bottleneck::likely_in(catalogue, connection, &id, &model_text)?.0 } else { None };
        let drafts: Vec<String> = connection
            .prepare("SELECT library FROM run_libraries WHERE run = ?1 AND draft_hash IS NOT NULL ORDER BY library")?
            .query_map([&id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let files = crate::run_files::of_run(connection, catalogue.folder(), &id)?;
        Ok(RunResultsOutput {
            files_read: files.read,
            files_written: files.written,
            more_files: Some(files.more).filter(|more| *more > 0),
            files_folder: files.folder,
            bottleneck,
            run: id,
            label,
            state,
            model: model_path,
            model_hash,
            seed,
            length: format_time_exact(SimTime::from_secs_f64(length)),
            warm_up: format_time_exact(SimTime::from_secs_f64(warm_up)),
            observations,
            deterministic,
            scenario,
            scenario_as_run: scenario_text.and_then(|text| serde_json::from_str(&text).ok()),
            stage,
            quick,
            drafts,
            source,
            crabsim_version: version,
            crabsim_build: build,
            agent,
            started,
            finished,
            events,
            wall_time_s,
            failed_observations,
            observation_runs,
            expectations,
            findings,
            objects,
        })
    }
}

/// That an object asked for is a table, which has no figures (ADR 0044).
pub(crate) fn a_table(name: &str) -> OperationError {
    OperationError::invalid_input(format!("`{name}` is a table, which has no figures"))
}

/// The objects a run's results show, and why: with `objects` or `classes` exactly those, and
/// otherwise a small model whole, or every Drain, the busiest, the most blocked and the clearly
/// most failed. An object or class the model doesn't have is `not_found`.
pub(crate) fn choose_objects(
    catalogue: &Catalogue,
    connection: &rusqlite::Connection,
    id: &str,
    model_text: &str,
    objects: Option<&[String]>,
    classes: Option<&[String]>,
) -> Result<Vec<(String, Why)>, OperationError> {
    let mut chosen: Vec<(String, Why)> = Vec::new();
    let read_back = || crate::libraries::load_ran(catalogue, connection, id, model_text).map_err(|_| OperationError::run_error(format!("the model `{id}` ran can't be read back")));
    // A table has no figures (ADR 0044).
    let with_figures = |model: &crabsim_model::Model| -> Vec<String> { model.instances.iter().filter(|instance| !model.is_table_class(&instance.class)).map(|instance| instance.name.clone()).collect() };
    let instances = crate::libraries::load_ran(catalogue, connection, id, model_text).map_or(0, |model| with_figures(&model).len());
    if objects.is_none() && classes.is_none() && instances <= SMALL_MODEL {
        chosen.extend(with_figures(&read_back()?).into_iter().map(|name| (name, Why::All)));
    } else if objects.is_none() && classes.is_none() {
        chosen.extend(drains(connection, id)?.into_iter().map(|name| (name, Why::Drain)));
        for (statistic, floor, why) in [("working_share", 0.0, Why::Busiest), ("blocked_share", BLOCKED_FLOOR, Why::MostBlocked)] {
            let top = connection
                .prepare(&format!(
                    "SELECT object FROM statistics WHERE run = ?1 AND statistic = ?2 AND built_in_class != 'MU' AND {FINISHED} GROUP BY object HAVING avg(value) > ?3
                     ORDER BY avg(value) DESC, min(rowid) LIMIT ?4"
                ))?
                .query_map(params![id, statistic, floor, SUMMARY_TOP as i64], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            chosen.extend(top.into_iter().map(|name| (name, why)));
        }
        chosen.extend(clearly_most_failed(connection, id)?.into_iter().map(|name| (name, Why::MostFailed)));
    } else {
        let model = read_back()?;
        for name in objects.into_iter().flatten() {
            let Some(instance) = model.instances.iter().find(|instance| &instance.name == name) else {
                return Err(OperationError::not_found(format!("the model `{id}` ran has no instance called `{name}`")));
            };
            if model.is_table_class(&instance.class) {
                return Err(a_table(name));
            }
            chosen.push((name.clone(), Why::Chosen));
        }
        for class in classes.into_iter().flatten() {
            if model.class(class).is_none() && !crabsim_model::BUILT_IN_CLASSES.contains(&class.as_str()) {
                return Err(OperationError::not_found(format!("the model `{id}` ran has no class called `{class}`")));
            }
            if model.is_table_class(class) {
                return Err(OperationError::invalid_input(format!("`{class}` is a class of tables, which have no figures")));
            }
            for instance in &model.instances {
                let Some((chain, built_in)) = model.chain(&instance.class) else { continue };
                if built_in == class || chain.iter().any(|link| &link.name == class) {
                    chosen.push((instance.name.clone(), Why::Chosen));
                }
            }
        }
    }
    Ok(chosen)
}

/// The run's Drains, as its figures name them.
fn drains(connection: &rusqlite::Connection, id: &str) -> Result<Vec<String>, OperationError> {
    Ok(connection.prepare("SELECT DISTINCT object FROM statistics WHERE run = ?1 AND built_in_class = 'Drain'")?.query_map([id], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?)
}

/// The objects, at most 10, whose failed share's 95% interval lies wholly above that of the median
/// object, by mean, so that objects failing alike, such as instances of one class, aren't ranked
/// by chance. With fewer than two observations there are no intervals, and so none.
fn clearly_most_failed(connection: &rusqlite::Connection, run: &str) -> Result<Vec<String>, OperationError> {
    let mut values: Vec<(String, Vec<f64>)> = Vec::new();
    let mut rows = connection.prepare(&format!("SELECT object, value FROM statistics WHERE run = ?1 AND statistic = 'failed_share' AND built_in_class != 'MU' AND {FINISHED} ORDER BY rowid"))?;
    for row in rows.query_map([run], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?)))? {
        let (object, value) = row?;
        match values.iter_mut().find(|(name, _)| *name == object) {
            Some((_, found)) => found.push(value),
            None => values.push((object, vec![value])),
        }
    }
    let mut intervals: Vec<(String, f64, [f64; 2])> = values
        .into_iter()
        .filter_map(|(name, values)| {
            let (mean, interval) = mean_and_interval(&values);
            interval.map(|interval| (name, mean, interval))
        })
        .collect();
    if intervals.is_empty() {
        return Ok(Vec::new());
    }
    intervals.sort_by(|a, b| a.1.total_cmp(&b.1));
    let median_high = intervals[intervals.len() / 2].2[1];
    let mut above: Vec<(String, f64)> = intervals.into_iter().filter(|(_, _, [low, _])| *low > median_high).map(|(name, mean, _)| (name, mean)).collect();
    above.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(above.into_iter().take(SUMMARY_TOP).map(|(name, _)| name).collect())
}

/// Each instance's place in the model, by name.
fn model_order(model_text: &str) -> HashMap<String, usize> {
    // Only its instances are wanted, which reading gives whatever the libraries it uses.
    crabsim_model::load_what_can_be_read(model_text).0.instances.iter().enumerate().map(|(index, instance)| (instance.name.clone(), index)).collect()
}

/// Refuses an agent a change to a run the user started: agents may read the user's runs, but
/// only the user may relabel or forget them (ADR 0011).
fn refuse_users_run(catalogue: &Catalogue, number: i64, run: &str, what: &str) -> Result<(), OperationError> {
    if catalogue.source().is_user() {
        return Ok(());
    }
    let source: Option<String> = catalogue.store()?.connection().query_row("SELECT source FROM runs WHERE number = ?1", [number], |row| row.get(0)).optional()?;
    if source.as_deref().is_some_and(|source| source == crate::Source::Cli.name() || source == crate::Source::Ui.name()) {
        return Err(OperationError::invalid_input(format!("`{run}` was started by the user, so only the user can {what} it. Agents may read it")));
    }
    Ok(())
}

// --- label_run ---

pub struct LabelRun;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LabelRunInput {
    /// The run's id, such as `run-3`.
    pub run: String,
    /// The new label, such as "baseline". Left out, the label is removed.
    pub label: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct LabelRunOutput {
    pub run: String,
    pub label: Option<String>,
}

impl Operation for LabelRun {
    const NAME: &'static str = "label_run";
    const DESCRIPTION: &'static str = "Sets a run's label, such as \"baseline\" or \"two more mills\", to tell runs apart, or removes it.";
    const EFFECT: Effect = Effect::Additive;
    type Input = LabelRunInput;
    type Output = LabelRunOutput;

    fn run(catalogue: &Catalogue, input: LabelRunInput) -> Result<LabelRunOutput, OperationError> {
        let number = run_number(&input.run)?;
        refuse_users_run(catalogue, number, &input.run, "relabel")?;
        let changed = catalogue.store()?.change(|connection| {
            if catalogue.folder().is_file() {
                crate::unsaved::before_label(connection, number)?;
            }
            Ok(connection.execute("UPDATE runs SET label = ?2 WHERE number = ?1", params![number, input.label])?)
        })?;
        if changed == 0 {
            return Err(OperationError::not_found(format!("there is no run `{}` in the results store", input.run)));
        }
        Ok(LabelRunOutput { run: input.run, label: input.label })
    }
}

// --- forget_run ---

pub struct ForgetRun;

#[derive(Serialize, JsonSchema)]
pub struct ForgetRunOutput {
    /// The run whose results were deleted.
    pub forgotten: String,
}

impl Operation for ForgetRun {
    const NAME: &'static str = "forget_run";
    const DESCRIPTION: &'static str = "Deletes a run, all its results and the files its code wrote into its folder, for good. An agent may forget only the runs its own session started, and never the user's. Refused while the run is still queued or running here: cancel it first.";
    const EFFECT: Effect = Effect::Destructive;
    type Input = crate::jobs::RunInput;
    type Output = ForgetRunOutput;

    fn run(catalogue: &Catalogue, input: crate::jobs::RunInput) -> Result<ForgetRunOutput, OperationError> {
        let number = run_number(&input.run)?;
        refuse_users_run(catalogue, number, &input.run, "forget")?;
        if !catalogue.source().is_user() {
            // An agent over MCP is its process; one through the CLI is its name, whose runs each
            // came from a command of its own.
            let who = catalogue.who()?;
            let found: Option<(Option<String>, Option<String>)> =
                catalogue.store()?.connection().query_row("SELECT process, agent FROM runs WHERE number = ?1", [number], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
            // An agent over MCP and its CLI of the same name are one agent (ADR 0033), so their
            // runs share the name the agent column records.
            let own = |(process, agent): &(Option<String>, Option<String>)| match catalogue.source() {
                crate::Source::CliAgent => agent.as_deref() == Some(who.as_str()),
                _ => process.as_deref() == Some(catalogue.process_id()) || agent.as_deref() == Some(who.as_str()),
            };
            if let Some(found) = found
                && !own(&found)
            {
                return Err(OperationError::invalid_input(format!(
                    "`{}` was started by another agent session, so this one can't forget it: an agent forgets only its own runs. Label it instead, or ask the user",
                    input.run
                )));
            }
        }
        if catalogue.jobs_status(&input.run).is_some_and(|state| matches!(state, RunState::Queued | RunState::Running)) {
            return Err(OperationError::invalid_input(format!("`{}` is still running: cancel it first", input.run)));
        }
        let store = catalogue.swept_store()?;
        let state: Option<String> = store.connection().query_row("SELECT state FROM runs WHERE number = ?1", [number], |row| row.get(0)).optional()?;
        if state.as_deref().is_some_and(|state| state == "queued" || state == "running") {
            return Err(OperationError::invalid_input(format!(
                "`{}` is still running in another crabsim process: cancel it there first",
                input.run
            )));
        }
        let gone = store.change(|connection| {
            if !connection.prepare("SELECT 1 FROM runs WHERE number = ?1")?.exists([number])? {
                return Err(OperationError::not_found(format!("there is no run `{}` in the results store", input.run)));
            }
            Ok(match catalogue.folder().is_file() {
                true => crate::unsaved::forget_run(connection, number)?,
                false => {
                    forget_figures(connection, &input.run)?;
                    connection.execute("DELETE FROM runs WHERE number = ?1", [number])?;
                    true
                }
            })
        })?;
        drop(store);
        if gone {
            crate::run_files::remove_folder(catalogue.folder(), &input.run);
        }
        Ok(ForgetRunOutput { forgotten: input.run })
    }
}

/// Removes all that is kept of `run` but its row.
pub(crate) fn forget_figures(connection: &rusqlite::Connection, run: &str) -> rusqlite::Result<()> {
    for table in ["observations", "statistics", "histograms", "failure_profiles", "expectation_values", "violations", "code_modules", "run_libraries", "performance", "log_lines", "findings"] {
        connection.execute(&format!("DELETE FROM {table} WHERE run = ?1"), [run])?;
    }
    crate::run_files::forget(connection, run)
}

#[cfg(test)]
mod histogram_tests {
    use super::*;

    #[test]
    fn observations_with_different_automatic_widths_merge_to_the_widest() {
        // Observation 1 held 3 MUs 10 s and 4 MUs 30 s, one MU a bar. Observation 2 needed bars of
        // 2: 2 and 3 for 20 s, 4 and 5 for 20 s.
        let rows = [(1, 3, Some(3), 10.0), (1, 4, Some(4), 30.0), (2, 2, Some(3), 20.0), (2, 4, Some(5), 20.0)];
        assert_eq!(
            mean_histogram(&rows),
            [HistogramBar { from_mus: 2, to_mus: Some(3), share: 0.375 }, HistogramBar { from_mus: 4, to_mus: Some(5), share: 0.625 }]
        );
        let open = [(1, 0, Some(4), 30.0), (1, 315, None, 10.0)];
        assert_eq!(mean_histogram(&open)[1], HistogramBar { from_mus: 315, to_mus: None, share: 0.25 }, "a set width's last bar stays open");
    }
}
