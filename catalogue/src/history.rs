//! The change history, undo and redo (spec issue 107, ADR 0017): every change crabsim makes to a
//! model file, by anyone, in order, each with its author, time and wording, kept in one SQLite
//! database, `<models folder>/.crabsim/history.sqlite`, so it survives restarts and is shared by
//! the window, the CLI and agents.
//!
//! An entry points at the file's whole text before and after its change, each text stored once,
//! so an undo writes the earlier text back exactly: a removed instance returns with its stream,
//! its place in the file and its connections' order, and the file's hash is what it was. The
//! history is one line with no branches: the undone entries are always its newest, and a new
//! change drops them. It is only ever read and written while the edit state is held (see
//! `editing.rs`), so two processes never change it at once.
//!
//! A history that no longer ends at the file's text, such as one restored from a backup, is
//! dropped rather than used. Keeping it is never allowed to fail a change that was already saved.

use crate::editing::Editing;
use crate::error::{ErrorKind, OperationError};
use crate::model_files::read_file;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetHistory>(), entry::<UndoModel>(), entry::<RedoModel>()]
}

/// The history's file name inside `.crabsim`.
pub const HISTORY_FILE: &str = "history.sqlite";

/// The most changes a model file's history keeps, unless set when the catalogue is opened.
pub const HISTORY_CHANGES: usize = 200;

/// The most bytes of model text a model file's history keeps, unless set when the catalogue is
/// opened. The newest change always stays.
pub const HISTORY_BYTES: u64 = 50 * 1024 * 1024;

/// The most entries `get_history` gives.
pub const HISTORY_LIST_LIMIT: usize = 200;

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS versions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL,
    hash TEXT NOT NULL,
    text TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL,
    at INTEGER NOT NULL,
    author TEXT NOT NULL,
    process TEXT,
    kind TEXT NOT NULL,
    wording TEXT NOT NULL,
    grp INTEGER NOT NULL,
    before INTEGER NOT NULL,
    after INTEGER NOT NULL,
    undone INTEGER NOT NULL DEFAULT 0,
    doing TEXT
);
CREATE INDEX IF NOT EXISTS entries_by_path ON entries (path, id);
CREATE INDEX IF NOT EXISTS versions_by_path ON versions (path);
";

/// What kind of change an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A batch of changes, through a change operation, run_commands or call_together.
    Change,
    /// The whole file written over, through write_model.
    Written,
    /// A change made outside crabsim, accepted with adopt_model.
    Adopted,
    /// The user's answer to a request, through answer_request, which changes the file but not
    /// the model a check runs, so "not checked since" never names one.
    Answer,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Change => "change",
            Kind::Written => "written",
            Kind::Adopted => "adopted",
            Kind::Answer => "answer",
        }
    }

    fn of(name: &str) -> Kind {
        match name {
            "written" => Kind::Written,
            "adopted" => Kind::Adopted,
            "answer" => Kind::Answer,
            _ => Kind::Change,
        }
    }
}

/// The file's text before a change.
pub(crate) enum Before<'a> {
    /// As it was read.
    Text(&'a str),
    /// Whatever the history ends at, which must have this hash: for an adoption, where the text
    /// crabsim last saved is known only by its hash.
    Head(&'a str),
}

/// A change to keep.
pub(crate) struct Change<'a> {
    pub before: Before<'a>,
    pub after: &'a str,
    pub kind: Kind,
    pub wording: String,
}

/// Who made a change, and when.
struct By<'a> {
    author: &'a str,
    /// An agent's process lock id.
    process: Option<&'a str>,
    /// What an agent's claim said it was doing (spec issue 353, PR E7).
    doing: Option<&'a str>,
    at: u64,
}

/// An entry as stored.
pub(crate) struct Row {
    id: i64,
    at: u64,
    author: String,
    process: Option<String>,
    kind: String,
    wording: String,
    group: i64,
    before: i64,
    after: i64,
    undone: bool,
    doing: Option<String>,
}

const COLUMNS: &str = "id, at, author, process, kind, wording, grp, before, after, undone, doing";

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        id: row.get(0)?,
        at: row.get::<_, i64>(1)? as u64,
        author: row.get(2)?,
        process: row.get(3)?,
        kind: row.get(4)?,
        wording: row.get(5)?,
        group: row.get(6)?,
        before: row.get(7)?,
        after: row.get(8)?,
        undone: row.get::<_, i64>(9)? != 0,
        doing: row.get(10)?,
    })
}

impl Row {
    /// Whether the asker made it: an agent by its process, the user when no agent did.
    fn by(&self, agent: Option<&str>) -> bool {
        self.process.as_deref() == agent
    }

    /// The entry as an undo or redo answers it: without what its agent was doing, which get_history
    /// gives, since an answer repeating it for every entry only costs an agent context.
    pub(crate) fn stepped_view(&self, agent: Option<&str>) -> EntryView {
        EntryView { doing: None, ..self.view(agent) }
    }

