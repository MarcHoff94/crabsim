//! Saving at once or not (ADR 0049, spec issue 478 F6). crabsim keeps every change and run in the
//! crabsim file at once, whatever the user chose. With "Save automatically" off, what came since the
//! user's last save is marked as unsaved in the file itself, so the window, agents and the CLI see
//! the same and a crash loses nothing: `save_project` takes the mark away, and `discard_unsaved`
//! goes back to it, however many changes ago it was.
//!
//! The mark is what the last save was: the first unsaved change copies the rows of the tree, and
//! the first change to a file's history that file's rows there. Their contents are kept once and
//! stay while a mark names them. Runs came after it
//! by their number. A run of before that is forgotten or relabelled since keeps its row, and its
//! figures lie where they were until the save.
//!
//! Only the user saves and throws away. Changes wait only while a window has the file open to ask:
//! without one, an agent's and the CLI's are saved at once, unless some waited already, as after a
//! crash. Then they wait with those until the user is asked.

use crate::crabsim_file::CrabsimFile;
use crate::error::{ErrorKind, OperationError};
use crate::{entry, run_files, Audience, Catalogue, Effect, Entry, Operation};
use rusqlite::{Connection, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetSaving>(), entry::<SetSaving>(), entry::<SaveProject>(), entry::<DiscardUnsaved>()]
}

