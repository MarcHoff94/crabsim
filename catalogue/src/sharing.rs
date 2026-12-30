//! Handing a crabsim file on, and its size (ADR 0049, spec issue 478 F5). `save_copy` writes the
//! whole file under another name, `share_copy` one for someone else: without the undo history, with
//! the runs the user picked, at first the latest check of each scenario. `get_size` says what takes
//! the room in it, which runs could go along or go, and whose code a receiver can read.
//! `make_smaller` deletes what the user picked and gives the room back to the disk.
//!
//! Every copy goes through SQLite, never by copying a file that is in use, into a file beside its
//! place that is moved there once it is whole ([`NewFile`]). All are the user's: they write anywhere
//! on the computer, or delete the user's runs.

use crate::contents::{contents_of, within, Contents};
use crate::crabsim_file::{copy_rows, fill_new, is_crabsim_file, keep_content, plain, range, release, why, CrabsimFile, FILE_EXTENSION};
use crate::error::{ErrorKind, OperationError};
use crate::folder::CRABSIM_FOLDER;
use crate::jobs::{run_number, RunState};
use crate::store::OF_A_RUN;
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation};
use crabsim_model::layout::DRAWINGS_FOLDER;
use crabsim_model::{LibraryPlaces, CODE_FOLDER, LAYOUTS_FOLDER, LIBRARIES_FOLDER, LIBRARY_FILE};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<SaveCopy>(), entry::<ShareCopy>(), entry::<GetSize>(), entry::<MakeSmaller>()]
}

/// Where a crabsim file keeps what was last read of the CSV files beside it.
const CSV_KEPT: &str = ".crabsim/csv";

// ---------- A new file ----------

/// A crabsim file being made, beside its place until it is whole, and gone if it never is.
pub(crate) struct NewFile {
    partial: PathBuf,
    target: PathBuf,
}

impl NewFile {
    /// One to be at `target`, refused if anything is there or it isn't named as a crabsim file.
    pub(crate) fn at(target: &Path) -> Result<NewFile, OperationError> {
        let shown = plain(target);
        if !is_crabsim_file(target) || target.file_stem().is_none() {
            return Err(OperationError::invalid_input(format!("{shown} isn't a name for a crabsim file: end it in .{FILE_EXTENSION}")));
        }
        if std::fs::symlink_metadata(target).is_ok() {
            return Err(OperationError::new(ErrorKind::AlreadyExists, format!("{shown} already exists: choose another name")));
        }
        if let Some(parent) = target.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|error| OperationError::run_error(format!("{shown} can't be made: {error}")))?;
        }
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let partial = target.with_file_name(format!("{name}.{}.partial", std::process::id()));
        let _ = std::fs::remove_file(&partial);
        Ok(NewFile { partial, target: target.to_path_buf() })
    }

    fn failed(&self, why: impl std::fmt::Display) -> OperationError {
        OperationError::run_error(format!("{} can't be made: {why}", plain(&self.target)))
    }

    /// Makes the tables and has `fill` put into them what the file begins with.
    pub(crate) fn fill(&self, fill: impl FnOnce(&Connection) -> Result<(), OperationError>) -> Result<(), OperationError> {
        std::fs::File::create_new(&self.partial).map_err(|error| self.failed(error))?;
        let mut refused = None;
        let filled = fill_new(&self.partial, |into| {
            fill(into).map_err(|error| {
                refused = Some(error);
                rusqlite::Error::InvalidQuery
            })
        });
        match (refused, filled) {
            (Some(error), _) => Err(error),
            (None, filled) => filled.map_err(|error| self.failed(why(&error))),
        }
    }

    /// Copies all of the file open as `from`.
    fn copy_all(&self, from: &Connection) -> Result<(), OperationError> {
        from.execute("VACUUM INTO ?1", [self.partial.to_string_lossy()]).map(drop).map_err(|error| self.failed(why(&error)))
    }

    /// Finishes it with `more` files it needs, whichever way it was filled, and moves it to its place.
    /// What waited to be saved in the file it is of is saved in it.
    /// Gives its size in bytes.
    pub(crate) fn finish(self, more: &Contents) -> Result<u64, OperationError> {
        let finished = (|| {
            let connection = Connection::open_with_flags(&self.partial, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
            connection.execute_batch("BEGIN IMMEDIATE")?;
            for (path, bytes) in more {
                add_file(&connection, path, bytes, None)?;
            }
            crate::unsaved::settle(&connection)?;
            connection.execute_batch("COMMIT")
        })();
        finished.map_err(|error: rusqlite::Error| self.failed(why(&error)))?;
        let size = std::fs::metadata(&self.partial).map_err(|error| self.failed(error))?.len();
        // Another program may have made it meanwhile.
        if std::fs::symlink_metadata(&self.target).is_ok() {
            return Err(OperationError::new(ErrorKind::AlreadyExists, format!("{} already exists: choose another name", plain(&self.target))));
        }
        std::fs::rename(&self.partial, &self.target).map_err(|error| self.failed(error))?;
        Ok(size)
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.partial);
        let _ = std::fs::remove_file(format!("{}-journal", self.partial.display()));
    }
}

