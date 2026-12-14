//! The Runs tab (spec issue 255, PR 3): the folder's runs, newest first, an experiment's variants
//! grouped under it, and an experiment's table as `experiment_table` gives it, with no egui types.

use serde_json::Value;

/// One run in the list, or an experiment with its variants under it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: String,
    pub label: Option<String>,
    pub model: String,
    pub state: String,
    pub observations: u64,
    /// How many of its observations have ended, counted by the list's own query (issue 292).
    pub ended: u64,
    /// When it started, as the store keeps it.
    pub started: String,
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
}

/// The SQL the list is read with: runs other than stages' checks, newest first, at most
/// [`RUNS_LISTED`].
pub fn runs_query() -> String {
    format!(
        "SELECT id, label, model_path, state, observations, started, experiment, (SELECT COUNT(*) FROM observations WHERE observations.run = runs.id) FROM runs WHERE stage IS NULL ORDER BY number DESC LIMIT {RUNS_LISTED}"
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
            started: text(&row[5]).unwrap_or_default(),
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
            let mut changes: Vec<String> = row["changes"].as_array().into_iter().flatten().map(|change| crabsim_catalogue::word_change(change).unwrap_or_else(|_| change.to_string())).collect();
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

/// The Runs tab's state: the runs read last, which experiment's table is open, and the table.
#[derive(Debug, Clone, Default)]
pub struct Runs {
    pub rows: Option<Result<Vec<RunRow>, String>>,
    /// The experiment whose table is open, by its base run's id.
    pub open: Option<String>,
    pub table: Option<Result<Table, String>>,
    /// The experiments folded open in the list.
    pub unfolded: Vec<String>,
}

impl Runs {
    /// Opens an experiment's table, which the window then reads.
    pub fn open_table(&mut self, experiment: &str) {
        if self.open.as_deref() != Some(experiment) {
            self.open = Some(experiment.to_string());
            self.table = None;
        }
    }

    pub fn close_table(&mut self) {
        self.open = None;
        self.table = None;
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
        let listed = self.rows.as_ref().and_then(|rows| rows.as_ref().ok()).is_some_and(|rows| {
            rows.iter().flat_map(|row| std::iter::once(row).chain(&row.variants)).any(|row| row.state == "queued" || row.state == "running")
        });
        listed || self.table.as_ref().and_then(|table| table.as_ref().ok()).is_some_and(Table::going)
    }
}
