//! The Runs tab (spec issue 255, PR 3, a browser of the results store since spec issue 297's
//! Runs and verdicts): the project's runs, newest first, an experiment's variants grouped under it,
//! filtered to the open model and by a search, and on the right a run's results or an
//! experiment's table as `experiment_table` gives it, with no egui types.

use crate::stored::StoredRun;
use serde_json::Value;
use std::collections::HashMap;

/// One run in the list, or an experiment with its variants under it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: String,
    pub label: Option<String>,
    pub model: String,
    /// SHA-256 of the canonical model file it ran, before a scenario's changed values, to tell a
    /// run of an older version of the model.
    pub model_hash: String,
    pub state: String,
    pub observations: u64,
    /// How many of its observations have ended, counted by the list's own query (issue 292).
    pub ended: u64,
    /// When it started, as the store keeps it.
    pub started: String,
    /// A quick run: started without the model being validated since its last change (spec issue
    /// 353, PR E5). An experiment's variants are quick when its base is.
    pub quick: bool,
    /// The libraries it ran as the model's drafts had them, such as `robots, conveyors`.
    pub drafts: String,
    /// The variants run beside it, in the order given, for an experiment's base.
    pub variants: Vec<RunRow>,
}

impl RunRow {
    /// Its name in the list: its label and id, such as "two more mills (run-4)".
    pub fn name(&self) -> String {
        match &self.label {
            Some(label) => format!("{label} ({})", self.id),
            None => self.id.clone(),
        }
    }

    /// Its observations in words: "4/10 obs." while some haven't ended, "10 obs." once all have.
    pub fn observations_words(&self) -> String {
        if self.ended < self.observations {
            format!("{}/{} obs.", self.ended, self.observations)
        } else {
            format!("{} obs.", self.observations)
        }
    }

    pub fn is_experiment(&self) -> bool {
        !self.variants.is_empty()
    }

    /// Whether it ran another version of the model than `hash`, the open file's model hash.
    pub fn older(&self, hash: Option<&str>) -> bool {
        hash.is_some_and(|hash| !self.model_hash.is_empty() && self.model_hash != hash)
    }

    /// Whether it, or for an experiment any of its variants, is still queued or running.
    pub fn going(&self) -> bool {
        std::iter::once(self).chain(&self.variants).any(|row| row.state == "queued" || row.state == "running")
    }

    /// Whether `search` finds it, by its id or label, case aside: an experiment if any of its
    /// variants is found too.
    fn found_by(&self, search: &str) -> bool {
        let search = search.trim().to_lowercase();
        let one = |row: &RunRow| row.id.to_lowercase().contains(&search) || row.label.as_deref().is_some_and(|label| label.to_lowercase().contains(&search));
        search.is_empty() || one(self) || self.variants.iter().any(one)
    }
}

/// The SQL the list is read with: runs other than scenarios' checks (and those of the stages before them), newest first, at most
/// [`RUNS_LISTED`].
pub fn runs_query() -> String {
    format!(
        "SELECT id, label, model_path, state, observations, started, experiment, (SELECT COUNT(*) FROM observations WHERE observations.run = runs.id), coalesce(base_hash, model_hash), quick, (SELECT group_concat(library, ', ') FROM run_libraries WHERE run_libraries.run = runs.id AND draft_hash IS NOT NULL) FROM runs WHERE stage IS NULL AND check_number IS NULL ORDER BY number DESC LIMIT {RUNS_LISTED}"
    )
}

/// The most runs the list reads.
pub const RUNS_LISTED: usize = 500;

