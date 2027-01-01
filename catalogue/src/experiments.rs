//! An experiment's table (spec issue 255, PR 1): the base run and its variants, one row each, with
//! the figures asked for, each with its 95% interval and its difference from the base, paired
//! observation by observation, and whether each variant meets the agreed lines.

use crate::store::FINISHED;
use crate::compare::Difference;
use crate::error::OperationError;
use crate::jobs::{run_number, RunInput, RunState, RunStatus};
use crate::results::{mean_and_interval, shown, STATISTICS};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::expect::Verdict;
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<ExperimentTable>()]
}

pub struct ExperimentTable;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExperimentTableInput {
    /// The experiment's run, as start_run gave it, or any of its variants' runs.
    pub run: String,
    /// The columns, each `<instance>.<statistic>` as the store names it, such as
    /// `Shipping.throughput_per_hour` or `Buffer 1.mean_mus`. Left out, each Drain's throughput.
    pub figures: Option<Vec<String>>,
}

/// One figure of one row.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Cell {
    /// The mean over the observations that ended, to 4 significant digits.
    pub mean: f64,
    /// Its 95% confidence interval, with fewer than two observations none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci95: Option<[f64; 2]>,
    /// For a variant, its difference from the base, paired observation by observation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub difference: Option<Change>,
}

/// A variant's difference from the base in one figure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Change {
    /// The variant minus the base.
    pub value: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci95: Option<[f64; 2]>,
    /// The interval leaves out 0. Across many cells, a few are clear by chance alone.
    pub clear: bool,
}

/// One run of the experiment.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Row {
    /// The variant's label, or the base's own, if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub run: String,
    /// The base, which the differences are from.
    pub base: bool,
    pub state: RunState,
    /// For a run before variants took commands only, its changes; to send on through the
    /// change operations with a claim when it wins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<String>,
    /// One per column, in order, null where its run has no value, such as an instance a variant
    /// removed.
    pub figures: Vec<Option<Cell>>,
    /// Whether it meets every agreed line, judged over the experiment's settings rather than
    /// each line's own. Left out without agreed lines or before any observation ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meets_every_line: Option<bool>,
    /// The agreed lines it doesn't meet, by id, and those undecided or in error.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_met: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undecided: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ExperimentTableOutput {
    /// The experiment's base run.
    pub experiment: String,
    pub model: String,
    pub seed: String,
    pub observations: u32,
    /// The columns, as asked for.
    pub figures: Vec<String>,
    /// The base first, then the variants in the order given.
    pub rows: Vec<Row>,
}