    pub(crate) fn view(&self, agent: Option<&str>) -> EntryView {
        EntryView {
            number: self.id,
            author: self.author.clone(),
            at: crate::editing::iso(self.at),
            what: self.wording.clone(),
            kind: Kind::of(&self.kind),
            group: self.group,
            undone: self.undone,
            yours: self.by(agent),
            doing: self.doing.clone(),
        }
    }
}

/// Which way a step goes.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Way {
    Undo,
    Redo,
}

/// What a step did.
pub(crate) struct Stepped {
    /// The entries it undid or redid, in the order it did them.
    pub(crate) entries: Vec<Row>,
    /// The file's text now.
    pub(crate) text: String,
    /// For an agent given fewer steps than it asked for: whose change stopped it.
    pub(crate) stopped: Option<String>,
}

/// The other files a step of undo puts back, by their keys, as a model's draft of a library.
pub(crate) trait Others {
    /// The file's text now, if it can be read.
    fn read(&self, key: &str) -> Option<String>;
    /// Saves its text.
    fn write(&self, key: &str, text: &str) -> Result<(), OperationError>;
}

/// The history, open.
pub(crate) struct History {
    connection: Connection,
}

fn failed(error: rusqlite::Error) -> OperationError {
    OperationError::run_error(format!("the change history: {error}"))
}

impl History {
    pub(crate) fn open(crabsim_folder: &Path) -> Result<History, OperationError> {
        std::fs::create_dir_all(crabsim_folder).map_err(|error| OperationError::run_error(format!("the change history's folder can't be made: {error}")))?;
        let connection = Connection::open(crabsim_folder.join(HISTORY_FILE)).map_err(failed)?;
        connection.busy_timeout(Duration::from_secs(10)).map_err(failed)?;
        connection.pragma_update(None, "journal_mode", "WAL").map_err(failed)?;
        connection.execute_batch(TABLES).map_err(failed)?;
        // A history begun before entries kept what their agent was doing (spec issue 353, PR E7).
        // Two processes may add it at once: the second finds it there.
        let has = |connection: &Connection| connection.query_row("SELECT count(*) FROM pragma_table_info('entries') WHERE name = 'doing'", [], |row| row.get::<_, bool>(0)).map_err(failed);
        if !has(&connection)?
            && let Err(error) = connection.execute_batch("ALTER TABLE entries ADD COLUMN doing TEXT")
            && !has(&connection)?
        {
            return Err(failed(error));
        }
        Ok(History { connection })
    }

    /// The version the history ends at, with its hash: the text after its newest change still in
    /// effect, or before its oldest undone one when all are undone.
    fn head(transaction: &Transaction<'_>, path: &str) -> rusqlite::Result<Option<(i64, String)>> {
        let read = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
        let applied = transaction
            .query_row(
                "SELECT v.id, v.hash FROM entries e JOIN versions v ON v.id = e.after WHERE e.path = ?1 AND e.undone = 0 ORDER BY e.id DESC LIMIT 1",
                [path],
                read,
            )
            .optional()?;
        if applied.is_some() {
            return Ok(applied);
        }
        transaction
            .query_row(
                "SELECT v.id, v.hash FROM entries e JOIN versions v ON v.id = e.before WHERE e.path = ?1 AND e.undone = 1 ORDER BY e.id ASC LIMIT 1",
                [path],
                read,
            )
            .optional()
    }

    /// The hash of the text the history ends at.
    fn head_hash(&mut self, path: &str) -> rusqlite::Result<Option<String>> {
        Ok(History::head(&self.connection.transaction()?, path)?.map(|(_, hash)| hash))
    }

    fn clear(transaction: &Transaction<'_>, path: &str) -> rusqlite::Result<()> {
        transaction.execute("DELETE FROM entries WHERE path = ?1", [path])?;
        transaction.execute("DELETE FROM versions WHERE path = ?1", [path])?;
        Ok(())
    }

    /// Removes the texts no entry points at any more.
    fn prune(transaction: &Transaction<'_>, path: &str) -> rusqlite::Result<()> {
        transaction.execute(
            "DELETE FROM versions WHERE path = ?1 AND id NOT IN (SELECT before FROM entries WHERE path = ?1 UNION SELECT after FROM entries WHERE path = ?1)",
            [path],
        )?;
        Ok(())
    }

    fn insert_version(transaction: &Transaction<'_>, path: &str, text: &str) -> rusqlite::Result<i64> {
        transaction.execute("INSERT INTO versions (path, hash, text) VALUES (?1, ?2, ?3)", (path, crate::edit::hash(text), text))?;
        Ok(transaction.last_insert_rowid())
    }

    /// The newest change in effect, by its number.
    fn newest(&self, path: &str) -> rusqlite::Result<Option<i64>> {
        self.connection.query_row("SELECT MAX(id) FROM entries WHERE path = ?1 AND undone = 0", [path], |row| row.get(0))
    }

