//! The results store: one SQLite database, `<models folder>/.crabsim/results.sqlite`, keeping
//! every run's settings, its model's canonical text, each observation and each figure, so results
//! survive restarts and can be queried with SQL (ADR 0010). WAL mode lets a CLI and an MCP server
//! use it at once.

use crate::crabsim_file::Database;
use crate::error::OperationError;
use crate::unsaved::When;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The store's file name inside `.crabsim`.
pub const STORE_FILE: &str = "results.sqlite";

/// The tables' version, kept in SQLite's `user_version`. A change to the tables raises it.
pub(crate) const TABLES_VERSION: i64 = 18;

/// The most rows `query_results` returns.
pub const QUERY_ROW_LIMIT: usize = 1_000;

/// How long `query_results` may take.
pub const QUERY_TIME_LIMIT: Duration = Duration::from_secs(5);

/// A run's columns after its number and id, for the table of those the user last saved too
/// (`unsaved.rs`).
macro_rules! run_columns {
    () => {
        "model_path TEXT NOT NULL,
    model_text TEXT NOT NULL,
    model_hash TEXT NOT NULL,
    seed TEXT NOT NULL,
    length_s REAL NOT NULL,
    warm_up_s REAL NOT NULL,
    observations INTEGER NOT NULL,
    label TEXT,
    source TEXT NOT NULL,
    crabsim_version TEXT NOT NULL,
    started TEXT NOT NULL,
    finished TEXT,
    state TEXT NOT NULL,
    process TEXT,
    crabsim_build TEXT,
    agent TEXT,
    deterministic INTEGER NOT NULL DEFAULT 0,
    stage TEXT,
    check_number INTEGER,
    checked_change INTEGER,
    expectations TEXT,
    experiment TEXT,
    variant TEXT,
    quick INTEGER NOT NULL DEFAULT 0,
    scenario TEXT,
    scenario_text TEXT,
    base_hash TEXT"
    };
}
pub(crate) use run_columns;