/// The mark, there while anything is unsaved, and what the last save held.
const TABLES: &str = concat!(
    "
CREATE TABLE unsaved (one INTEGER PRIMARY KEY CHECK (one = 1), since INTEGER NOT NULL, last_run INTEGER NOT NULL, last_content INTEGER NOT NULL, changes INTEGER NOT NULL, grp INTEGER);
CREATE TABLE saved_files (path TEXT NOT NULL, content INTEGER NOT NULL, changed INTEGER NOT NULL);
CREATE INDEX saved_files_by_content ON saved_files (content);
CREATE TABLE saved_histories (path TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE saved_versions (id INTEGER PRIMARY KEY, path TEXT NOT NULL, hash TEXT NOT NULL, content INTEGER NOT NULL);
CREATE INDEX saved_versions_by_content ON saved_versions (content);
CREATE TABLE saved_entries (id INTEGER PRIMARY KEY, ",
    crate::history::entry_columns!(),
    ");
CREATE TABLE saved_runs (number INTEGER PRIMARY KEY, ",
    crate::store::run_columns!(),
    ");
"
);

pub(crate) fn make_tables(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(TABLES)
}

// ---------- The setting ----------

/// In crabsim's home, for every crabsim file: there, saving waits for the user.
const BY_HAND_FILE: &str = "save-by-hand";

/// Whether crabsim saves at once.
fn automatic(home: &Path) -> bool {
    !home.join(BY_HAND_FILE).exists()
}

/// What decides whether a change to a crabsim file waits for the user to save it.
#[derive(Debug, Clone)]
pub(crate) struct When {
    pub home: PathBuf,
    /// The file's work folder.
    pub work: PathBuf,
}

impl When {
    fn waits(&self) -> bool {
        !automatic(&self.home) && crate::window_holds(&self.work)
    }
}

// ---------- The mark ----------

/// What came since the user's last save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Unsaved {
    /// When the first of it came, in UTC.
    pub since: String,
    /// How many changes, a step of undo each, with every run forgotten or relabelled.
    pub changes: u32,
    pub runs: u32,
}

impl Unsaved {
    /// Such as `3 changes and 1 run`.
    pub fn count(&self) -> String {
        let of = |count: u32, what: &str| (count > 0).then(|| format!("{count} {what}{}", if count == 1 { "" } else { "s" }));
        [of(self.changes, "change"), of(self.runs, "run")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
    }
}

/// The number of the last run the last save held, if there is a mark.
fn last_run(connection: &Connection) -> rusqlite::Result<Option<i64>> {
    connection.prepare("SELECT last_run FROM unsaved")?.query_row([], |row| row.get(0)).optional()
}

/// Whether there is a mark. The files, versions and entries as last saved are then those of
/// `saved_files`, `saved_versions` and `saved_entries`.
pub(crate) fn is_marked(connection: &Connection) -> rusqlite::Result<bool> {
    connection.prepare("SELECT 1 FROM unsaved")?.exists([])
}

/// What is unsaved in `connection`'s file. None too where all of it was undone.
pub(crate) fn unsaved(connection: &Connection) -> rusqlite::Result<Option<Unsaved>> {
    let mark = connection.prepare("SELECT since, last_run, changes FROM unsaved")?.query_row([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))).optional()?;
    let Some((since, last_run, changes)) = mark else { return Ok(None) };
    let runs: i64 = connection.query_row("SELECT count(*) FROM runs WHERE number > ?1", [last_run], |row| row.get(0))?;
    let of_before: i64 = connection.query_row("SELECT count(*) FROM saved_runs s LEFT JOIN runs r ON r.number = s.number WHERE r.number IS NULL OR r.label IS NOT s.label", [], |row| row.get(0))?;
    let number = |count: i64| u32::try_from(count.max(0)).unwrap_or(u32::MAX);
    let unsaved = Unsaved { since: crate::editing::iso(u64::try_from(since).unwrap_or(0)), changes: number(changes.max(0).saturating_add(of_before)), runs: number(runs) };
    Ok((unsaved.changes > 0 || unsaved.runs > 0).then_some(unsaved))
}

/// Before every change to the file and every run, in its transaction: marks what is saved, if this
/// change is the first that waits. A mark that nothing waits behind any more goes.
pub(crate) fn before_change(connection: &Connection, when: Option<&When>) -> rusqlite::Result<()> {
    let marked = is_marked(connection)?;
    if marked && unsaved(connection)?.is_some() {
        return Ok(());
    }
    if marked {
        take_mark_away(connection)?;
    }
    if !when.is_some_and(When::waits) {
        return Ok(());
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64);
    connection.execute(
        "INSERT INTO unsaved (one, since, last_run, last_content, changes) VALUES (1, ?1, COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'runs'), 0), COALESCE((SELECT MAX(id) FROM contents), 0), 0)",
        [now],
    )?;
    connection.execute_batch("INSERT INTO saved_files SELECT path, content, changed FROM files")
}

/// Before the history of the file at `path` changes: keeps it as the last save held it, if this is
/// the first change to it since, so a change costs no more for all the other files' histories.
pub(crate) fn before_history(connection: &Connection, path: &str) -> rusqlite::Result<()> {
    if last_run(connection)?.is_none() || connection.prepare("INSERT OR IGNORE INTO saved_histories (path) VALUES (?1)")?.execute([path])? == 0 {
        return Ok(());
    }
    connection.execute("INSERT INTO saved_versions SELECT id, path, hash, content FROM versions WHERE path = ?1", [path])?;
    connection.execute("INSERT INTO saved_entries SELECT * FROM entries WHERE path = ?1", [path]).map(|_| ())
}

/// Counts `by` changes, those of the history's group `group`: each group counts once, whatever
/// steps it took, until something else is counted.
pub(crate) fn count(connection: &Connection, by: i64, group: Option<i64>) -> rusqlite::Result<()> {
    connection.prepare("UPDATE unsaved SET changes = changes + ?1, grp = ?2 WHERE ?2 IS NULL OR grp IS NOT ?2")?.execute((by, group)).map(|_| ())
}

/// Counts that the step whose first entry is `entry` was undone or redone, `undone` now: one more
/// change if the last save had it otherwise, else one less.
pub(crate) fn count_step(connection: &Connection, entry: i64, undone: bool) -> rusqlite::Result<()> {
    // One the last save hadn't was as good as undone then.
    let then: Option<bool> = connection.prepare("SELECT undone FROM saved_entries WHERE id = ?1")?.query_row([entry], |row| row.get(0)).optional()?;
    count(connection, if undone == then.unwrap_or(true) { -1 } else { 1 }, None)
}

/// Forgets what the last save held, with the contents nothing else names.
fn take_mark_away(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "DELETE FROM contents WHERE id IN (SELECT content FROM saved_files UNION SELECT content FROM saved_versions)
           AND NOT EXISTS (SELECT 1 FROM files WHERE content = contents.id) AND NOT EXISTS (SELECT 1 FROM versions WHERE content = contents.id);
         DELETE FROM saved_files; DELETE FROM saved_histories; DELETE FROM saved_versions; DELETE FROM saved_entries; DELETE FROM saved_runs; DELETE FROM unsaved;",
    )
}

// ---------- Runs of before the last save ----------

/// The columns of a run's row, but its id, which its number gives.
fn run_columns(connection: &Connection) -> rusqlite::Result<String> {
    let mut statement = connection.prepare("SELECT name FROM pragma_table_info('saved_runs')")?;
    let names = statement.query_map([], |row| row.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(names.join(", "))
}

/// Whether the last save held the run numbered `number`, while there is a mark.
fn is_saved(connection: &Connection, number: i64) -> rusqlite::Result<bool> {
    Ok(last_run(connection)?.is_some_and(|last| number <= last))
}

/// Before the run numbered `number` gets another label: keeps the one the last save held.
pub(crate) fn before_label(connection: &Connection, number: i64) -> rusqlite::Result<()> {
    if is_saved(connection, number)? {
        let columns = run_columns(connection)?;
        connection.execute(&format!("INSERT OR IGNORE INTO saved_runs ({columns}) SELECT {columns} FROM runs WHERE number = ?1"), [number])?;
    }
    Ok(())
}

/// Forgets the run numbered `number`. Of one the last save held only its row goes, so the user can
/// still throw that away: its figures go with the next save. Whether all of it is gone.
pub(crate) fn forget_run(connection: &Connection, number: i64) -> rusqlite::Result<bool> {
    let run = format!("run-{number}");
    let saved = is_saved(connection, number)?;
    if saved {
        let columns = run_columns(connection)?;
        // As it is now, since it may have run on since it got another label, but under the label
        // it had.
        connection.execute("UPDATE runs SET label = (SELECT label FROM saved_runs WHERE number = ?1) WHERE number = ?1 AND EXISTS (SELECT 1 FROM saved_runs WHERE number = ?1)", [number])?;
        connection.execute(&format!("INSERT OR REPLACE INTO saved_runs ({columns}) SELECT {columns} FROM runs WHERE number = ?1"), [number])?;
    } else {
        crate::results::forget_figures(connection, &run)?;
    }
    connection.execute("DELETE FROM runs WHERE number = ?1", [number])?;
    Ok(!saved)
}

fn numbers(connection: &Connection, select: &str) -> rusqlite::Result<Vec<i64>> {
    connection.prepare(select)?.query_map([], |row| row.get(0))?.collect()
}

// ---------- Saving and throwing away ----------

fn failed(what: &str) -> impl Fn(rusqlite::Error) -> OperationError + '_ {
    move |error| OperationError::run_error(format!("the crabsim file can't be {what}: {error}"))
}

/// The crabsim file whose changes can wait: none for a models folder, which saves at once, or for a
/// file only looked at, in which nothing is kept.
fn file(catalogue: &Catalogue) -> Option<&CrabsimFile> {
    catalogue.folder().file().map(|file| &**file).filter(|file| file.looking().is_none())
}

fn now_unsaved(catalogue: &Catalogue) -> Result<Option<Unsaved>, OperationError> {
    file(catalogue).map_or(Ok(None), |file| file.with(unsaved).map_err(failed("read")))
}

/// Saves in `connection`'s file what waited, with no word to anyone: the runs forgotten meanwhile
/// lose their figures too, and are given.
pub(crate) fn settle(connection: &Connection) -> rusqlite::Result<Vec<i64>> {
    let gone = numbers(connection, "SELECT number FROM saved_runs WHERE number NOT IN (SELECT number FROM runs)")?;
    for number in &gone {
        crate::results::forget_figures(connection, &format!("run-{number}"))?;
    }
    take_mark_away(connection)?;
    Ok(gone)
}

/// Saves what waited, which is given.
fn save(catalogue: &Catalogue) -> Result<Option<Unsaved>, OperationError> {
    let Some(file) = file(catalogue) else { return Ok(None) };
    let (saved, gone) = file.change(|connection| Ok::<_, OperationError>((unsaved(connection)?, settle(connection)?)))?;
    for number in gone {
        run_files::remove_folder(catalogue.folder(), &format!("run-{number}"));
    }
    Ok(saved)
}

/// Goes back to the last save, giving what is thrown away. Runs of this process still going are
/// cancelled first; refused while another's go.
fn discard(catalogue: &Catalogue) -> Result<Option<Unsaved>, OperationError> {
    let Some(file) = file(catalogue) else { return Ok(None) };
    // No one is in the middle of a change meanwhile.
    let mut editing = catalogue.editing()?;
    let going = |connection: &Connection| numbers(connection, "SELECT number FROM runs WHERE state IN ('queued', 'running') AND number > (SELECT last_run FROM unsaved)");
    drop(catalogue.swept_store()?);
    let mut mine = Vec::new();
    for number in file.with(going).map_err(failed("read"))? {
        let run = format!("run-{number}");
        if catalogue.jobs_status(&run).is_none() {
            return Err(OperationError::invalid_input(format!("`{run}` came since the last save and is still running in another crabsim process: cancel it there first")));
        }
        mine.push(run);
    }
    mine.iter().for_each(|run| catalogue.jobs().stop(run));
    let (discarded, runs) = file.change(|connection| {
        let Some(discarded) = unsaved(connection)? else { return Ok((None, Vec::new())) };
        let lost: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM saved_files WHERE content NOT IN (SELECT id FROM contents)) OR EXISTS (SELECT 1 FROM saved_versions WHERE content NOT IN (SELECT id FROM contents))",
            [],
            |row| row.get(0),
        )?;
        if lost {
            return Err(OperationError::new(ErrorKind::Damaged, "the crabsim file is damaged: it lost some of what was last saved, so nothing is thrown away"));
        }
        // One another process started meanwhile.
        if let Some(number) = going(connection)?.first() {
            return Err(OperationError::invalid_input(format!("`run-{number}` came since the last save and is still running: cancel it first")));
        }
        let runs = numbers(connection, "SELECT number FROM runs WHERE number > (SELECT last_run FROM unsaved)")?;
        for number in &runs {
            crate::results::forget_figures(connection, &format!("run-{number}"))?;
        }
        let columns = run_columns(connection)?;
        connection.execute_batch(&format!(
            "DELETE FROM runs WHERE number > (SELECT last_run FROM unsaved);
             UPDATE runs SET label = (SELECT label FROM saved_runs s WHERE s.number = runs.number) WHERE number IN (SELECT number FROM saved_runs);
             INSERT INTO runs ({columns}) SELECT {columns} FROM saved_runs WHERE number NOT IN (SELECT number FROM runs);
             DELETE FROM files;
             INSERT INTO files SELECT path, content, changed FROM saved_files;
             DELETE FROM entries WHERE path IN (SELECT path FROM saved_histories);
             INSERT INTO entries SELECT * FROM saved_entries;
             DELETE FROM versions WHERE path IN (SELECT path FROM saved_histories);
             INSERT INTO versions SELECT id, path, hash, content FROM saved_versions;
             DELETE FROM contents WHERE id > (SELECT last_content FROM unsaved)
               AND NOT EXISTS (SELECT 1 FROM files WHERE content = contents.id) AND NOT EXISTS (SELECT 1 FROM versions WHERE content = contents.id);"
        ))?;
        take_mark_away(connection)?;
        Ok((Some(discarded), runs))
    })?;
    for number in runs {
        run_files::remove_folder(catalogue.folder(), &format!("run-{number}"));
    }
    editing.forget_missing(catalogue.folder().tree());
    Ok(discarded)
}