    /// The changes in effect after the one numbered `after`, or all with none: the oldest of
    /// them and how many.
    fn since(&self, path: &str, after: Option<i64>) -> rusqlite::Result<(Option<i64>, u32)> {
        self.connection.query_row(
            "SELECT MIN(id), COUNT(*) FROM entries WHERE path = ?1 AND undone = 0 AND id > ?2 AND kind != 'answer'",
            (path, after.unwrap_or(0)),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// The text with this hash that the history keeps for `path`, if it does.
    fn text_with(&self, path: &str, hash: &str) -> rusqlite::Result<Option<String>> {
        self.connection.query_row("SELECT text FROM versions WHERE path = ?1 AND hash = ?2 ORDER BY id DESC LIMIT 1", (path, hash), |row| row.get(0)).optional()
    }

    /// Forgets a file's history, such as when the file is deleted.
    pub(crate) fn forget(&mut self, path: &str) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        History::clear(&transaction, path)?;
        transaction.commit()
    }

    /// Keeps a change to `path` as its newest entry, dropping what could be redone, and the
    /// oldest entries past `changes` entries or `bytes` of text. A change that changed nothing
    /// isn't kept. Gives the entry's group: `group`, or its own number to start one.
    fn append(&mut self, path: &str, change: &Change<'_>, by: &By<'_>, group: Option<i64>, changes: usize, bytes: u64) -> rusqlite::Result<Option<i64>> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let group = History::append_in(&transaction, path, change, by, group, (changes, bytes), false)?;
        transaction.commit()?;
        Ok(group)
    }