/// Adds the file called `path`, unless it is there, `changed` at that time in ns or as the newest.
pub(crate) fn add_file(connection: &Connection, path: &str, bytes: &[u8], changed: Option<i64>) -> rusqlite::Result<()> {
    let content = keep_content(connection, bytes)?;
    connection
        .prepare("INSERT INTO files (path, content, changed) VALUES (?1, ?2, COALESCE(?3, (SELECT MAX(changed) + 1 FROM files), 1)) ON CONFLICT (path) DO NOTHING")?
        .execute((path, content, changed))
        .map(drop)
}

/// The library versions `models`, each a path and its text, use that the project at `places` has no
/// copy of, only crabsim's home, with those they build on.
pub(crate) fn missing_libraries(places: &LibraryPlaces, models: impl IntoIterator<Item = (String, String)>) -> Result<Contents, OperationError> {
    let mut missing = Contents::new();
    let used: BTreeSet<(String, u32)> = models.into_iter().flat_map(|(path, text)| crate::libraries::versions_used(places, &path, &text)).collect();
    for (name, version) in with_what_they_build_on(places, used) {
        let copy = crate::libraries::copy_of(&name, version);
        if let Some(found) = places.find(&name, version).filter(|found| *found != places.project.folder(&copy)) {
            let contents = contents_of(&found).map_err(|error| OperationError::run_error(format!("library `{name}` version {version} can't be read: {error}")))?;
            missing.extend(within(&copy, contents));
        }
    }
    Ok(missing)
}

/// `versions` with every version they build on, as far as `places` has them.
pub(crate) fn with_what_they_build_on(places: &LibraryPlaces, versions: BTreeSet<(String, u32)>) -> BTreeSet<(String, u32)> {
    let mut waiting: Vec<(String, u32)> = versions.into_iter().collect();
    let mut all = BTreeSet::new();
    while let Some((name, version)) = waiting.pop() {
        if !all.insert((name.clone(), version)) {
            continue;
        }
        let library = places.find(&name, version).and_then(|folder| folder.read_text(LIBRARY_FILE).ok()).and_then(|text| crabsim_model::load_library(&text).ok());
        waiting.extend(library.into_iter().flat_map(|library| library.libraries));
    }
    all
}

/// Copies the results of the runs numbered `runs`, with what their code read, from the store open as
/// `from`, whose tables may have their columns in another order, and lets the next run's number and
/// the next change's come after all there ever were.
pub(crate) fn copy_runs(from: &Connection, into: &Connection, runs: &[i64]) -> rusqlite::Result<()> {
    // One statement at a time takes so many runs, however many there are.
    for runs in runs.chunks(500) {
        let numbers = runs.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let ids = runs.iter().map(|number| format!("'run-{number}'")).collect::<Vec<_>>().join(",");
        copy_table(from, into, "runs", &format!("number IN ({numbers})"))?;
        for table in OF_A_RUN {
            copy_table(from, into, table, &format!("run IN ({ids})"))?;
        }
        let read = format!("SELECT hash, content FROM file_contents WHERE hash IN (SELECT hash FROM files_read WHERE run IN ({ids}))");
        copy_rows(from, &read, into, "INSERT OR IGNORE INTO file_contents (hash, content) VALUES (?1, ?2)")?;
    }
    // Who ran them has ended, or isn't on the receiver's computer.
    into.execute("UPDATE runs SET process = NULL", [])?;
    copy_sequence(from, into, "runs")
}