impl Catalogue {
    /// What an agent is told of its changes: that they wait for the user.
    pub(crate) fn unsaved_note(&self) -> Result<Option<String>, OperationError> {
        Ok(now_unsaved(self)?.map(|unsaved| format!("{} since {} wait for the user, who alone saves this project or throws them away", unsaved.count(), unsaved.since)))
    }

    /// What someone who opens the file is told if it holds unsaved changes though no window has it
    /// open, as after a crash or in a copy made meanwhile.
    pub fn left_unsaved(&self) -> Option<Unsaved> {
        let left = now_unsaved(self).ok().flatten()?;
        (self.source == crate::Source::Ui || !crate::window_holds(&self.folder().crabsim_folder())).then_some(left)
    }
}

// ---------- The operations ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoInput {}

#[derive(Serialize, JsonSchema)]
pub struct GetSavingOutput {
    /// "Save automatically", for every crabsim file.
    pub automatic: bool,
    /// What waits in this project for the user to save it, if anything does.
    pub unsaved: Option<Unsaved>,
}

pub struct GetSaving;

impl Operation for GetSaving {
    const NAME: &'static str = "get_saving";
    const DESCRIPTION: &'static str = "For the user: whether crabsim saves automatically, and what waits in this crabsim file to be saved: how many changes and runs came since the last save. Something may wait while it saves automatically, after a crash or in a copy made of a file with unsaved changes: ask whether to keep it. A models folder saves at once.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: Audience = Audience::User;
    type Input = NoInput;
    type Output = GetSavingOutput;