    /// Keeps changes to several files as one step (spec issue 353, PR E6): a model file and its
    /// draft of a library. The first, the model file's, is kept even when its text didn't change,
    /// so undoing the model's step finds the others. Gives the step's group.
    fn append_together(&mut self, parts: &[(&str, &Change<'_>)], by: &By<'_>, group: Option<i64>, changes: usize, bytes: u64) -> rusqlite::Result<Option<i64>> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut group = group;
        for (place, (path, change)) in parts.iter().enumerate() {
            let kept = History::append_in(&transaction, path, change, by, group, (changes, bytes), place == 0)?;
            group = group.or(kept);
        }
        transaction.commit()?;
        Ok(group)
    }

    /// `append` within `transaction`, `unchanged_too` keeping a change that left the text as it was.
    fn append_in(transaction: &Transaction<'_>, path: &str, change: &Change<'_>, by: &By<'_>, group: Option<i64>, (changes, bytes): (usize, u64), unchanged_too: bool) -> rusqlite::Result<Option<i64>> {
        let head = History::head(transaction, path)?;
        let after_hash = crate::edit::hash(change.after);
        let before = match (&change.before, head) {
            (Before::Text(text), Some((version, hash))) if hash == crate::edit::hash(text) => Some((version, hash)),
            (Before::Head(expected), Some((version, hash))) if hash == *expected => Some((version, hash)),
            (before, head) => {
                // The history doesn't end at this text, or there is none: it starts afresh.
                if head.is_some() {
                    History::clear(transaction, path)?;
                }
                match before {
                    Before::Text(text) => Some((History::insert_version(transaction, path, text)?, crate::edit::hash(text))),
                    Before::Head(_) => None,
                }
            }
        };
        let Some((before, before_hash)) = before.filter(|(_, hash)| unchanged_too || *hash != after_hash) else {
            History::prune(transaction, path)?;
            return Ok(None);
        };
        transaction.execute("DELETE FROM entries WHERE path = ?1 AND undone = 1", [path])?;
        // A text that didn't change is kept once.
        let after = if before_hash == after_hash { before } else { History::insert_version(transaction, path, change.after)? };
        transaction.execute(
            "INSERT INTO entries (path, at, author, process, kind, wording, grp, before, after, doing) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9)",
            (path, by.at as i64, by.author, by.process, change.kind.name(), &change.wording, before, after, by.doing),
        )?;
        let id = transaction.last_insert_rowid();
        let group = group.unwrap_or(id);
        transaction.execute("UPDATE entries SET grp = ?1 WHERE id = ?2", (group, id))?;
        loop {
            History::prune(transaction, path)?;
            let (count, size): (i64, i64) = transaction.query_row(
                "SELECT (SELECT COUNT(*) FROM entries WHERE path = ?1), (SELECT COALESCE(SUM(OCTET_LENGTH(text)), 0) FROM versions WHERE path = ?1)",
                [path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if count <= 1 || (count as usize <= changes && size as u64 <= bytes) {
                break;
            }
            transaction.execute("DELETE FROM entries WHERE id = (SELECT MIN(id) FROM entries WHERE path = ?1)", [path])?;
        }
        Ok(Some(group))
    }

    /// A file's entries, newest first, at most `limit`, and whether there are more.
    fn list(&self, path: &str, limit: usize) -> rusqlite::Result<(Vec<Row>, bool)> {
        let mut statement = self.connection.prepare(&format!("SELECT {COLUMNS} FROM entries WHERE path = ?1 ORDER BY id DESC LIMIT ?2"))?;
        let mut rows = statement.query_map((path, limit as i64 + 1), row)?.collect::<rusqlite::Result<Vec<Row>>>()?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        Ok((rows, more))
    }

    /// Undoes or redoes up to `steps` steps of `path`, whose text now is `current`. A
    /// step is every entry of one group. An agent, given as its process, steps only through its
    /// own entries, and the user, given as none, through anyone's. `check` may refuse the file's
    /// new text, and `write` saves it.
    /// A step that changed other files too, a model's draft of a library with it (spec issue
    /// 353, PR E6), puts them back with `others`, which reads such a file's text now by its key
    /// or saves its new one, refused if one isn't as the step left it. All of it happens or none:
    /// where one file can't be written, those written before it get their texts back.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step(
        &mut self,
        way: Way,
        path: &str,
        steps: usize,
        agent: Option<&str>,
        current: &str,
        check: impl FnOnce(&str) -> Result<(), OperationError>,
        write: impl Fn(&str) -> Result<(), OperationError>,
        others: &dyn Others,
    ) -> Result<Stepped, OperationError> {
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate).map_err(failed)?;
        let nothing = |what: &str| OperationError::new(ErrorKind::NothingToUndo, what.to_string());
        match History::head(&transaction, path).map_err(failed)? {
            None => return Err(nothing(if way == Way::Undo { "there is nothing to undo: this model file's history is empty" } else { "there is nothing to redo" })),
            Some((_, hash)) if hash != crate::edit::hash(current) => {
                History::clear(&transaction, path).map_err(failed)?;
                transaction.commit().map_err(failed)?;
                return Err(nothing("this model file's history didn't match the file any more, so it was dropped: there is nothing to undo"));
            }
            Some(_) => {}
        }
        // The entries a step could take, nearest first: the newest in effect, or the oldest undone.
        let (undone, order) = if way == Way::Undo { (0, "DESC") } else { (1, "ASC") };
        let candidates = {
            let mut statement = transaction.prepare(&format!("SELECT {COLUMNS} FROM entries WHERE path = ?1 AND undone = ?2 ORDER BY id {order}")).map_err(failed)?;
            statement.query_map((path, undone), row).and_then(|rows| rows.collect::<rusqlite::Result<Vec<Row>>>()).map_err(failed)?
        };
        let mut taken: Vec<Row> = Vec::new();
        let mut stopped = None;
        let mut rest = candidates.into_iter().peekable();
        for _ in 0..steps {
            let Some(group) = rest.peek().map(|entry| entry.group) else { break };
            let mut step = Vec::new();
            while let Some(entry) = rest.next_if(|entry| entry.group == group) {
                step.push(entry);
            }
            if agent.is_some() && let Some(other) = step.iter().find(|entry| !entry.by(agent)) {
                stopped = Some(other.author.clone());
                break;
            }
            taken.extend(step);
        }
        let Some(last) = taken.last() else {
            return Err(match stopped {
                Some(author) if way == Way::Undo => OperationError::new(
                    ErrorKind::NotYours,
                    format!("the latest change to this model file was made by {author}, and you can undo only your own latest changes: get_history shows who changed what"),
                ),
                Some(author) => OperationError::new(ErrorKind::NotYours, format!("the change to redo was made by {author}, and you can redo only your own")),
                None => nothing(if way == Way::Undo { "there is nothing to undo" } else { "there is nothing to redo" }),
            });
        };
        let version = if way == Way::Undo { last.before } else { last.after };
        let text: String = transaction.query_row("SELECT text FROM versions WHERE id = ?1", [version], |row| row.get(0)).map_err(failed)?;
        // The other files the steps changed, each with the text it must have now and the one it
        // gets: undone, after its latest entry and before its earliest; redone, the other way.
        let mut groups: Vec<i64> = taken.iter().map(|entry| entry.group).collect();
        groups.dedup();
        let mut rows: Vec<(String, i64, i64, i64)> = Vec::new();
        for group in groups {
            let mut statement = transaction.prepare("SELECT path, id, before, after FROM entries WHERE grp = ?1 AND path != ?2 AND undone = ?3").map_err(failed)?;
            let found = statement
                .query_map((group, path, undone), |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?)))
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                .map_err(failed)?;
            rows.extend(found);
        }
        rows.sort_by_key(|(_, id, _, _)| *id);
        let mut also: Vec<(String, i64, i64, Vec<i64>)> = Vec::new();
        for (other, id, before, after) in rows {
            match also.iter_mut().find(|(known, ..)| *known == other) {
                Some((_, now, gets, ids)) => {
                    match way {
                        Way::Undo => *now = after,
                        Way::Redo => *gets = after,
                    }
                    ids.push(id);
                }
                None => match way {
                    Way::Undo => also.push((other, after, before, vec![id])),
                    Way::Redo => also.push((other, before, after, vec![id])),
                },
            }
        }
        let version_text = |id: i64| -> Result<(String, String), OperationError> { transaction.query_row("SELECT hash, text FROM versions WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?))).map_err(failed) };
        let mut putting = Vec::new();
        for (other, now, gets, _) in &also {
            let (expected, has) = version_text(*now)?;
            if others.read(other).map(|text| crate::edit::hash(&text)) != Some(expected) {
                let what = if way == Way::Undo { "undone" } else { "redone" };
                return Err(OperationError::new(ErrorKind::ChangedOutside, format!("`{other}`, which this step changed too, changed since, so the step can't be {what}")));
            }
            putting.push((other.clone(), has, version_text(*gets)?.1));
        }
        for entry in &taken {
            transaction.execute("UPDATE entries SET undone = ?1 WHERE id = ?2", (i64::from(way == Way::Undo), entry.id)).map_err(failed)?;
        }
        for (_, _, _, ids) in &also {
            for id in ids {
                transaction.execute("UPDATE entries SET undone = ?1 WHERE id = ?2", (i64::from(way == Way::Undo), id)).map_err(failed)?;
            }
        }
        check(&text)?;
        // The file itself goes last, so where another can't be written it was never touched.
        let mut touched = false;
        let written = putting
            .iter()
            .try_for_each(|(other, _, gets)| others.write(other, gets))
            .and_then(|()| {
                touched = true;
                write(&text)
            })
            .and_then(|()| transaction.commit().map_err(failed));
        if let Err(mut error) = written {
            let mut left: Vec<String> = Vec::new();
            if touched && write(current).is_err() {
                left.push(path.to_string());
            }
            for (other, has, _) in putting.iter().rev() {
                if others.read(other).as_ref() != Some(has) && others.write(other, has).is_err() {
                    left.push(other.clone());
                }
            }
            let what = if way == Way::Undo { "undone" } else { "redone" };
            error.message = match left.is_empty() {
                true => format!("{}. Nothing was {what}", error.message),
                false => format!("{}. Nothing was {what}, but {} couldn't be put back as it was: look at it before you go on", error.message, crate::edit::quoted(&left)),
            };
            return Err(error);
        }
        Ok(Stepped { entries: taken, text, stopped })
    }
}

impl Catalogue {
    /// Runs `with` on the change history, opened on first use.
    pub(crate) fn with_history<T>(&self, with: impl FnOnce(&mut History) -> Result<T, OperationError>) -> Result<T, OperationError> {
        let mut history = self.history.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if history.is_none() {
            *history = Some(History::open(&self.folder().crabsim_folder())?);
        }
        with(history.as_mut().expect("opened above"))
    }