impl Operation for ExperimentTable {
    const NAME: &'static str = "experiment_table";
    const DESCRIPTION: &'static str = "The table of an experiment start_run ran with `variants`: a row for the base and each variant, with its run, state, changes and commands, a column per figure (`<instance>.<statistic>`, by default each Drain's throughput_per_hour) with its mean, 95% interval and, for a variant, its paired difference from the base (`clear` when its interval leaves out 0), and, for an experiment in a `scenario`, whether it meets every agreed line counting there, naming those `not_met` or `undecided`. Send the winner's commands on with run_commands.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = ExperimentTableInput;
    type Output = ExperimentTableOutput;

    fn run(catalogue: &Catalogue, input: ExperimentTableInput) -> Result<ExperimentTableOutput, OperationError> {
        let number = run_number(&input.run)?;
        let store = catalogue.swept_store()?;
        let connection = store.connection();
        let experiment: Option<Option<String>> = connection.query_row("SELECT experiment FROM runs WHERE number = ?1", [number], |row| row.get(0)).optional()?;
        let Some(experiment) = experiment else {
            return Err(OperationError::not_found(format!("there is no run `{}` in the results store", input.run)));
        };
        let Some(experiment) = experiment else {
            return Err(OperationError::invalid_input(format!(
                "`{}` isn't part of an experiment with variants: give start_run `variants`, or compare two runs with compare_runs",
                input.run
            )));
        };
        // The runs, the base first.
        let mut runs: Vec<Stored> = Vec::new();
        let mut statement = connection.prepare(
            "SELECT id, label, variant, model_path, model_text, seed, observations, deterministic, length_s FROM runs WHERE experiment = ?1 ORDER BY (id = ?1) DESC, number",
        )?;
        let read = |row: &rusqlite::Row<'_>| {
            Ok(Stored {
                id: row.get(0)?,
                label: row.get(1)?,
                variant: row.get(2)?,
                model_path: row.get(3)?,
                model_text: row.get(4)?,
                seed: row.get(5)?,
                observations: row.get(6)?,
                deterministic: row.get(7)?,
                length_s: row.get(8)?,
            })
        };
        for row in statement.query_map([&experiment], read)? {
            runs.push(row?);
        }
        drop(statement);
        let base = runs.first().filter(|run| run.id == experiment).ok_or_else(|| OperationError::not_found(format!("the experiment's base run `{experiment}` was forgotten")))?;
        let model_of = |run: &Stored| crate::libraries::load_ran(catalogue, connection, &run.id, &run.model_text);
        let base_model = model_of(base).map_err(|_| OperationError::run_error(format!("the model `{experiment}` ran can't be read back")))?;

        // The columns: what was asked for, or each Drain's throughput.
        let figures: Vec<String> = match input.figures {
            Some(figures) => figures,
            None => (0..base_model.instances.len())
                .filter(|&index| base_model.resolve(index).is_some_and(|resolved| resolved.built_in == "Drain"))
                .map(|index| format!("{}.throughput_per_hour", base_model.instances[index].name))
                .collect(),
        };
        let mut columns = Vec::new();
        for figure in &figures {
            let Some((object, statistic)) = figure.rsplit_once('.') else {
                return Err(OperationError::invalid_input(format!("`{figure}` isn't `<instance>.<statistic>`, such as `Shipping.throughput_per_hour`")));
            };
            if !STATISTICS.contains(&statistic) {
                return Err(OperationError::invalid_input(format!("`{statistic}` in `{figure}` isn't a statistic the store keeps: they are {}", STATISTICS.join(", "))));
            }
            // Whether it is a table in the first model that has it, which may be a variant alone.
            let is_table = |model: &crabsim_model::Model| model.instances.iter().find(|instance| instance.name == object).map(|instance| model.is_table_class(&instance.class));
            match is_table(&base_model).or_else(|| runs.iter().find_map(|run| is_table(&model_of(run).ok()?))) {
                Some(false) => {}
                Some(true) => return Err(crate::results::a_table(object)),
                None => return Err(OperationError::not_found(format!("no model of `{experiment}`'s experiment has an instance called `{object}`"))),
            }
            columns.push((object.to_string(), statistic.to_string()));
        }

        let mut values = connection.prepare(&format!("SELECT observation, value FROM statistics WHERE run = ?1 AND object = ?2 AND statistic = ?3 AND built_in_class != 'MU' AND {FINISHED}"))?;
        let mut of = |run: &str, object: &str, statistic: &str| -> rusqlite::Result<BTreeMap<u32, f64>> {
            values.query_map(params![run, object, statistic], |row| Ok((row.get::<_, u32>(0)?, row.get::<_, f64>(1)?)))?.collect()
        };
        // An observation that ended without a statistic's row had it at 0, as results read it.
        let mut ended_of = connection.prepare("SELECT number FROM observations WHERE run = ?1 AND error IS NULL")?;
        let mut ended = |run: &str| -> rusqlite::Result<Vec<u32>> { ended_of.query_map([run], |row| row.get(0))?.collect() };
        let base_values: Vec<BTreeMap<u32, f64>> = {
            let observed = ended(&base.id)?;
            columns.iter().map(|(object, statistic)| of(&base.id, object, statistic).map(|found| filled(found, &observed))).collect::<Result<_, _>>()?
        };

        let mut rows = Vec::new();
        for run in &runs {
            let is_base = run.id == experiment;
            let model = model_of(run).ok();
            let observed = ended(&run.id)?;
            let mut cells = Vec::new();
            for (column, (object, statistic)) in columns.iter().enumerate() {
                let has = model.as_ref().is_some_and(|model| model.instances.iter().any(|instance| &instance.name == object));
                if !has || observed.is_empty() {
                    cells.push(None);
                    continue;
                }
                let found = filled(of(&run.id, object, statistic)?, &observed);
                let present: Vec<f64> = found.values().copied().collect();
                let (mean, ci95) = mean_and_interval(&present);
                let difference = (!is_base).then(|| Difference::paired(&base_values[column], &found)).flatten().map(|difference| Change {
                    value: difference.difference,
                    ci95: difference.ci95,
                    clear: difference.clear,
                });
                cells.push(Some(Cell { mean: shown(mean), ci95: ci95.map(|[low, high]| [shown(low), shown(high)]), difference }));
            }
            // The agreed lines, judged over the experiment's settings.
            let length = crabsim::SimTime::from_secs_f64(run.length_s);
            let verdicts = crate::expectations::verdicts(catalogue, connection, &run.id, &run.model_text, run.deterministic, length)?;
            let agreed: Vec<_> = verdicts.iter().filter(|verdict| verdict.draft_of.is_none()).collect();
            let named = |wanted: &[Verdict]| agreed.iter().filter(|verdict| wanted.contains(&verdict.verdict)).map(|verdict| verdict.id.clone()).collect::<Vec<_>>();
            let not_met = named(&[Verdict::NotMet]);
            let undecided = named(&[Verdict::Undecided, Verdict::Error]);
            let meets_every_line = (!agreed.is_empty() && !observed.is_empty()).then_some(not_met.is_empty() && undecided.is_empty());
            let (changes, commands) = match run.variant.as_deref().and_then(|variant| serde_json::from_str::<serde_json::Value>(variant).ok()) {
                Some(variant) => (variant["changes"].as_array().cloned().unwrap_or_default(), variant["commands"].as_str().map(str::to_owned)),
                None => (Vec::new(), None),
            };
            rows.push(Row {
                label: run.label.clone(),
                run: run.id.clone(),
                base: is_base,
                state: RunState::Queued,
                changes,
                commands,
                figures: cells,
                meets_every_line,
                not_met,
                undecided,
            });
        }
        drop(values);
        drop(ended_of);
        let (model, seed, observations) = (base.model_path.clone(), base.seed.clone(), base.observations);
        drop(store);
        for row in &mut rows {
            row.state = RunStatus::run(catalogue, RunInput { run: row.run.clone() })?.state;
        }
        Ok(ExperimentTableOutput { experiment, model, seed, observations, figures, rows })
    }
}

/// What the store holds of one of the experiment's runs.
struct Stored {
    id: String,
    label: Option<String>,
    variant: Option<String>,
    model_path: String,
    model_text: String,
    seed: String,
    observations: u32,
    deterministic: bool,
    length_s: f64,
}

/// A statistic's values by observation, 0 for each observation that ended without a row of it.
fn filled(mut found: BTreeMap<u32, f64>, ended: &[u32]) -> BTreeMap<u32, f64> {
    found.retain(|observation, _| ended.contains(observation));
    for &observation in ended {
        found.entry(observation).or_insert(0.0);
    }
    found
}