    fn run(catalogue: &Catalogue, _: NoInput) -> Result<GetSavingOutput, OperationError> {
        Ok(GetSavingOutput { automatic: automatic(catalogue.home()), unsaved: now_unsaved(catalogue)? })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSavingInput {
    /// On, every change and run is saved at once; off, they wait for the user to save them while
    /// a window has the file open.
    pub automatic: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct SaveOutput {
    /// What waited and is saved now, if anything did.
    pub saved: Option<Unsaved>,
}

pub struct SetSaving;

impl Operation for SetSaving {
    const NAME: &'static str = "set_saving";
    const DESCRIPTION: &'static str = "For the user: turns \"Save automatically\" on or off, for every crabsim file. Turning it on saves what waits in this one.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = SetSavingInput;
    type Output = SaveOutput;

    fn run(catalogue: &Catalogue, input: SetSavingInput) -> Result<SaveOutput, OperationError> {
        let file = catalogue.home().join(BY_HAND_FILE);
        let failed = |error: std::io::Error| OperationError::run_error(format!("{} can't be changed: {error}", file.display()));
        if !input.automatic {
            std::fs::create_dir_all(catalogue.home()).map_err(failed)?;
            std::fs::write(&file, "crabsim files are saved when the user says so\n").map_err(failed)?;
            return Ok(SaveOutput { saved: None });
        }
        if file.exists() {
            std::fs::remove_file(&file).map_err(failed)?;
        }
        Ok(SaveOutput { saved: save(catalogue)? })
    }
}

pub struct SaveProject;

impl Operation for SaveProject {
    const NAME: &'static str = "save_project";
    const DESCRIPTION: &'static str = "For the user: saves what waits in this crabsim file, everyone's changes and runs since the last save, so discard_unsaved goes back to here.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = NoInput;
    type Output = SaveOutput;

    fn run(catalogue: &Catalogue, _: NoInput) -> Result<SaveOutput, OperationError> {
        Ok(SaveOutput { saved: save(catalogue)? })
    }
}

#[derive(Serialize, JsonSchema)]
pub struct DiscardUnsavedOutput {
    /// What was thrown away, if anything waited.
    pub discarded: Option<Unsaved>,
}

pub struct DiscardUnsaved;

impl Operation for DiscardUnsaved {
    const NAME: &'static str = "discard_unsaved";
    const DESCRIPTION: &'static str = "For the user: throws away every change and run since the last save of this crabsim file, everyone's, for good, so its models, their histories and its results are exactly as last saved. Cancels this process's runs among them, and is refused while another's go. get_saving says how many there are.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    const CHANGES_MODELS: bool = true;
    type Input = NoInput;
    type Output = DiscardUnsavedOutput;

    fn run(catalogue: &Catalogue, _: NoInput) -> Result<DiscardUnsavedOutput, OperationError> {
        Ok(DiscardUnsavedOutput { discarded: discard(catalogue)? })
    }
}