pub(crate) const TABLES: &str = concat!(
    "
CREATE TABLE IF NOT EXISTS runs (
    number INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT GENERATED ALWAYS AS ('run-' || number) VIRTUAL UNIQUE,
    ",
    run_columns!(),
    "
);
CREATE TABLE IF NOT EXISTS observations (
    run TEXT NOT NULL,
    number INTEGER NOT NULL,
    seed TEXT NOT NULL,
    events INTEGER NOT NULL,
    wall_time_s REAL NOT NULL,
    error TEXT,
    error_time_s REAL,
    PRIMARY KEY (run, number)
);
CREATE TABLE IF NOT EXISTS statistics (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    object TEXT NOT NULL,
    class TEXT NOT NULL,
    built_in_class TEXT NOT NULL,
    statistic TEXT NOT NULL,
    value REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS statistics_by_run ON statistics (run, statistic, object);
CREATE INDEX IF NOT EXISTS statistics_by_object ON statistics (run, object);
CREATE TABLE IF NOT EXISTS histograms (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    object TEXT NOT NULL,
    from_mus INTEGER NOT NULL,
    to_mus INTEGER,
    time_s REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS histograms_by_object ON histograms (run, object);
CREATE TABLE IF NOT EXISTS failure_profiles (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    object TEXT NOT NULL,
    profile TEXT NOT NULL,
    failures INTEGER NOT NULL,
    failed_s REAL NOT NULL,
    time_basis TEXT,
    availability REAL
);
CREATE INDEX IF NOT EXISTS failure_profiles_by_object ON failure_profiles (run, object);
CREATE TABLE IF NOT EXISTS expectation_values (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    expectation TEXT NOT NULL,
    object TEXT,
    value REAL
);
CREATE INDEX IF NOT EXISTS expectation_values_by_run ON expectation_values (run, expectation);
CREATE TABLE IF NOT EXISTS violations (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    expectation TEXT NOT NULL,
    time_s REAL NOT NULL,
    object TEXT NOT NULL,
    mu INTEGER NOT NULL,
    value REAL NOT NULL,
    class TEXT,
    step TEXT
);
CREATE INDEX IF NOT EXISTS violations_by_run ON violations (run, expectation);
CREATE TABLE IF NOT EXISTS code_modules (
    run TEXT NOT NULL,
    module TEXT NOT NULL,
    hash TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS code_modules_by_run ON code_modules (run);
CREATE TABLE IF NOT EXISTS run_libraries (
    run TEXT NOT NULL,
    library TEXT NOT NULL,
    version INTEGER NOT NULL,
    needed_by TEXT,
    draft_file TEXT,
    draft_hash TEXT
);
CREATE INDEX IF NOT EXISTS run_libraries_by_run ON run_libraries (run);
CREATE TABLE IF NOT EXISTS performance (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    part TEXT NOT NULL,
    function TEXT,
    object TEXT,
    events INTEGER,
    simulated_s REAL,
    calls INTEGER,
    fuel INTEGER,
    wall_time_s REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS performance_by_run ON performance (run, part);
CREATE TABLE IF NOT EXISTS log_lines (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    time_s REAL NOT NULL,
    object TEXT,
    function TEXT NOT NULL,
    module_hash TEXT NOT NULL,
    message TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS log_lines_by_run ON log_lines (run, observation);
CREATE TABLE IF NOT EXISTS findings (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    kind TEXT NOT NULL,
    objects TEXT NOT NULL,
    mus TEXT NOT NULL,
    began_s REAL
);
CREATE INDEX IF NOT EXISTS findings_by_run ON findings (run);
CREATE TABLE IF NOT EXISTS files_read (
    run TEXT NOT NULL,
    file TEXT NOT NULL,
    hash TEXT,
    size INTEGER,
    modified_ns INTEGER,
    error TEXT,
    PRIMARY KEY (run, file)
);
CREATE INDEX IF NOT EXISTS files_read_by_hash ON files_read (hash);
CREATE TABLE IF NOT EXISTS file_contents (
    hash TEXT PRIMARY KEY,
    content BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS files_written (
    run TEXT NOT NULL,
    observation INTEGER NOT NULL,
    file TEXT NOT NULL,
    path TEXT NOT NULL,
    size INTEGER NOT NULL,
    time_s REAL NOT NULL,
    error TEXT
);
CREATE INDEX IF NOT EXISTS files_written_by_run ON files_written (run);
"
);

/// The file in the models folder's `.crabsim` describing the results store's tables, columns and
/// statistics for `query_results` (issue 58), which once took up most of its description.
pub const RESULTS_TABLES_FILE: &str = "results-tables.md";

const RESULTS_TABLES: &str = include_str!("results-tables.md");

/// Writes the description of the results store's tables into the models folder's `.crabsim` if it
/// is missing or differs, and gives its path. Its line ends are `\n` whatever git checked out, as
/// the model file format's are, so every build writes the same text.
pub fn write_results_tables(folder: &crate::folder::ModelsFolder) -> std::io::Result<PathBuf> {
    let directory = folder.crabsim_folder();
    std::fs::create_dir_all(&directory)?;
    crate::model_files::write_if_different(&directory, RESULTS_TABLES_FILE, &RESULTS_TABLES.replace("\r\n", "\n"))
}

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<QueryResults>()]
}

/// The results store, open for writing.
pub struct Store {
    connection: Connection,
    path: PathBuf,
    /// It is in a crabsim file, beside the project's files, which a query may not read.
    in_file: bool,
    /// In a crabsim file kept by the user, whether a run waits to be saved.
    when: Option<When>,
}

/// Where a results store is, for a thread that opens it itself.
#[derive(Debug, Clone)]
pub(crate) enum StoreAt {
    /// In a models folder's `.crabsim`.
    Folder(PathBuf),
    File(Database, Option<When>),
}

impl StoreAt {
    pub(crate) fn open(&self) -> Result<Store, OperationError> {
        match self {
            StoreAt::Folder(crabsim_folder) => Store::open(crabsim_folder),
            StoreAt::File(database, when) => Store::in_file(database, when.clone()),
        }
    }
}

/// The condition a query of `run`'s (`?1`) figures ends in: only those of the observations all of
/// whose figures are there, since a large one's are written a piece at a time.
pub(crate) const FINISHED: &str = "observation IN (SELECT number FROM observations WHERE run = ?1)";

/// The tables holding what a run gave, beside its row in `runs`, each by its `run`. What files held
/// is in `file_contents`, by the hashes in `files_read`.
pub(crate) const OF_A_RUN: [&str; 13] = [
    "observations",
    "statistics",
    "histograms",
    "failure_profiles",
    "expectation_values",
    "violations",
    "code_modules",
    "run_libraries",
    "performance",
    "log_lines",
    "findings",
    "files_read",
    "files_written",
];

/// Removes the figures of `run`'s observation numbered `of`, or of all it didn't finish.
pub(crate) fn forget_figures(connection: &Connection, run: &str, of: Option<u32>) -> rusqlite::Result<()> {
    for table in ["statistics", "histograms", "failure_profiles", "log_lines"] {
        match of {
            Some(k) => connection.execute(&format!("DELETE FROM {table} WHERE run = ?1 AND observation = ?2"), rusqlite::params![run, k])?,
            None => connection.execute(&format!("DELETE FROM {table} WHERE run = ?1 AND NOT ({FINISHED})"), [run])?,
        };
    }
    Ok(())
}

impl Store {
    /// The store in a crabsim file, whose tables are there.
    pub(crate) fn in_file(database: &Database, when: Option<When>) -> Result<Store, OperationError> {
        Ok(Store { connection: database.connect()?, path: database.path().to_path_buf(), in_file: true, when })
    }

    /// Opens the store in `crabsim_folder`, creating the folder, the file and its tables if they
    /// don't exist yet.
    pub fn open(crabsim_folder: &Path) -> Result<Store, OperationError> {
        std::fs::create_dir_all(crabsim_folder)
            .map_err(|error| OperationError::run_error(format!("the results store's folder can't be made: {error}")))?;
        let path = crabsim_folder.join(STORE_FILE);
        let mut connection = Connection::open(&path)?;
        connection.busy_timeout(Duration::from_secs(10))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        // One process at a time creates or upgrades the tables.
        let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i64 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > TABLES_VERSION {
            return Err(OperationError::run_error(format!(
                "the results store was written by a newer crabsim (tables version {version}, this one knows {TABLES_VERSION})"
            )));
        }
        transaction.execute_batch(TABLES)?;
        // Version 1 had no `process` column: its runs' processes are unknown.
        if version == 1 {
            transaction.execute_batch("ALTER TABLE runs ADD COLUMN process TEXT")?;
        }
        // Versions 1 and 2 didn't record which build and which agent or user started a run.
        if (1..=2).contains(&version) {
            transaction.execute_batch("ALTER TABLE runs ADD COLUMN crabsim_build TEXT; ALTER TABLE runs ADD COLUMN agent TEXT")?;
        }
        // Versions before 8 had no deterministic runs (ADR 0030): theirs had randomness.
        if (1..=7).contains(&version) {
            let has: bool = transaction.query_row("SELECT count(*) FROM pragma_table_info('runs') WHERE name = 'deterministic'", [], |row| row.get(0))?;
            if !has {
                transaction.execute_batch("ALTER TABLE runs ADD COLUMN deterministic INTEGER NOT NULL DEFAULT 0")?;
            }
        }
        // Versions before 9 had no stages' checks (ADR 0030): their runs were experiments.
        if (1..=8).contains(&version) {
            for (column, kind) in [("stage", "TEXT"), ("check_number", "INTEGER"), ("checked_change", "INTEGER"), ("expectations", "TEXT")] {
                let has: bool = transaction.query_row("SELECT count(*) FROM pragma_table_info('runs') WHERE name = ?1", [column], |row| row.get(0))?;
                if !has {
                    transaction.execute_batch(&format!("ALTER TABLE runs ADD COLUMN {column} {kind}"))?;
                }
            }
        }
        // Versions before 10 had no limits on which MUs an object takes (ADR 0030).
        if (1..=9).contains(&version) {
            for column in ["class", "step"] {
                let has: bool = transaction.query_row("SELECT count(*) FROM pragma_table_info('violations') WHERE name = ?1", [column], |row| row.get(0))?;
                if !has {
                    transaction.execute_batch(&format!("ALTER TABLE violations ADD COLUMN {column} TEXT"))?;
                }
            }
        }
        // Versions before 12 had no experiments of variants (spec issue 255).
        if (1..=11).contains(&version) {
            for column in ["experiment", "variant"] {
                let has: bool = transaction.query_row("SELECT count(*) FROM pragma_table_info('runs') WHERE name = ?1", [column], |row| row.get(0))?;
                if !has {
                    transaction.execute_batch(&format!("ALTER TABLE runs ADD COLUMN {column} TEXT"))?;
                }
            }
        }
        // Version 5 had failure profiles without their time basis and achieved availability.
        if version == 5 {
            transaction.execute_batch("ALTER TABLE failure_profiles ADD COLUMN time_basis TEXT; ALTER TABLE failure_profiles ADD COLUMN availability REAL")?;
        }
        // Version 14 kept no library drafts a run used (ADR 0040, spec issue 339, PR A2).
        if version == 14 {
            transaction.execute_batch("ALTER TABLE run_libraries ADD COLUMN draft_file TEXT; ALTER TABLE run_libraries ADD COLUMN draft_hash TEXT")?;
        }
        // Versions before 16 had no quick runs (spec issue 353, PR E5).
        if (1..=15).contains(&version) {
            let has: bool = transaction.query_row("SELECT count(*) FROM pragma_table_info('runs') WHERE name = 'quick'", [], |row| row.get(0))?;
            if !has {
                transaction.execute_batch("ALTER TABLE runs ADD COLUMN quick INTEGER NOT NULL DEFAULT 0")?;
            }
        }
        // Versions before 17 had stages rather than scenarios (ADR 0043): their checks keep `stage`.
        if (1..=16).contains(&version) {
            for column in ["scenario", "scenario_text", "base_hash"] {
                let has: bool = transaction.query_row("SELECT count(*) FROM pragma_table_info('runs') WHERE name = ?1", [column], |row| row.get(0))?;
                if !has {
                    transaction.execute_batch(&format!("ALTER TABLE runs ADD COLUMN {column} TEXT"))?;
                }
            }
        }
        transaction.pragma_update(None, "user_version", TABLES_VERSION)?;
        transaction.commit()?;
        Ok(Store { connection, path, in_file: false, when: None })
    }

    /// Changes what runs there are by `work`, all of it or none.
    pub(crate) fn change<T>(&self, work: impl FnOnce(&Connection) -> Result<T, OperationError>) -> Result<T, OperationError> {
        let transaction = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        if self.in_file {
            crate::unsaved::before_change(&transaction, self.when.as_ref())?;
        }
        let done = work(&transaction)?;
        transaction.commit()?;
        Ok(done)
    }

    /// Marks interrupted every run still queued or running whose process has ended, keeping the
    /// observations it finished. A run of the first tables' version has no process recorded, so
    /// any process but its own counts it as ended. `own` is this process's lock id.
    pub(crate) fn sweep(&self, crabsim_folder: &Path, own: &str) -> rusqlite::Result<()> {
                let processes = self
            .connection
            .prepare("SELECT DISTINCT process FROM runs WHERE state IN ('queued', 'running')")?
            .query_map([], |row| row.get::<_, Option<String>>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for process in processes {
            let ended = match &process {
                None => true,
                Some(id) => id != own && !crate::process::is_alive(crabsim_folder, id),
            };
            if ended {
                // An observation it was still writing has figures, but isn't among the finished.
                let runs = self
                    .connection
                    .prepare("SELECT id FROM runs WHERE state IN ('queued', 'running') AND process IS ?1")?
                    .query_map([&process], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                for run in runs {
                    forget_figures(&self.connection, &run, None)?;
                }
                self.connection.execute(
                    "UPDATE runs SET state = 'interrupted', finished = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                     WHERE state IN ('queued', 'running') AND process IS ?1",
                    [&process],
                )?;
            }
        }
        Ok(())
    }

    /// Every library version a stored run used (ADR 0040), each once: the models folder keeps
    /// their copies.
    pub(crate) fn run_libraries(&self) -> rusqlite::Result<Vec<(String, u32)>> {
        let mut statement = self.connection.prepare("SELECT DISTINCT library, version FROM run_libraries ORDER BY library, version")?;
        let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?)))?;
        rows.collect()
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }

    /// Runs one read-only query on a connection of its own that can't write, capped at
    /// [`QUERY_ROW_LIMIT`] rows and [`QUERY_TIME_LIMIT`].
    pub fn query(&self, sql: &str) -> Result<QueryResultsOutput, OperationError> {
        let refused = |why: &str| OperationError::invalid_input(format!("{why}. Only one SELECT (or WITH ... SELECT) is allowed, and it can't change the store"));
        let first_word = without_comments(sql).split(|c: char| !c.is_ascii_alphabetic()).find(|word| !word.is_empty()).unwrap_or("").to_ascii_lowercase();
        if first_word != "select" && first_word != "with" {
            return Err(refused("the query doesn't start with SELECT or WITH"));
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut connection = Connection::open_with_flags(&self.path, flags)?;
        connection.busy_timeout(Duration::from_secs(2))?;
        connection.pragma_update(None, "query_only", "ON")?;
        if self.in_file {
            connection.authorizer(Some(|asked: AuthContext<'_>| match asked.action {
                AuthAction::Read { table_name, .. } if crate::crabsim_file::NOT_RESULTS.iter().any(|table| table_name.eq_ignore_ascii_case(table)) => Authorization::Deny,
                _ => Authorization::Allow,
            }))?;
        }
        // No other databases, so a query can't read files outside the models folder.
        connection.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED, 0)?;
        let deadline = Instant::now() + QUERY_TIME_LIMIT;
        connection.progress_handler(10_000, Some(move || Instant::now() > deadline))?;
        add_math_functions(&connection)?;

        let mut statement = connection.prepare(sql).map_err(|error| OperationError::invalid_input(format!("the query can't be run: {error}")))?;
        if !statement.readonly() {
            return Err(refused("the query would change the store"));
        }
        let columns: Vec<String> = statement.column_names().map(String::from).collect();
        let mut rows = statement.query([]).map_err(|error| query_failed(error, deadline))?;
        let mut out = Vec::new();
        let mut truncated = false;
        while let Some(row) = rows.next().map_err(|error| query_failed(error, deadline))? {
            if out.len() == QUERY_ROW_LIMIT {
                truncated = true;
                break;
            }
            let values = (0..columns.len())
                .map(|index| match row.get_ref(index) {
                    Ok(ValueRef::Null) | Err(_) => Value::Null,
                    Ok(ValueRef::Integer(n)) => Value::from(n),
                    Ok(ValueRef::Real(x)) => Value::from(x),
                    Ok(ValueRef::Text(text)) => Value::from(String::from_utf8_lossy(text).into_owned()),
                    // What a file held, which may be megabytes.
                    Ok(ValueRef::Blob(bytes)) => Value::from(format!("{} bytes, read with CAST(… AS TEXT)", bytes.len())),
                })
                .collect();
            out.push(values);
        }
        Ok(QueryResultsOutput { columns, rows: out, truncated })
    }
}

/// `sqrt`, `power`, `ln`, `exp` and `log10`, which the bundled SQLite lacks, so a query can work
/// out a standard deviation or an interval. Like SQLite's own math functions, they give NULL for
/// NULL and for a result that isn't a number, such as `sqrt(-1)`.
fn add_math_functions(connection: &Connection) -> rusqlite::Result<()> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    let finite = |value: f64| value.is_finite().then_some(value);
    for (name, function) in [("sqrt", f64::sqrt as fn(f64) -> f64), ("ln", f64::ln), ("exp", f64::exp), ("log10", f64::log10)] {
        connection.create_scalar_function(name, 1, flags, move |context| Ok(context.get::<Option<f64>>(0)?.and_then(|x| finite(function(x)))))?;
    }
    connection.create_scalar_function("power", 2, flags, move |context| {
        Ok(match (context.get::<Option<f64>>(0)?, context.get::<Option<f64>>(1)?) {
            (Some(base), Some(exponent)) => finite(base.powf(exponent)),
            _ => None,
        })
    })
}

fn query_failed(error: rusqlite::Error, deadline: Instant) -> OperationError {
    if Instant::now() > deadline {
        OperationError::invalid_input(format!("the query took longer than {} s and was stopped: narrow it down", QUERY_TIME_LIMIT.as_secs()))
    } else {
        OperationError::invalid_input(format!("the query failed: {error}"))
    }
}

/// `sql` without its leading comments and white space.
fn without_comments(sql: &str) -> &str {
    let mut rest = sql.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, next)| next).trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, next)| next).trim_start();
        } else {
            return rest;
        }
    }
}

