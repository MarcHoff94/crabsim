//! A scenario played on the canvas (ADR 0043, spec issue 386): the run has the scenario's values
//! and clears its figures at the end of its warm-up, and Results shows each figure the scenario's
//! expectations name, in the run so far beside the scenario's last check. The workspace holds the
//! one chosen. Plain Rust with no egui types, so it is tested without a window.

use crate::scenarios::{own_values, typed_time, What};
use crate::status::{duration_words, ExpectationLine, ScenarioBlock, Status, Tone};
use crate::view::Results;
use crabsim::figures::Scope;
use crabsim::{ModelDescription, RunState, SimTime};
use crabsim_model::expect::{observe, Bound, Check, CheckSubject, Comparison, Observed, Target};
use crabsim_model::scenario::{ChangedValue, Changeable, InScenario};
use crabsim_model::Model;
use std::collections::BTreeMap;

/// The scenario the canvas plays.
pub struct Playing {
    pub name: String,
    /// What it runs, or what keeps it from running, such as a row that reaches no object.
    pub run: Result<Box<Run>, String>,
}

/// What a scenario that can run plays.
pub struct Run {
    /// The model with the scenario's values, laid out as the model itself.
    pub description: ModelDescription,
    inside: InScenario,
    rows: Vec<ChangedValue>,
    /// The scenario's agreed expectations, bound to the model.
    bound: Vec<Bound>,
}

impl Run {
    pub fn new(description: ModelDescription, inside: InScenario, rows: Vec<ChangedValue>) -> Run {
        let agreed = inside.model.expectations.len();
        let bound = inside.bound_expectations().into_iter().filter(|bound| bound.index < agreed).collect();
        Run { description, inside, rows, bound }
    }

    /// When its figures start.
    pub fn warm_up(&self) -> SimTime {
        self.inside.settings.warm_up
    }

    /// What the scenario changes about object `index` of `model`, the model as its file has it:
    /// one line for each value, such as "Availability 94% in "A bad month", 97% in the model". `name`
    /// is the scenario's.
    pub fn changes_to(&self, name: &str, model: &Model, index: usize) -> Vec<String> {
        // A later row of the same value wins, so each is said once, as the run has it.
        let mut whats: Vec<What> = Vec::new();
        for (row, changed) in self.rows.iter().zip(&self.inside.changed) {
            let what = What { attribute: row.attribute, profile: row.profile.clone() };
            if changed.contains(&index) && !whats.contains(&what) {
                whats.push(what);
            }
        }
        let read = |model: &Model, what: &What| model.resolve(index).map(|resolved| own_values(what, &resolved.attributes)).unwrap_or_default();
        whats
            .into_iter()
            .map(|what| {
                if what.attribute == Changeable::Breakdowns {
                    return match &what.profile {
                        Some(profile) => format!("No breakdowns of {profile} in \"{name}\""),
                        None => format!("No breakdowns in \"{name}\""),
                    };
                }
                let words = |values: Vec<Option<String>>| {
                    let mut values: Vec<String> = values.into_iter().map(|value| value.unwrap_or_else(|| "by its lines".to_string())).collect();
                    values.dedup();
                    if values.is_empty() { "none".to_string() } else { values.join(" and ") }
                };
                let label = crate::status::capitalised(&what.label());
                format!("{label} {} in \"{name}\", {} in the model", words(read(&self.inside.model, &what)), words(read(model, &what)))
            })
            .collect()
    }

    /// Each figure its expectations name, as the run has it so far and as the last check found it.
    /// `state` is the run's last full state after Init, once there is one, with `results` worked out
    /// from it, and `status` where the model stands, once known.
    fn figures(&self, state: Option<(&RunState, &Results)>, status: Option<&Status>, scenario: &str) -> Vec<FigureLine> {
        // Nothing is measured before the warm-up ends.
        let state = state.filter(|(state, _)| state.statistics_since >= self.warm_up());
        let mut observed = state.map(|(state, _)| {
            let read: Vec<Bound> = self.bound.iter().filter(|bound| read_live(bound)).cloned().collect();
            let watches = self.inside.model.entry_watches(&read);
            let length = state.time.saturating_sub(state.statistics_since);
            observe(&read, state, &BTreeMap::new(), state.statistics_since, length, &watches).into_iter()
        });
        self.bound
            .iter()
            .map(|bound| {
                let line = self.inside.model.line(bound.index);
                let live = match state.filter(|_| read_live(bound)).zip(observed.as_mut()) {
                    _ if !read_live(bound) => Live::OnlyInACheck,
                    Some(((_, results), observed)) => observed.next().map_or(Live::NotYet, |observed| live(bound, &observed, results)),
                    None => Live::NotYet,
                };
                let object = match (&bound.check.subject, bound.subjects.as_slice()) {
                    (CheckSubject::Named(_), [id]) if bound.check.aggregate == crabsim_model::expect::Aggregate::One => Some(*id),
                    _ => None,
                };
                let known = status.and_then(|status| status.expectations.iter().find(|known| known.id == line.id));
                FigureLine { object, subject: subject_words(&bound.check), figure: figure_words(&bound.check), live, last: known.map(|known| last(&bound.check, known, scenario)).unwrap_or_default() }
            })
            .collect()
    }
}