/// Has the next row of `table` numbered after every one `from` ever had: a run's name and a change's
/// number are never given twice.
pub(crate) fn copy_sequence(from: &Connection, into: &Connection, table: &str) -> rusqlite::Result<()> {
    let last: Option<i64> = from.query_row("SELECT seq FROM sqlite_sequence WHERE name = ?1", [table], |row| row.get(0)).optional()?;
    into.execute("DELETE FROM sqlite_sequence WHERE name = ?1", [table])?;
    into.execute("INSERT INTO sqlite_sequence (name, seq) VALUES (?1, ?2)", (table, last.unwrap_or(0))).map(drop)
}

/// Copies the rows of `table` that `condition` holds for, column by column by their names.
pub(crate) fn copy_table(from: &Connection, into: &Connection, table: &str, condition: &str) -> rusqlite::Result<()> {
    // Those that are worked out aren't listed.
    let columns: Vec<String> = into.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
    let (names, places) = (columns.join(", "), vec!["?"; columns.len()].join(", "));
    copy_rows(from, &format!("SELECT {names} FROM {table} WHERE {condition}"), into, &format!("INSERT INTO {table} ({names}) VALUES ({places})"))
}

/// The crabsim file the project is in, for `what`, which only one has.
fn in_file<'a>(catalogue: &'a Catalogue, what: &str) -> Result<&'a Arc<CrabsimFile>, OperationError> {
    catalogue.folder().file().ok_or_else(|| OperationError::invalid_input(format!("{what} is for a crabsim file, and this is a models folder: make a crabsim file of it first, as `crabsim new <file> --from <folder>` does")))
}

/// A connection that sees the file as it is now, however long it reads.
fn as_it_is_now(file: &CrabsimFile) -> rusqlite::Result<Connection> {
    let connection = file.database().connect()?;
    connection.execute_batch("BEGIN")?;
    Ok(connection)
}

/// Where the user wants `to`: beside the crabsim file, unless it says all of the way.
fn wanted(catalogue: &Catalogue, to: &str) -> PathBuf {
    catalogue.folder().root().join(to)
}

/// Every model of the project, by its path, with its text.
fn models(catalogue: &Catalogue) -> Result<Vec<(String, String)>, OperationError> {
    let paths = crate::model_files::model_paths(catalogue, "")?;
    Ok(paths.into_iter().filter_map(|path| Some((path.clone(), catalogue.folder().tree().read_text(&path).ok()?))).collect())
}

// --- save_copy ---

pub struct SaveCopy;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveCopyInput {
    /// Where the copy goes, such as `Seat line 2.crabsim` beside the file, or a whole path. Refused
    /// if anything is there.
    pub to: String,
}

#[derive(Serialize, JsonSchema)]
pub struct SaveCopyOutput {
    /// The copy, whole.
    pub file: String,
    pub bytes: u64,
}

impl Operation for SaveCopy {
    const NAME: &'static str = "save_copy";
    const DESCRIPTION: &'static str = "Writes a copy of the whole crabsim file, with its results and undo history, under another name. The copy isn't opened. Also for a file that is only looked at, to work on.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = SaveCopyInput;
    type Output = SaveCopyOutput;

    fn run(catalogue: &Catalogue, input: SaveCopyInput) -> Result<SaveCopyOutput, OperationError> {
        let file = in_file(catalogue, "saving a copy")?;
        let new = NewFile::at(&wanted(catalogue, &input.to))?;
        let missing = missing_libraries(&crate::libraries::places(catalogue), models(catalogue)?)?;
        new.copy_all(&file.database().connect()?)?;
        let to = new.target.clone();
        Ok(SaveCopyOutput { bytes: new.finish(&missing)?, file: plain(&to) })
    }
}

// --- share_copy ---

pub struct ShareCopy;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareCopyInput {
    /// Where the copy goes, such as `For Anna.crabsim` beside the file, or a whole path. Refused if
    /// anything is there.
    pub to: String,
    /// The runs whose results go along, such as `run-3`; none for an empty list. Left out, the
    /// latest check of each scenario.
    pub runs: Option<Vec<String>>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShareCopyOutput {
    /// The copy, whole.
    pub file: String,
    pub bytes: u64,
    /// The runs whose results went along.
    pub runs: Vec<String>,
    /// The code whose sources the receiver can read, each by its folder.
    pub readable_code: Vec<String>,
}

impl Operation for ShareCopy {
    const NAME: &'static str = "share_copy";
    const DESCRIPTION: &'static str = "Writes a copy of the crabsim file for someone else: its models, code, libraries, layouts and what was last read of its CSV files, without the undo history, with the results of the runs named. The receiver can read the code.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = ShareCopyInput;
    type Output = ShareCopyOutput;