    /// From now on, every change this catalogue makes is one step of undo, until
    /// [`Catalogue::end_group`]: for a front-end carrying out one command of the user's as
    /// several changes, such as a macro run with a count.
    pub fn begin_group(&self) {
        *self.group.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(None);
    }

    /// Ends the group begun with [`Catalogue::begin_group`]: each change is its own step again.
    pub fn end_group(&self) {
        *self.group.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

/// Keeps a change to the model file at `path`, already saved, in its history, made by whoever
/// holds `editing`. A history that can't be written is logged and never fails the change.
pub(crate) fn keep(catalogue: &Catalogue, editing: &Editing, path: &str, change: Change<'_>) {
    let kept = (|| -> Result<(), OperationError> {
        let key = crate::editing::key_of(catalogue, path)?;
        let (author, process) = editing.author();
        let doing = editing.activity(&key);
        let by = By { author: &author, process: process.as_deref(), doing: doing.as_deref(), at: editing.now() };
        let mut group = catalogue.group.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let open = group.is_some();
        let joined = (*group).flatten();
        let (changes, bytes) = catalogue.history_limits;
        let started = catalogue.with_history(|history| history.append(&key, &change, &by, joined, changes, bytes).map_err(failed))?;
        if open && joined.is_none() {
            *group = Some(started);
        }
        Ok(())
    })();
    if let Err(error) = kept {
        log::warn!("a change to `{path}` wasn't kept in its history: {error}");
    }
}

/// Keeps changes to the model file at `path` and to other files, by their keys, already saved, as
/// one step in its history, made by whoever holds `editing` (spec issue 353, PR E6): a class
/// changed in the model's draft of a library and carried into the model. Undoing the model's step
/// puts them all back. Logged, never failing, as `keep`.
pub(crate) fn keep_together(catalogue: &Catalogue, editing: &Editing, path: &str, change: Change<'_>, others: &[(String, Change<'_>)]) {
    let kept = (|| -> Result<(), OperationError> {
        let key = crate::editing::key_of(catalogue, path)?;
        let (author, process) = editing.author();
        let doing = editing.activity(&key);
        let by = By { author: &author, process: process.as_deref(), doing: doing.as_deref(), at: editing.now() };
        let mut group = catalogue.group.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let open = group.is_some();
        let joined = (*group).flatten();
        let (changes, bytes) = catalogue.history_limits;
        let parts: Vec<(&str, &Change<'_>)> = std::iter::once((key.as_str(), &change)).chain(others.iter().map(|(key, change)| (key.as_str(), change))).collect();
        let started = catalogue.with_history(|history| history.append_together(&parts, &by, joined, changes, bytes).map_err(failed))?;
        if open && joined.is_none() {
            *group = Some(started);
        }
        Ok(())
    })();
    if let Err(error) = kept {
        log::warn!("a change to `{path}` wasn't kept in its history: {error}");
    }
}

/// Keeps a change crabsim made itself to the model file at `key`, such as reading in phase 4's
/// code as libraries (ADR 0040), authored by crabsim. Logged, never failing, as `keep`.
pub(crate) fn keep_by_crabsim(catalogue: &Catalogue, key: &str, at: u64, change: Change<'_>) {
    let (changes, bytes) = catalogue.history_limits;
    let by = By { author: "crabsim", process: None, doing: None, at };
    if let Err(error) = catalogue.with_history(|history| history.append(key, &change, &by, None, changes, bytes).map_err(failed)) {
        log::warn!("crabsim's change to `{key}` wasn't kept in its history: {error}");
    }
}

/// The newest change to the model file at `path` still in effect, by its number.
pub(crate) fn newest(catalogue: &Catalogue, path: &str) -> Option<i64> {
    let key = crate::editing::key_of(catalogue, path).ok()?;
    catalogue.with_history(|history| history.newest(&key).map_err(failed)).ok().flatten()
}

/// The changes to the model file at `path` in effect after the one numbered `after`, answers to
/// requests left out: the oldest of them and how many.
pub(crate) fn since(catalogue: &Catalogue, path: &str, after: Option<i64>) -> (Option<i64>, u32) {
    let Ok(key) = crate::editing::key_of(catalogue, path) else { return (None, 0) };
    catalogue.with_history(|history| history.since(&key, after).map_err(failed)).unwrap_or((None, 0))
}

/// The text of the model file at `path` with this hash, if its history keeps it.
pub(crate) fn text_with(catalogue: &Catalogue, path: &str, hash: &str) -> Option<String> {
    let key = crate::editing::key_of(catalogue, path).ok()?;
    catalogue.with_history(|history| history.text_with(&key, hash).map_err(failed)).ok().flatten()
}

/// Keeps a change to a model's code file at `key` (its path in the models folder, spec issue 156,
/// PR 3b), as `keep` does a model file's.
pub(crate) fn keep_at(catalogue: &Catalogue, editing: &Editing, key: &str, change: Change<'_>) {
    let kept = (|| -> Result<(), OperationError> {
        let (author, process) = editing.author();
        let by = By { author: &author, process: process.as_deref(), doing: None, at: editing.now() };
        let (changes, bytes) = catalogue.history_limits;
        catalogue.with_history(|history| history.append(key, &change, &by, None, changes, bytes).map_err(failed))?;
        Ok(())
    })();
    if let Err(error) = kept {
        log::warn!("a change to `{key}` wasn't kept in its history: {error}");
    }
}

/// Whether the history of the file at `key` ends with the file gone, as a library draft's
/// `library.json` does once the draft was thrown away or published.
pub(crate) fn ends_gone(catalogue: &Catalogue, key: &str) -> bool {
    let head = catalogue.with_history(|history| history.head_hash(key).map_err(failed)).ok().flatten();
    head.is_some_and(|hash| hash == crate::edit::hash(""))
}

/// Forgets the history of a model's code file at `key`, which is new, or of a library draft's file,
/// which goes with its model.
pub(crate) fn forget_at(catalogue: &Catalogue, key: &str) {
    if let Err(error) = catalogue.with_history(|history| history.forget(key).map_err(failed)) {
        log::warn!("the history of `{key}` wasn't dropped: {error}");
    }
}

/// Forgets the history of the model file at `path`, which was deleted or is new.
pub(crate) fn forget(catalogue: &Catalogue, path: &str) {
    let forgotten = crate::editing::key_of(catalogue, path).and_then(|key| catalogue.with_history(|history| history.forget(&key).map_err(failed)));
    if let Err(error) = forgotten {
        log::warn!("the history of `{path}` wasn't dropped: {error}");
    }
}

// ---------- What an entry looks like ----------

/// One change in a model file's history.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EntryView {
    /// Its number, rising with time across the models folder.
    pub number: i64,
    /// Who made it: `the user`, or an agent such as `agent-3 (claude-code)`.
    pub author: String,
    /// When, UTC.
    pub at: String,
    /// What it did, in the command language, such as `connect Split > Drill`, or `written whole`
    /// or `changed outside crabsim`.
    pub what: String,
    pub kind: Kind,
    /// Entries of one group were one command, and are undone and redone together.
    pub group: i64,
    /// It was undone and can be redone.
    pub undone: bool,
    /// You made it.
    pub yours: bool,
    /// What the agent's claim said it was doing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
}

// --- get_history ---

pub struct GetHistory;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetHistoryInput {
    /// Such as `line.json`.
    pub path: String,
    /// The most entries to give, newest first. 50 if left out, and at most 200.
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetHistoryOutput {
    pub path: String,
    /// The changes, newest first. The undone ones, which redo_model brings back, come first.
    pub entries: Vec<EntryView>,
    /// There are older entries than these.
    pub more: bool,
}

impl Operation for GetHistory {
    const NAME: &'static str = "get_history";
    const DESCRIPTION: &'static str = "Gives a model file's change history, newest first: each change's author, time, what it did in the command language (such as `connect Split > Drill`), kind (a change, the file written whole, an outside change adopted, or the user's answer to a request), group, whether it was undone, and whether you made it, never the model's earlier text. A file keeps its last 200 changes, fewer for a large model, and a deleted file's history is gone.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetHistoryInput;
    type Output = GetHistoryOutput;