/// The runs from `query_results`' answer to [`runs_query`], each experiment's variants under its
/// base, newest first, a variant whose base wasn't read shown alone.
pub fn grouped(answer: &Value) -> Vec<RunRow> {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let mut rows: Vec<(RunRow, Option<String>)> = Vec::new();
    for row in answer["rows"].as_array().into_iter().flatten() {
        let run = RunRow {
            id: text(&row[0]).unwrap_or_default(),
            label: text(&row[1]),
            model: text(&row[2]).unwrap_or_default(),
            state: text(&row[3]).unwrap_or_default(),
            observations: row[4].as_u64().unwrap_or_default(),
            ended: row[7].as_u64().unwrap_or_default(),
            model_hash: text(&row[8]).unwrap_or_default(),
            started: text(&row[5]).unwrap_or_default(),
            quick: row[9].as_i64() == Some(1),
            drafts: text(&row[10]).unwrap_or_default(),
            variants: Vec::new(),
        };
        let experiment = text(&row[6]).filter(|experiment| *experiment != run.id);
        rows.push((run, experiment));
    }
    let bases: Vec<String> = rows.iter().filter(|(_, experiment)| experiment.is_none()).map(|(run, _)| run.id.clone()).collect();
    let mut listed: Vec<RunRow> = Vec::new();
    let mut variants: Vec<(RunRow, String)> = Vec::new();
    for (run, experiment) in rows {
        match experiment {
            Some(base) if bases.contains(&base) => variants.push((run, base)),
            _ => listed.push(run),
        }
    }
    // Newest first in the list, but variants in the order they were given, which is oldest first.
    for (run, base) in variants.into_iter().rev() {
        if let Some(parent) = listed.iter_mut().find(|parent| parent.id == base) {
            parent.variants.push(run);
        }
    }
    listed
}

/// One cell of an experiment's table.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub mean: f64,
    pub ci95: Option<[f64; 2]>,
    /// For a variant: its difference from the base, its interval and whether that leaves out 0.
    pub difference: Option<(f64, Option<[f64; 2]>, bool)>,
}

impl Cell {
    /// The mean with its interval, such as "312 [305, 319]".
    pub fn text(&self) -> String {
        match self.ci95 {
            Some([low, high]) => format!("{} [{}, {}]", number(self.mean), number(low), number(high)),
            None => number(self.mean),
        }
    }

    /// The difference from the base, signed, with its interval, such as "+12.5 [+8.1, +16.9]".
    pub fn difference_text(&self) -> Option<String> {
        let (value, ci95, _) = self.difference?;
        Some(match ci95 {
            Some([low, high]) => format!("{} [{}, {}]", signed(value), signed(low), signed(high)),
            None => signed(value),
        })
    }

    /// The difference is clear: its interval leaves out 0.
    pub fn clear(&self) -> bool {
        self.difference.is_some_and(|(_, _, clear)| clear)
    }
}

fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_string() } else { text.to_string() }
}

fn signed(value: f64) -> String {
    if value > 0.0 { format!("+{}", number(value)) } else { number(value) }
}

/// One row of an experiment's table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub label: String,
    pub run: String,
    pub base: bool,
    pub state: String,
    /// What the variant changes, as commands or changes, for the hover.
    pub changes: String,
    pub cells: Vec<Option<Cell>>,
    /// Whether it meets every agreed line, `None` without lines or results yet.
    pub meets: Option<bool>,
    /// The lines it doesn't meet, then those undecided, by id.
    pub not_met: Vec<String>,
    pub undecided: Vec<String>,
}

impl TableRow {
    /// What the Lines column says: "all met", "not met: e1, e3", "undecided: e2" or nothing.
    pub fn lines_text(&self) -> String {
        match self.meets {
            Some(true) => "all met".to_string(),
            Some(false) if !self.not_met.is_empty() => format!("not met: {}", self.not_met.join(", ")),
            Some(false) => format!("undecided: {}", self.undecided.join(", ")),
            None => String::new(),
        }
    }
}

/// An experiment's table, as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub experiment: String,
    pub model: String,
    pub observations: u64,
    pub figures: Vec<String>,
    pub rows: Vec<TableRow>,
}

impl Table {
    /// Whether any run of it is still queued or running, so the window reads it again.
    pub fn going(&self) -> bool {
        self.rows.iter().any(|row| row.state == "queued" || row.state == "running")
    }
}