    fn run(catalogue: &Catalogue, input: ShareCopyInput) -> Result<ShareCopyOutput, OperationError> {
        let file = in_file(catalogue, "sharing a copy")?;
        let new = NewFile::at(&wanted(catalogue, &input.to))?;
        let missing = missing_libraries(&crate::libraries::places(catalogue), models(catalogue)?)?;
        // So runs whose crabsim ended count as ended.
        drop(catalogue.swept_store()?);
        let from = as_it_is_now(file)?;
        let runs = match input.runs {
            Some(runs) => ended(&from, &runs)?,
            None => latest_checks(catalogue, &from)?.into_iter().collect(),
        };
        new.fill(|into| Ok(copy_to_share(&from, into, &runs)?))?;
        let readable_code = readable_code(&from)?;
        let to = new.target.clone();
        Ok(ShareCopyOutput { bytes: new.finish(&missing)?, file: plain(&to), runs: runs.iter().map(|run| format!("run-{run}")).collect(), readable_code })
    }
}

/// Copies a file without its undo history and with the results of `runs` alone.
fn copy_to_share(from: &Connection, into: &Connection, runs: &[i64]) -> rusqlite::Result<()> {
    crate::safety_copies::copy(from, into)?;
    let (first, end) = range(CSV_KEPT);
    let csv = format!("FROM files WHERE path >= '{first}' AND path < '{end}'");
    copy_rows(from, &format!("SELECT path, content, changed {csv}"), into, "INSERT INTO files (path, content, changed) VALUES (?1, ?2, ?3)")?;
    copy_rows(from, &format!("SELECT id, hash, size, packed FROM contents WHERE id IN (SELECT content {csv})"), into, "INSERT OR IGNORE INTO contents (id, hash, size, packed) VALUES (?1, ?2, ?3, ?4)")?;
    copy_runs(from, into, runs)?;
    // The files code wrote for each observation lie on this computer, in a folder that names its user.
    into.execute(&format!("UPDATE files_written SET path = '{CRABSIM_FOLDER}/files/' || run || '/' || observation || '/' || file WHERE path != file"), [])?;
    // A check knows the newest change it checked by its number.
    copy_sequence(from, into, "entries")?;
    copy_sequence(from, into, "versions")
}

/// The numbers of `runs`, each once, all of which are there and have ended.
fn ended(connection: &Connection, runs: &[String]) -> Result<Vec<i64>, OperationError> {
    let mut numbers = BTreeSet::new();
    for run in runs {
        let number = run_number(run)?;
        let state: Option<String> = connection.query_row("SELECT state FROM runs WHERE number = ?1", [number], |row| row.get(0)).optional()?;
        match state.as_deref() {
            None => return Err(OperationError::not_found(format!("there is no run `{run}` in the results store"))),
            Some("queued" | "running") => return Err(OperationError::invalid_input(format!("`{run}` is still running: wait for it or cancel it first"))),
            Some(_) => numbers.insert(number),
        };
    }
    Ok(numbers.into_iter().collect())
}

/// The latest finished check of each scenario of the models that are there.
fn latest_checks(catalogue: &Catalogue, connection: &Connection) -> rusqlite::Result<BTreeSet<i64>> {
    let mut statement = connection.prepare("SELECT model_path, max(number) FROM runs WHERE check_number IS NOT NULL AND scenario IS NOT NULL AND state IN ('done', 'failed') GROUP BY model_path, scenario")?;
    let checks = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(checks.into_iter().filter(|(model, _)| catalogue.folder().tree().has_file(model)).map(|(_, number)| number).collect())
}

/// The folders holding sources of code, of the models' own and of libraries.
fn readable_code(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut found = BTreeSet::new();
    for folder in [CODE_FOLDER, LIBRARIES_FOLDER] {
        let (first, end) = range(folder);
        let mut statement = connection.prepare("SELECT path FROM files WHERE path >= ?1 AND path < ?2")?;
        let mut rows = statement.query([&first, &end])?;
        while let Some(row) = rows.next()? {
            let path = row.get_ref(0)?.as_str()?;
            if let Some((module, _)) = path.split_once("/src/").filter(|_| path.ends_with(".rs")) {
                found.insert(module.to_string());
            }
        }
    }
    Ok(found.into_iter().collect())
}

// --- get_size ---

pub struct GetSize;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetSizeInput {}

/// How much of a crabsim file each part takes, in bytes. They add up to all of it.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Parts {
    /// Models, their code, libraries, layouts, macros and texts for agents.
    pub models: u64,
    /// The CAD drawings of the layouts.
    pub drawings: u64,
    /// What was last read of the CSV files beside the file.
    pub csv: u64,
    /// The runs, with what their code read.
    pub results: u64,
    /// The undo history, with what was last saved while changes wait.
    pub history: u64,
    /// Nothing any more: `make_smaller` gives it back to the disk.
    pub free: u64,
}