    fn run(catalogue: &Catalogue, input: GetHistoryInput) -> Result<GetHistoryOutput, OperationError> {
        let key = crate::editing::key_of(catalogue, &input.path)?;
        let limit = input.limit.unwrap_or(50).clamp(1, HISTORY_LIST_LIMIT);
        let agent = catalogue.agent_key()?;
        let (rows, more) = catalogue.with_history(|history| history.list(&key, limit).map_err(failed))?;
        Ok(GetHistoryOutput { path: input.path, entries: rows.iter().map(|row| row.view(agent.as_deref())).collect(), more })
    }
}

// --- undo_model and redo_model ---

pub struct UndoModel;
pub struct RedoModel;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepInput {
    /// Such as `line.json`.
    pub path: String,
    /// 1 if left out.
    pub steps: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct UndoModelOutput {
    pub path: String,
    /// SHA-256 of the file as it is now, for the next `expected_hash`.
    pub file_hash: String,
    /// The changes undone, newest first.
    pub undone: Vec<EntryView>,
    /// For an agent given fewer steps than it asked for: whose change it stopped at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct RedoModelOutput {
    pub path: String,
    /// SHA-256 of the file as it is now, for the next `expected_hash`.
    pub file_hash: String,
    /// The changes redone, oldest first.
    pub redone: Vec<EntryView>,
    /// For an agent given fewer steps than it asked for: whose change it stopped at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

fn step(catalogue: &Catalogue, way: Way, input: &StepInput) -> Result<(Vec<EntryView>, String, Option<String>), OperationError> {
    let steps = input.steps.unwrap_or(1);
    if steps == 0 {
        return Err(OperationError::invalid_input("`steps` is how many steps to take, 1 or more"));
    }
    let (file, _) = read_file(catalogue, &input.path)?;
    let mut editing = crate::editing::before_change(catalogue, &input.path, None)?;
    // Read under the edit state, so it is the text the history must end at.
    let (_, current) = read_file(catalogue, &input.path)?;
    let key = crate::editing::key_of(catalogue, &input.path)?;
    let (_, agent) = editing.author();
    let check = |text: &str| {
        crate::agreeing::guard(catalogue, &input.path, Some(&current), Some(text))?;
        if !catalogue.source().is_user() {
            // With the model's drafts of libraries as they are: they are put back after it.
            let read = |text: &str| crate::libraries::load_what_can_be_read(catalogue, Some(&input.path), text).0;
            crate::layout_rules::guard(catalogue, &input.path, &read(&current), &read(text), |_| None)?;
        }
        Ok(())
    };
    let write = |text: &str| {
        std::fs::write(&file, text).map_err(|error| OperationError::run_error(format!("`{}` can't be written: {error}", input.path)))
    };
    let others = InModelsFolder::new(catalogue);
    let stepped = catalogue.with_history(|history| history.step(way, &key, steps, agent.as_deref(), &current, check, write, &others))?;
    editing.record(&stepped.text);
    for draft in others.brought_back.take() {
        crate::libraries::record_sources(&mut editing, &catalogue.folder().subfolder(&draft)?, &draft);
    }
    Ok((stepped.entries.iter().map(|row| row.stepped_view(agent.as_deref())).collect(), crate::edit::hash(&stepped.text), stepped.stopped))
}

/// Other files in the models folder, by their paths there.
pub(crate) struct InModelsFolder<'a> {
    catalogue: &'a Catalogue,
    /// The folders of the library drafts a step brought back.
    brought_back: std::cell::RefCell<Vec<String>>,
}

impl<'a> InModelsFolder<'a> {
    pub(crate) fn new(catalogue: &'a Catalogue) -> InModelsFolder<'a> {
        InModelsFolder { catalogue, brought_back: std::cell::RefCell::default() }
    }
}

/// A file that isn't there reads as empty, and an empty text removes it, as a step that made the
/// file kept it. A library draft's `library.json` goes and comes back with its whole folder.
impl Others for InModelsFolder<'_> {
    fn read(&self, key: &str) -> Option<String> {
        match std::fs::read_to_string(self.catalogue.folder().subfolder(key).ok()?) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
            Err(_) => None,
        }
    }