/// The table in `experiment_table`'s answer.
pub fn table(answer: &Value) -> Table {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let pair = |value: &Value| value.as_array().filter(|pair| pair.len() == 2).and_then(|pair| Some([pair[0].as_f64()?, pair[1].as_f64()?]));
    let names = |value: &Value| value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
    let rows = answer["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let cells = row["figures"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|cell| {
                    let mean = cell["mean"].as_f64()?;
                    let difference = cell.get("difference").and_then(|difference| Some((difference["value"].as_f64()?, pair(&difference["ci95"]), difference["clear"] == true)));
                    Some(Cell { mean, ci95: pair(&cell["ci95"]), difference })
                })
                .collect();
            // An older run's variants give `changes` (spec issue 353, PR E5), worded as the
            // change operations they would be now.
            let worded = |change: &Value| crabsim_catalogue::recorded_call(change).and_then(|(operation, call)| crabsim_catalogue::word_call(operation, &call)).map(|lines| lines.join("; ")).unwrap_or_else(|| change.to_string());
            let mut changes: Vec<String> = row["changes"].as_array().into_iter().flatten().map(worded).collect();
            if let Some(commands) = row["commands"].as_str() {
                changes.push(commands.to_string());
            }
            let base = row["base"] == true;
            TableRow {
                label: row["label"].as_str().map(str::to_owned).unwrap_or_else(|| if base { "base".to_string() } else { text(&row["run"]) }),
                run: text(&row["run"]),
                base,
                state: text(&row["state"]),
                changes: changes.join("; "),
                cells,
                meets: row["meets_every_line"].as_bool(),
                not_met: names(&row["not_met"]),
                undecided: names(&row["undecided"]),
            }
        })
        .collect();
    Table {
        experiment: text(&answer["experiment"]),
        model: text(&answer["model"]),
        observations: answer["observations"].as_u64().unwrap_or_default(),
        figures: names(&answer["figures"]),
        rows,
    }
}

/// What the Runs tab shows on its right: a run's results, or an experiment's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    /// A run, or a variant of an experiment, by its id.
    Run(String),
    /// An experiment, by its base run's id.
    Experiment(String),
}

/// The Runs tab's state (spec issue 297, after its stack): the runs read last, the filter, what
/// shows on the right and what was read of it.
#[derive(Debug, Clone, Default)]
pub struct Runs {
    pub rows: Option<Result<Vec<RunRow>, String>>,
    /// Every model's runs, not only the open model's.
    pub all_models: bool,
    /// Quick runs are left out of the list.
    pub hide_quick: bool,
    /// The search typed, by id or label.
    pub search: String,
    /// What shows on the right.
    pub shown: Option<Shown>,
    /// The experiment's table shown.
    pub table: Option<Result<Table, String>>,
    /// The run's results shown.
    pub run: Option<Result<StoredRun, String>>,
    /// The results of runs that ended, by id, read once, since they never change.
    pub kept: HashMap<String, StoredRun>,
    /// The run whose results are being read, away from the drawing thread, by the number of the
    /// question: only the last one's answer counts.
    pub asked: Option<(String, u64)>,
    pub questions: u64,
    /// What shows of the run may have changed, as its label did: it stays until it is read again.
    pub outdated: bool,
    /// The experiments folded open in the list.
    pub unfolded: Vec<String>,
    /// The run being labelled, with the label typed.
    pub labelling: Option<(String, String)>,
    /// The run the user asked to forget, waiting for their yes.
    pub forgetting: Option<String>,
    /// Why the last Label, Cancel or Forget was refused.
    pub refusal: Option<String>,
}

impl Runs {
    /// Shows a run's results or an experiment's table on the right, which the window then reads.
    pub fn show(&mut self, shown: Shown) {
        if self.shown.as_ref() == Some(&shown) {
            return;
        }
        self.table = None;
        self.run = match &shown {
            Shown::Run(id) => self.kept.get(id).cloned().map(Ok),
            Shown::Experiment(_) => None,
        };
        self.outdated = false;
        self.shown = Some(shown);
    }