/// A run, for picking those that go along with a copy or are deleted.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RunSize {
    /// Such as `run-3`.
    pub run: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    /// The experiment it was a variant's run in, and the variant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experiment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// UTC.
    pub started: String,
    pub state: String,
    /// About how much of the file it takes.
    pub bytes: u64,
    /// The latest finished check of its scenario, which `share_copy` takes along unless told otherwise.
    pub latest_check: bool,
    /// Ended, not named by anyone and no latest check: what "Make smaller" offers to delete first.
    pub old: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct GetSizeOutput {
    /// All of the file.
    pub bytes: u64,
    pub parts: Parts,
    /// Newest first.
    pub runs: Vec<RunSize>,
    /// The code whose sources whoever gets a copy can read, each by its folder.
    pub readable_code: Vec<String>,
}

impl Operation for GetSize {
    const NAME: &'static str = "get_size";
    const DESCRIPTION: &'static str = "How large the crabsim file is, by part (models, drawings, CSV contents, results, history), each run with its size and whether it is an old one, and the code a receiver of a copy can read. For share_copy and make_smaller. It reads the whole file.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: Audience = Audience::User;
    type Input = GetSizeInput;
    type Output = GetSizeOutput;

    fn run(catalogue: &Catalogue, _: GetSizeInput) -> Result<GetSizeOutput, OperationError> {
        let file = in_file(catalogue, "the size by part")?;
        drop(catalogue.swept_store()?);
        let connection = as_it_is_now(file)?;
        let sizes = Sizes::of(&connection)?;
        let runs = sizes.runs(&connection, &latest_checks(catalogue, &connection)?)?;
        Ok(GetSizeOutput { bytes: sizes.total, parts: sizes.parts(&connection)?, runs, readable_code: readable_code(&connection)? })
    }
}

/// The bytes in a file, all of it.
fn total(connection: &Connection) -> rusqlite::Result<u64> {
    let pages: i64 = connection.pragma_query_value(None, "page_count", |row| row.get(0))?;
    let page: i64 = connection.pragma_query_value(None, "page_size", |row| row.get(0))?;
    Ok((pages * page) as u64)
}

/// What the pages of a file are used for.
struct Sizes {
    total: u64,
    /// The bytes of each table, with its indexes.
    tables: HashMap<String, u64>,
}