    fn write(&self, key: &str, text: &str) -> Result<(), OperationError> {
        let file = self.catalogue.folder().subfolder(key)?;
        if let Some(draft) = crate::library_drafts::draft_of_key(key) {
            match (text.is_empty(), file.is_file()) {
                (true, true) => return crate::library_drafts::set_aside(self.catalogue, draft),
                (false, false) => {
                    crate::library_drafts::bring_back(self.catalogue, draft, text)?;
                    self.brought_back.borrow_mut().push(draft.to_string());
                }
                _ => {}
            }
        }
        let written = match text.is_empty() {
            true => std::fs::remove_file(&file).or_else(|error| if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error) }),
            false => std::fs::write(&file, text),
        };
        written.map_err(|error| OperationError::run_error(format!("`{key}` can't be written: {error}")))
    }
}

impl Operation for UndoModel {
    const NAME: &'static str = "undo_model";
    const DESCRIPTION: &'static str = "Undoes the latest change to a model file: the file is again exactly as it was before it, text and hash. `steps` undoes several. A step is one change, or everything one command made, such as a macro run. You can undo only your own latest changes, while you hold your claim: it stops at the first change by someone else, saying whose in `stopped`, and is refused with not_yours when the latest change isn't yours. With nothing to undo it is refused with nothing_to_undo. redo_model brings an undone change back, until the next change to the file, which drops what could be redone. A file changed outside crabsim is refused until adopt_model, after which one undo takes the outside change back. get_history shows the changes.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = StepInput;
    type Output = UndoModelOutput;