    /// Shows the run `id`, as a link to it does: an experiment's base shows its table. Unfolds the
    /// experiment a variant is in, and lists quick runs again if it is one.
    pub fn go_to(&mut self, id: &str) {
        let rows: Vec<RunRow> = self.rows.as_ref().and_then(|rows| rows.as_ref().ok()).cloned().unwrap_or_default();
        if let Some(experiment) = rows.iter().find(|row| row.variants.iter().any(|variant| variant.id == id))
            && !self.is_unfolded(&experiment.id)
        {
            self.unfolded.push(experiment.id.clone());
        }
        if rows.iter().any(|row| row.id == id && row.is_experiment()) {
            self.show(Shown::Experiment(id.to_string()));
        } else {
            self.show(Shown::Run(id.to_string()));
        }
        self.search.clear();
        if rows.iter().any(|row| row.quick && (row.id == id || row.variants.iter().any(|variant| variant.id == id))) {
            self.hide_quick = false;
        }
    }

    /// Closes what shows on the right if it is a run of another model than `model`, the open one,
    /// and only the open model's runs are listed, as when another model opens.
    pub fn close_another_models(&mut self, model: Option<&str>) {
        let (Some(Shown::Run(id) | Shown::Experiment(id)), Some(model), false) = (&self.shown, model, self.all_models) else { return };
        let rows = self.rows.as_ref().and_then(|rows| rows.as_ref().ok()).map(Vec::as_slice).unwrap_or_default();
        let of_model = rows.iter().filter(|row| row.model == model).any(|row| row.id == *id || row.variants.iter().any(|variant| variant.id == *id));
        if !of_model {
            self.close();
        }
    }

    pub fn close(&mut self) {
        self.shown = None;
        self.table = None;
        self.run = None;
    }

    /// The run shown, by its id, if a run shows.
    pub fn shown_run(&self) -> Option<&str> {
        match &self.shown {
            Some(Shown::Run(id)) => Some(id),
            _ => None,
        }
    }

    /// The experiment shown, by its base run's id, if one shows.
    pub fn shown_experiment(&self) -> Option<&str> {
        match &self.shown {
            Some(Shown::Experiment(id)) => Some(id),
            _ => None,
        }
    }

    /// Whether what shows on the right needs reading: nothing read yet, or still going.
    pub fn wants_reading(&self) -> bool {
        match &self.shown {
            None => false,
            // Of one that ended only the files it read can be others by now.
            Some(Shown::Run(_)) => self.unread() || matches!(&self.run, Some(Ok(run)) if run.going() || !run.files.read.is_empty()),
            Some(Shown::Experiment(_)) => self.table.as_ref().is_none_or(|table| table.as_ref().is_ok_and(Table::going)),
        }
    }

    /// Whether what shows on the right wasn't read yet, or is outdated, so that it is read at once.
    pub fn unread(&self) -> bool {
        match &self.shown {
            None => false,
            Some(Shown::Run(_)) => self.run.is_none() || self.outdated,
            Some(Shown::Experiment(_)) => self.table.is_none(),
        }
    }

    /// Asks for the results of the run `id`: the question's number, or none while the answer to the
    /// same one is on its way.
    pub fn ask(&mut self, id: &str) -> Option<u64> {
        if self.asked.as_ref().is_some_and(|(asked, _)| asked == id) {
            return None;
        }
        self.questions += 1;
        self.asked = Some((id.to_string(), self.questions));
        Some(self.questions)
    }

    /// Takes the answer to a question, unless another was asked since or the run was relabelled or
    /// forgotten, and keeps the results of a run that ended.
    pub fn read_run(&mut self, question: u64, read: Result<StoredRun, String>) {
        let Some((id, _)) = self.asked.take_if(|(_, asked)| *asked == question) else { return };
        if let Ok(run) = &read
            && !run.going()
        {
            self.kept.insert(run.id.clone(), run.clone());
        }
        if self.shown_run() == Some(id.as_str()) {
            self.run = Some(read);
            self.outdated = false;
        }
    }