impl Sizes {
    fn of(connection: &Connection) -> rusqlite::Result<Sizes> {
        let mut statement = connection.prepare("SELECT COALESCE(s.tbl_name, d.name), d.pgsize FROM dbstat d LEFT JOIN sqlite_schema s ON s.name = d.name WHERE d.aggregate = TRUE")?;
        let mut tables = HashMap::new();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            *tables.entry(row.get::<_, String>(0)?).or_insert(0) += row.get::<_, i64>(1)? as u64;
        }
        Ok(Sizes { total: total(connection)?, tables })
    }

    fn table(&self, name: &str) -> u64 {
        self.tables.get(name).copied().unwrap_or(0)
    }

    fn parts(&self, connection: &Connection) -> rusqlite::Result<Parts> {
        // A content belongs to the first of these a file of it is in, or to the history alone.
        let within = |folder: &str| {
            let (first, end) = range(folder);
            format!("f.path >= '{first}' AND f.path < '{end}'")
        };
        let (drawings, csv, own) = (within(&format!("{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}")), within(CSV_KEPT), within(CRABSIM_FOLDER));
        let sql = format!(
            "SELECT part, SUM(size) FROM (SELECT LENGTH(c.packed) AS size, COALESCE((SELECT MIN(CASE WHEN {drawings} THEN 1 WHEN {csv} THEN 2 WHEN {own} THEN 3 ELSE 0 END) FROM files f WHERE f.content = c.id), 3) AS part FROM contents c) GROUP BY part"
        );
        let mut held = [0u64; 4];
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            held[row.get::<_, i64>(0)? as usize] = row.get::<_, i64>(1)? as u64;
        }
        let [_, drawings, csv, versions] = held;
        let free: i64 = connection.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
        let page: i64 = connection.pragma_query_value(None, "page_size", |row| row.get(0))?;
        let free = (free * page) as u64;
        let results = OF_A_RUN.iter().chain(&["runs", "file_contents"]).map(|table| self.table(table)).sum();
        let history = versions + ["versions", "entries", "saved_files", "saved_versions", "saved_entries", "saved_runs"].map(|table| self.table(table)).iter().sum::<u64>();
        // What holds it all together counts to the models.
        let models = self.total.saturating_sub(drawings + csv + results + history + free);
        Ok(Parts { models, drawings, csv, results, history, free })
    }

    /// Every run, with its part of each table by how many of its rows are its own.
    fn runs(&self, connection: &Connection, latest: &BTreeSet<i64>) -> rusqlite::Result<Vec<RunSize>> {
        let mut bytes: HashMap<String, f64> = HashMap::new();
        for table in OF_A_RUN {
            let counted: Vec<(String, i64)> = connection.prepare(&format!("SELECT run, COUNT(*) FROM {table} GROUP BY run"))?.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            let all: i64 = counted.iter().map(|(_, rows)| rows).sum();
            for (run, rows) in counted {
                *bytes.entry(run).or_default() += self.table(table) as f64 * rows as f64 / all as f64;
            }
        }
        // What several runs read is kept once.
        let read = "SELECT r.run, SUM(LENGTH(c.content) * 1.0 / (SELECT COUNT(*) FROM files_read o WHERE o.hash = c.hash)) FROM files_read r JOIN file_contents c ON c.hash = r.hash GROUP BY r.run";
        for read in connection.prepare(read)?.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?)))? {
            let (run, size) = read?;
            *bytes.entry(run).or_default() += size;
        }
        let mut statement = connection.prepare("SELECT number, model_path, label, scenario, experiment, variant, started, state, OCTET_LENGTH(model_text), check_number IS NOT NULL FROM runs ORDER BY number DESC")?;
        let runs = statement.query_map([], |row| {
            let (number, state): (i64, String) = (row.get(0)?, row.get(7)?);
            let (run, label) = (format!("run-{number}"), row.get::<_, Option<String>>(2)?);
            let (latest_check, going) = (latest.contains(&number), state == RunState::Queued.name() || state == RunState::Running.name());
            Ok(RunSize {
                bytes: bytes.get(&run).copied().unwrap_or(0.0) as u64 + row.get::<_, i64>(8)? as u64,
                // crabsim labels the checks itself.
                old: !going && !latest_check && (label.is_none() || row.get(9)?),
                run,
                model: row.get(1)?,
                label,
                scenario: row.get(3)?,
                experiment: row.get(4)?,
                variant: row.get(5)?,
                started: row.get(6)?,
                state,
                latest_check,
            })
        })?;
        runs.collect()
    }
}

// --- make_smaller ---

pub struct MakeSmaller;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeSmallerInput {
    /// The runs to delete with their results, such as `run-3`. None if left out.
    #[serde(default)]
    pub runs: Vec<String>,
    /// Deletes the undo history of every model too: nothing done so far can be undone any more.
    #[serde(default)]
    pub history: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct MakeSmallerOutput {
    /// How large the file was, and is.
    pub bytes_before: u64,
    pub bytes: u64,
    /// The runs deleted.
    pub forgotten: Vec<String>,
}

impl Operation for MakeSmaller {
    const NAME: &'static str = "make_smaller";
    const DESCRIPTION: &'static str = "Deletes the runs named and, if asked, the undo history, for good, then gives the room nothing uses any more back to the disk. Without either it only does the last. Refused while a run is going or changes wait to be saved.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    const CHANGES_MODELS: bool = true;
    type Input = MakeSmallerInput;
    type Output = MakeSmallerOutput;