/// Whether the canvas' run can give a line's figure: not one about each MU entering an object, an
/// MU class or the last stretch of a run, which only a check measures.
fn read_live(bound: &Bound) -> bool {
    let check = &bound.check;
    !check.about_entering() && !check.is_needed() && bound.mu_class.is_none() && !matches!(check.scope, Scope::Last(_))
}

/// A figure in the run so far.
#[derive(Debug, Clone, PartialEq)]
pub enum Live {
    /// Such as "46.5 ± 6.1 an hour" or "26 of 28 so far".
    Read(String),
    /// Nothing measured yet, as during the warm-up.
    NotYet,
    /// A run on the canvas doesn't measure it.
    OnlyInACheck,
}

/// A figure in the scenario's last check.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Last {
    /// Such as "49.91 an hour", none without a check.
    pub found: Option<String>,
    /// Such as "met ≥ 48", with its tone.
    pub verdict: Option<(String, Tone)>,
}

/// One figure an expectation names, for the table at the top of Results.
#[derive(Debug, Clone, PartialEq)]
pub struct FigureLine {
    /// The object it is about, for a link, none for a class or the model.
    pub object: Option<u32>,
    /// Such as "Finished seats" or "Every Production station".
    pub subject: String,
    /// Such as "throughput".
    pub figure: String,
    pub live: Live,
    pub last: Last,
}

fn subject_words(check: &Check) -> String {
    use crabsim_model::expect::Aggregate;
    let name = check.named().unwrap_or("The model");
    match check.aggregate {
        Aggregate::One => name.to_string(),
        Aggregate::Every => format!("Every {name}"),
        Aggregate::Mean => format!("{name} on average"),
    }
}

/// The figure's name without its unit, which its value says: "throughput" for
/// `throughput_per_hour`.
fn figure_words(check: &Check) -> String {
    if check.is_needed() {
        return "how many are needed".to_string();
    }
    let name = if check.about_entering() { format!("each MU's {}", check.entering_read()) } else { check.figure.name().to_string() };
    let name = name.strip_suffix("_per_hour").or_else(|| name.strip_suffix("_s")).unwrap_or(&name);
    name.replace('_', " ").replace("mus", "MUs")
}

/// A value as Results words it: "49.91/h" as "49.91 an hour".
fn value_words(value: &str) -> String {
    value.strip_suffix("/h").map_or_else(|| value.to_string(), |number| format!("{number} an hour"))
}

fn live(bound: &Bound, observed: &Observed, results: &Results) -> Live {
    let check = &bound.check;
    if let (Target::State(state), [(_, Some(value))]) = (&check.target, observed.values.as_slice()) {
        let state = state.name();
        return Live::Read(if *value == 1.0 { state.to_string() } else { format!("not {state}") });
    }
    // A Drain's throughput says how sure it is, as its row under Drains does.
    if check.figure.name() == "throughput_per_hour"
        && check.scope == Scope::SinceStart
        && let [(Some(id), Some(_))] = observed.values.as_slice()
        && let Some(interval) = results.drains.iter().find(|drain| drain.id == *id).and_then(|drain| drain.throughput_interval)
    {
        return Live::Read(format!("{:.1} ± {:.1} an hour", interval.mean, interval.half_width));
    }
    match observed.values.as_slice() {
        [] => Live::NotYet,
        [(_, value)] => value.map_or(Live::NotYet, |value| Live::Read(value_words(&check.written_value(value)))),
        several => {
            let read: Vec<f64> = several.iter().filter_map(|(_, value)| *value).collect();
            if read.is_empty() {
                return Live::NotYet;
            }
            Live::Read(format!("{} of {} so far", read.iter().filter(|&&value| holds(check, value)).count(), several.len()))
        }
    }
}

/// Whether one object's value meets the line.
fn holds(check: &Check, value: f64) -> bool {
    if let Some((low, high)) = check.accepted() {
        let above = low.is_none_or(|(low, included)| value > low || (included && value == low));
        let below = high.is_none_or(|(high, included)| value < high || (included && value == high));
        return above && below;
    }
    match &check.target {
        Target::State(_) => (value == 1.0) == (check.comparison != Comparison::NotEqual),
        Target::Number { value: limit, .. } => check.comparison.holds(value, *limit),
        _ => false,
    }
}