    /// Forgets what was kept of a run, as when it is relabelled or forgotten.
    pub fn forget_kept(&mut self, id: &str) {
        self.kept.remove(id);
        self.asked.take_if(|(asked, _)| asked == id);
        if self.shown_run() == Some(id) {
            self.outdated = true;
        }
    }

    /// How many observations of the run `id` the list counted as ended.
    pub fn ended_of(&self, id: &str) -> u64 {
        self.rows
            .as_ref()
            .and_then(|rows| rows.as_ref().ok())
            .and_then(|rows| rows.iter().flat_map(|row| std::iter::once(row).chain(&row.variants)).find(|row| row.id == id))
            .map_or(0, |row| row.ended)
    }

    /// Whether the run `id` ran an older version of the model than `hash`: for a variant, whether
    /// its experiment's base did, since a variant runs the model its commands changed.
    pub fn older(&self, id: &str, hash: Option<&str>) -> bool {
        let rows = self.rows.as_ref().and_then(|rows| rows.as_ref().ok()).map(Vec::as_slice).unwrap_or_default();
        rows.iter().find(|row| row.id == id || row.variants.iter().any(|variant| variant.id == id)).is_some_and(|row| row.older(hash))
    }

    /// The rows the list shows: the open model's (`model`, by its path) unless every model's are
    /// asked for, quick ones unless hidden, found by the search.
    pub fn visible(&self, model: Option<&str>) -> Vec<RunRow> {
        let rows = self.rows.as_ref().and_then(|rows| rows.as_ref().ok()).map(Vec::as_slice).unwrap_or_default();
        rows.iter().filter(|row| self.all_models || model.is_none_or(|model| row.model == model)).filter(|row| !(self.hide_quick && row.quick)).filter(|row| row.found_by(&self.search)).cloned().collect()
    }

    /// Whether the list has quick runs to hide: the open model's (`model`) unless every model's are
    /// asked for.
    pub fn any_quick(&self, model: Option<&str>) -> bool {
        let rows = self.rows.as_ref().and_then(|rows| rows.as_ref().ok()).map(Vec::as_slice).unwrap_or_default();
        rows.iter().any(|row| row.quick && (self.all_models || model.is_none_or(|model| row.model == model)))
    }

    /// Why the list is empty, in words. Checks' runs are left out of it (`runs_query`), which has
    /// to be said, or it seems to deny the runs What the model must do names (issue 383).
    pub fn why_empty(&self, model: Option<&str>) -> &'static str {
        if !self.search.trim().is_empty() {
            "No runs found."
        } else if self.hide_quick && self.any_quick(model) {
            "Only quick runs, which are hidden."
        } else {
            "No runs to list yet. The runs that check a scenario aren't listed here: their verdicts are in What the model must do. A run an agent starts, or crabsim run on the command line, is listed here."
        }
    }

    /// Folds an experiment's variants open or shut in the list.
    pub fn toggle(&mut self, experiment: &str) {
        match self.unfolded.iter().position(|id| id == experiment) {
            Some(place) => {
                self.unfolded.remove(place);
            }
            None => self.unfolded.push(experiment.to_string()),
        }
    }

    pub fn is_unfolded(&self, experiment: &str) -> bool {
        self.unfolded.iter().any(|id| id == experiment)
    }

    /// Whether anything shown is still going, so the window reads it again soon.
    pub fn going(&self) -> bool {
        let listed = self.rows.as_ref().and_then(|rows| rows.as_ref().ok()).is_some_and(|rows| rows.iter().any(RunRow::going));
        let run = self.run.as_ref().and_then(|run| run.as_ref().ok()).is_some_and(StoredRun::going);
        listed || run || self.table.as_ref().and_then(|table| table.as_ref().ok()).is_some_and(Table::going)
    }
}