    fn run(catalogue: &Catalogue, input: MakeSmallerInput) -> Result<MakeSmallerOutput, OperationError> {
        let file = in_file(catalogue, "making it smaller")?;
        // Nobody changes a model or its history meanwhile.
        let _held = crate::editing::CrabsimStep::open(catalogue)?;
        // Compacting writes the file anew, which a run would wait too long for.
        let going: Option<String> = catalogue.swept_store()?.connection().query_row("SELECT id FROM runs WHERE state IN ('queued', 'running') ORDER BY number LIMIT 1", [], |row| row.get(0)).optional()?;
        if let Some(run) = going {
            return Err(OperationError::invalid_input(format!("`{run}` is still running: wait for it or cancel it first. Nothing was deleted")));
        }
        let (bytes_before, forgotten) = file.with(|connection| Ok::<_, OperationError>((total(connection)?, ended(connection, &input.runs)?)))?;
        if !forgotten.is_empty() || input.history {
            file.change(|connection| {
                if let Some(waiting) = crate::unsaved::unsaved(connection)? {
                    return Err(OperationError::invalid_input(format!("{} wait to be saved, and what this deletes is gone for good: save them or throw them away first. Nothing was deleted", waiting.count())));
                }
                for number in &forgotten {
                    crate::results::forget_figures(connection, &format!("run-{number}"))?;
                    connection.execute("DELETE FROM runs WHERE number = ?1", [number])?;
                }
                if input.history {
                    forget_history(connection)?;
                }
                // It is saved at once, so nothing of it is kept for throwing it away.
                crate::unsaved::settle(connection)?;
                Ok(())
            })?;
        }
        let forgotten: Vec<String> = forgotten.into_iter().map(|run| format!("run-{run}")).collect();
        for run in &forgotten {
            crate::run_files::remove_folder(catalogue.folder(), run);
        }
        file.compact().map_err(|error| {
            let deleted = if forgotten.is_empty() && !input.history { "" } else { "What was to be deleted is, but " };
            OperationError::run_error(format!("{deleted}the file can't be made smaller: {}", why(&error)))
        })?;
        Ok(MakeSmallerOutput { bytes_before, bytes: file.with(total)?, forgotten })
    }
}

/// Deletes every change kept for undo, with the library drafts kept for it.
fn forget_history(connection: &Connection) -> rusqlite::Result<()> {
    let (first, end) = range(&format!("{CRABSIM_FOLDER}/{}", crate::library_drafts::DISCARDED_FOLDER));
    let discarded = "FROM files WHERE path >= ?1 AND path < ?2";
    let mut contents: Vec<i64> = connection.prepare("SELECT DISTINCT content FROM versions")?.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
    contents.extend(connection.prepare(&format!("SELECT content {discarded}"))?.query_map([&first, &end], |row| row.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?);
    connection.execute(&format!("DELETE {discarded}"), [&first, &end])?;
    connection.execute_batch("DELETE FROM entries; DELETE FROM versions;")?;
    release(connection, contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a copy to share takes of each table. Whoever adds a table says here what goes along, and
    /// `copy_to_share`, `Sizes` and opening a folder see to it.
    const SHARED: [(&str, &str); 26] = [
        ("about", "made anew"),
        ("contents", "of the files that go along"),
        ("entries", "none: the history"),
        ("expectation_values", "of the runs"),
        ("failure_profiles", "of the runs"),
        ("file_contents", "what the runs read"),
        ("files", "all but crabsim's own, with the CSV files last read"),
        ("files_read", "of the runs"),
        ("files_written", "of the runs, without where they lie on this computer"),
        ("findings", "of the runs"),
        ("histograms", "of the runs"),
        ("code_modules", "of the runs"),
        ("log_lines", "of the runs"),
        ("observations", "of the runs"),
        ("performance", "of the runs"),
        ("run_libraries", "of the runs"),
        ("runs", "the runs"),
        ("saved_entries", "none: what waits to be saved is"),
        ("saved_files", "none: what waits to be saved is"),
        ("saved_runs", "none: what waits to be saved is"),
        ("saved_versions", "none: what waits to be saved is"),
        ("sqlite_sequence", "all, so no number is given twice"),
        ("statistics", "of the runs"),
        ("unsaved", "none: what waits to be saved is"),
        ("versions", "none: the history"),
        ("violations", "of the runs"),
    ];

    #[test]
    fn a_shared_copy_knows_what_to_do_with_every_table() {
        for (kind, name, _, _) in crate::crabsim_file::own_schema().unwrap() {
            if kind != "table" {
                continue;
            }
            let (_, shared) = SHARED.iter().find(|(table, _)| *table == name).unwrap_or_else(|| panic!("nobody said what a shared copy takes of `{name}`"));
            assert_eq!(OF_A_RUN.contains(&name.as_str()), shared.starts_with("of the runs"), "{name}");
        }
    }
}