/// What the line holds its figure against, such as "≥ 48", without the unit an hourly figure
/// beside it already says. `None` for a line that is no figure against a value.
fn limit_words(check: &Check) -> Option<String> {
    if check.is_needed() || check.about_entering() {
        return None;
    }
    let text = check.text();
    let (_, limit) = text.split_once(&format!(".{} {} ", check.figure.name(), check.scope_text()))?;
    let limit = limit.strip_suffix("/h").unwrap_or(limit);
    Some(limit.replace(">=", "≥").replace("<=", "≤").replace("!=", "≠"))
}

fn last(check: &Check, line: &ExpectationLine, scenario: &str) -> Last {
    let Some(inside) = line.inside(scenario).filter(|inside| inside.verdict.is_some()) else { return Last::default() };
    let (verdict, tone) = inside.verdict_text();
    let limit = limit_words(check).map_or_else(String::new, |limit| format!(" {limit}"));
    let verdict = match verdict.strip_suffix(" before a change") {
        Some(verdict) => format!("{verdict}{limit} before a change"),
        None => format!("{verdict}{limit}"),
    };
    Last { found: inside.found.as_deref().map(value_words), verdict: Some((verdict, tone)) }
}

/// What Results opens with while a scenario plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Beside {
    /// Such as "With breakdowns, played on the canvas".
    pub heading: String,
    /// Such as "one run, 1 day so far".
    pub so_far: String,
    /// The heading over what the last check found, such as "Last check, average of 20 runs of 20
    /// days".
    pub last_check: String,
    pub figures: Vec<FigureLine>,
    /// What to know about the last check before comparing with it.
    pub notes: Vec<(String, Tone)>,
}

impl Playing {
    /// What Results shows of the scenario, whose name is `known_as` in the model file as `status`
    /// read it. `state` is the run's last full state, none before Init.
    pub fn beside(&self, known_as: &str, state: Option<&RunState>, results: Option<&Results>, status: Option<&Status>) -> Beside {
        let block = status.and_then(|status| status.scenarios.iter().find(|block| block.name == known_as));
        let run = self.run.as_ref().ok();
        let state = state.filter(|state| state.initialised).zip(results);
        let figures = run.map(|run| run.figures(state, status, known_as)).unwrap_or_default();
        let so_far = run.zip(state).map(|(run, (state, _))| so_far(run.warm_up(), state)).unwrap_or_default();
        Beside { heading: format!("{}, played on the canvas", self.name), so_far, last_check: last_check_words(block), notes: notes(run.is_some_and(|run| run.bound.is_empty()), block, status.is_some()), figures }
    }
}

fn so_far(warm_up: SimTime, state: &RunState) -> String {
    if state.statistics_since < warm_up {
        return format!("warming up: its figures start afresh at {}", typed_time(warm_up));
    }
    let measured = state.time.saturating_sub(state.statistics_since).as_millis();
    // To the minute once there is one, to the second before.
    let step = if measured >= 60_000 { 60_000 } else { 1_000 };
    format!("one run, {} so far", duration_words(measured / step * step))
}

fn last_check_words(block: Option<&ScenarioBlock>) -> String {
    // The settings are the scenario's as it is now, so they are the check's only while that is of
    // the scenario as it is.
    match block.filter(|block| block.run.is_some() && block.current).and_then(|block| block.settings.as_ref()) {
        Some(settings) => format!("Last check, {}", settings.runs_words()),
        None => "Last check".to_string(),
    }
}

fn notes(nothing_named: bool, block: Option<&ScenarioBlock>, known: bool) -> Vec<(String, Tone)> {
    if nothing_named {
        return vec![("No expectation counts in this scenario yet, so there is no figure to compare.".to_string(), Tone::Quiet)];
    }
    let Some(block) = block else {
        return if known { Vec::new() } else { vec![("Looking up the last check.".to_string(), Tone::Quiet)] };
    };
    if !block.running.is_empty() {
        return vec![("A check of it is running.".to_string(), Tone::Note)];
    }
    if block.run.is_none() {
        return vec![("It hasn't been checked yet: run it in What the model must do.".to_string(), Tone::Note)];
    }
    let mut notes = Vec::new();
    if !block.current {
        notes.push(("The model or the scenario changed since the last check: run it again to compare.".to_string(), Tone::Note));
    }
    notes.push(("One run can differ a lot from the average: judge the model by the last check.".to_string(), Tone::Quiet));
    notes
}

/// What the scenario called `name` in `before` is called in `now`, `None` when it is gone: its own
/// name, or that of the one scenario new there which is otherwise the same, as after a rename.
pub fn known_as(name: &str, before: &Model, now: &Model) -> Option<String> {
    if now.scenarios.iter().any(|scenario| scenario.name == name) {
        return Some(name.to_string());
    }
    let was = before.scenarios.iter().find(|scenario| scenario.name == name)?;
    let mut renamed = now.scenarios.iter().filter(|scenario| !before.scenarios.iter().any(|known| known.name == scenario.name) && scenario.run == was.run && scenario.changes == was.changes);
    match (renamed.next(), renamed.next()) {
        (Some(one), None) => Some(one.name.clone()),
        _ => None,
    }
}