// --- query_results ---

pub struct QueryResults;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryResultsInput {
    /// One SQLite SELECT statement on the results store's tables.
    pub sql: String,
}

#[derive(Serialize, JsonSchema)]
pub struct QueryResultsOutput {
    pub columns: Vec<String>,
    /// Each row's values, in the order of `columns`.
    pub rows: Vec<Vec<Value>>,
    /// More rows matched than the cap of 1,000: narrow the query or aggregate.
    pub truncated: bool,
}

impl Operation for QueryResults {
    const NAME: &'static str = "query_results";
    const DESCRIPTION: &'static str = "Runs one read-only SQL query (SQLite) on the results store, every run's settings and results, for anything run_results and compare_runs don't answer. At most 1,000 rows and 5 seconds. Tables: runs (id such as 'run-3', model_path, model_text, seed, length_s, observations, scenario, agent and more), observations, statistics (one row per figure: run, observation, object, class, built_in_class, statistic such as working_share or throughput_per_hour, value), expectation_values, violations, findings, histograms and failure_profiles. Every table, column and statistic with its meaning and unit is in the models folder's .crabsim/results-tables.md; SELECT sql FROM sqlite_master gives the columns alone. Shares are 0 to 1 and times in seconds; sqrt, power, ln, exp and log10 are there besides SQLite's own functions. Example: SELECT object, AVG(value) FROM statistics WHERE run = 'run-3' AND statistic = 'blocked_share' GROUP BY object";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = QueryResultsInput;
    type Output = QueryResultsOutput;

    fn run(catalogue: &Catalogue, input: QueryResultsInput) -> Result<QueryResultsOutput, OperationError> {
        catalogue.store()?.query(&input.sql).map_err(|mut error| {
            // A query that can't run is most often a column guessed wrong.
            if error.kind == crate::error::ErrorKind::InvalidInput
                && let Ok(tables) = write_results_tables(catalogue.folder())
            {
                error.message = format!("{} Every table and column, with its meaning, is in {}.", error.message, tables.display());
            }
            error
        })
    }
}