    fn run(catalogue: &Catalogue, input: StepInput) -> Result<UndoModelOutput, OperationError> {
        let (undone, file_hash, stopped) = step(catalogue, Way::Undo, &input)?;
        Ok(UndoModelOutput { path: input.path, file_hash, undone, stopped })
    }
}

impl Operation for RedoModel {
    const NAME: &'static str = "redo_model";
    const DESCRIPTION: &'static str = "Brings back the change to a model file that undo_model last undid: `steps` redoes several. You can redo only your own changes, while you hold your claim.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = StepInput;
    type Output = RedoModelOutput;

    fn run(catalogue: &Catalogue, input: StepInput) -> Result<RedoModelOutput, OperationError> {
        let (redone, file_hash, stopped) = step(catalogue, Way::Redo, &input)?;
        Ok(RedoModelOutput { path: input.path, file_hash, redone, stopped })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// Files in memory, one of which may refuse to be written.
    #[derive(Default)]
    struct Files {
        texts: RefCell<BTreeMap<String, String>>,
        stuck: RefCell<Option<&'static str>>,
    }

    impl Others for Files {
        fn read(&self, key: &str) -> Option<String> {
            Some(self.texts.borrow().get(key).cloned().unwrap_or_default())
        }

        fn write(&self, key: &str, text: &str) -> Result<(), OperationError> {
            // As a full disk leaves it: cut short, once.
            let stuck = self.stuck.borrow_mut().take_if(|stuck| *stuck == key).is_some();
            self.texts.borrow_mut().insert(key.to_string(), if stuck { String::new() } else { text.to_string() });
            if stuck { Err(OperationError::run_error(format!("`{key}` can't be written: the disk is full"))) } else { Ok(()) }
        }
    }

    #[test]
    fn a_step_puts_every_file_back_when_one_cant_be_written() {
        let folder = std::env::temp_dir().join(format!("crabsim-step-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut history = History::open(&folder).unwrap();
        let by = By { author: "the user", process: None, doing: None, at: 0 };
        let change = |before: &'static str, after: &'static str| Change { before: Before::Text(before), after, kind: Kind::Change, wording: "x".to_string() };
        let (model, library, moves) = (change("model 1", "model 2"), change("library 1", "library 2"), change("", "moves 2"));
        history.append_together(&[("line.json", &model), ("library.json", &library), ("moves.json", &moves)], &by, None, 200, 1 << 20).unwrap();

        let files = Files::default();
        let now = [("line.json", "model 2"), ("library.json", "library 2"), ("moves.json", "moves 2")];
        let set = |texts: &[(&str, &str)]| *files.texts.borrow_mut() = texts.iter().map(|(key, text)| (key.to_string(), text.to_string())).collect();
        let is = |texts: &[(&str, &str)]| texts.iter().all(|(key, text)| files.read(key).as_deref() == Some(*text));
        set(&now);
        let mut step = |way, current: &str| history.step(way, "line.json", 1, None, current, |_| Ok(()), |text| files.write("line.json", text), &files);
        for stuck in ["line.json", "library.json", "moves.json"] {
            *files.stuck.borrow_mut() = Some(stuck);
            let Err(error) = step(Way::Undo, "model 2") else { panic!("{stuck} can't be written") };
            assert!(error.message.ends_with("the disk is full. Nothing was undone"), "{}", error.message);
            assert!(is(&now), "{stuck}: {:?}", files.texts.borrow());
        }
        // The history wasn't stepped, so it undoes and redoes as ever.
        step(Way::Undo, "model 2").unwrap();
        assert!(is(&[("line.json", "model 1"), ("library.json", "library 1"), ("moves.json", "")]));
        step(Way::Redo, "model 1").unwrap();
        assert!(is(&now));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
