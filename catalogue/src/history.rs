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
//! dropped rather than used. Keeping it is never allowed to fail a change that was already saved,
//! whose answer then says that it can't be undone (ADR 0048).

use crate::checks::Purpose;
use crate::crabsim_file::CrabsimFile;
use crate::editing::Editing;
use crate::error::{ErrorKind, OperationError};
use crate::step::Opening;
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

const VERSIONS: &str = "
CREATE TABLE IF NOT EXISTS versions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL,
    hash TEXT NOT NULL,
    text TEXT NOT NULL
);
";

/// An entry's columns after its id, for the table of those the user last saved too (`unsaved.rs`).
macro_rules! entry_columns {
    () => {
        "path TEXT NOT NULL,
    at INTEGER NOT NULL,
    author TEXT NOT NULL,
    process TEXT,
    kind TEXT NOT NULL,
    wording TEXT NOT NULL,
    grp INTEGER NOT NULL,
    before INTEGER NOT NULL,
    after INTEGER NOT NULL,
    undone INTEGER NOT NULL DEFAULT 0,
    doing TEXT"
    };
}
pub(crate) use entry_columns;

const ENTRIES: &str = concat!(
    "
CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ",
    entry_columns!(),
    "
);
CREATE INDEX IF NOT EXISTS entries_by_path ON entries (path, id);
CREATE INDEX IF NOT EXISTS versions_by_path ON versions (path);
"
);

/// A crabsim file's versions, whose texts are its `contents`, kept once with the file they are of.
const VERSIONS_IN_FILE: &str = "
CREATE TABLE versions (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, hash TEXT NOT NULL, content INTEGER NOT NULL);
CREATE INDEX versions_by_content ON versions (content);
";

/// Makes the history's tables in a crabsim file.
pub(crate) fn make_tables(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(VERSIONS_IN_FILE)?;
    connection.execute_batch(ENTRIES)
}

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

/// The files a step of undo or redo changes, by their keys: the stepped file, and others with it,
/// such as a model's draft of a library.
pub(crate) trait Files {
    /// The file's text now, if it can be read.
    fn read(&self, key: &str) -> Option<String>;
    /// Saves the stepped file. If it can't be, everything saved in this step is put back.
    fn save(&self, key: &str, text: &str) -> Result<(), OperationError>;
    /// Saves another file changed with it, as `save`: an empty text is of a file that isn't there.
    fn save_other(&self, key: &str, text: &str) -> Result<(), OperationError>;
}

/// The history, open for one use: in a models folder a database of its own, in a crabsim file among
/// its tables.
pub(crate) struct History<'a> {
    connection: &'a Connection,
    /// The crabsim file it is in, which keeps its texts.
    file: Option<&'a CrabsimFile>,
}

fn failed(error: rusqlite::Error) -> OperationError {
    OperationError::run_error(format!("the change history: {error}"))
}

/// Opens the history of a models folder.
pub(crate) fn open(crabsim_folder: &Path) -> Result<Connection, OperationError> {
    std::fs::create_dir_all(crabsim_folder).map_err(|error| OperationError::run_error(format!("the change history's folder can't be made: {error}")))?;
    let connection = Connection::open(crabsim_folder.join(HISTORY_FILE)).map_err(failed)?;
    connection.busy_timeout(Duration::from_secs(10)).map_err(failed)?;
    connection.pragma_update(None, "journal_mode", "WAL").map_err(failed)?;
    connection.execute_batch(&format!("{VERSIONS}{ENTRIES}")).map_err(failed)?;
    // A history begun before entries kept what their agent was doing (spec issue 353, PR E7).
    // Two processes may add it at once: the second finds it there.
    let has = |connection: &Connection| connection.query_row("SELECT count(*) FROM pragma_table_info('entries') WHERE name = 'doing'", [], |row| row.get::<_, bool>(0)).map_err(failed);
    if !has(&connection)?
        && let Err(error) = connection.execute_batch("ALTER TABLE entries ADD COLUMN doing TEXT")
        && !has(&connection)?
    {
        return Err(failed(error));
    }
    Ok(connection)
}

impl History<'_> {
    /// The version the history ends at, with its hash: the text after its newest change still in
    /// effect, or before its oldest undone one when all are undone.
    fn head(&self, path: &str) -> rusqlite::Result<Option<(i64, String)>> {
        let read = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
        let applied = self.connection
            .query_row(
                "SELECT v.id, v.hash FROM entries e JOIN versions v ON v.id = e.after WHERE e.path = ?1 AND e.undone = 0 ORDER BY e.id DESC LIMIT 1",
                [path],
                read,
            )
            .optional()?;
        if applied.is_some() {
            return Ok(applied);
        }
        self.connection
            .query_row(
                "SELECT v.id, v.hash FROM entries e JOIN versions v ON v.id = e.before WHERE e.path = ?1 AND e.undone = 1 ORDER BY e.id ASC LIMIT 1",
                [path],
                read,
            )
            .optional()
    }

    /// The hash of the text the history ends at.
    fn head_hash(&self, path: &str) -> rusqlite::Result<Option<String>> {
        Ok(self.head(path)?.map(|(_, hash)| hash))
    }

    /// Before anything of the history of `path` changes, or of its versions.
    fn before_change(&self, path: &str) -> rusqlite::Result<()> {
        self.file.map_or(Ok(()), |_| crate::unsaved::before_history(self.connection, path))
    }

    fn clear(&self, path: &str) -> rusqlite::Result<()> {
        self.before_change(path)?;
        self.connection.execute("DELETE FROM entries WHERE path = ?1", [path])?;
        self.prune(path)
    }

    /// Removes the texts no entry points at any more.
    fn prune(&self, path: &str) -> rusqlite::Result<()> {
        let unused = "FROM versions WHERE path = ?1 AND id NOT IN (SELECT before FROM entries WHERE path = ?1 UNION SELECT after FROM entries WHERE path = ?1)";
        let contents: Vec<i64> = match self.file {
            Some(_) => self.connection.prepare(&format!("SELECT content {unused}"))?.query_map([path], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?,
            None => Vec::new(),
        };
        self.connection.prepare(&format!("DELETE {unused}"))?.execute([path])?;
        match contents.is_empty() {
            true => Ok(()),
            false => crate::crabsim_file::release(self.connection, contents),
        }
    }

    fn insert_version(&self, path: &str, text: &str) -> rusqlite::Result<i64> {
        let hash = crate::edit::hash(text);
        match self.file {
            Some(file) => {
                let content = file.keep_content(self.connection, text.as_bytes(), None)?;
                self.connection.execute("INSERT INTO versions (path, hash, content) VALUES (?1, ?2, ?3)", (path, hash, content))?
            }
            None => self.connection.execute("INSERT INTO versions (path, hash, text) VALUES (?1, ?2, ?3)", (path, hash, text))?,
        };
        Ok(self.connection.last_insert_rowid())
    }

    /// The hash and the text of the version numbered `id`.
    fn version(&self, id: i64) -> rusqlite::Result<(String, String)> {
        let Some(file) = self.file else {
            return self.connection.query_row("SELECT hash, text FROM versions WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?)));
        };
        let (hash, content) = self.connection.query_row("SELECT hash, content FROM versions WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get::<_, i64>(1)?)))?;
        let broken = |error: Box<dyn std::error::Error + Send + Sync>| rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Blob, error);
        let text = file.content(self.connection, content).map_err(|error| broken(error.into()))?;
        Ok((hash, String::from_utf8(text.to_vec()).map_err(|error| broken(error.into()))?))
    }

    /// How many bytes the versions of `path` take: in a crabsim file compressed.
    fn size(&self, path: &str) -> rusqlite::Result<i64> {
        let sum = match self.file {
            Some(_) => "SELECT COALESCE(SUM(OCTET_LENGTH(c.packed)), 0) FROM versions v JOIN contents c ON c.id = v.content WHERE v.path = ?1",
            None => "SELECT COALESCE(SUM(OCTET_LENGTH(text)), 0) FROM versions WHERE path = ?1",
        };
        self.connection.prepare(sum)?.query_row([path], |row| row.get(0))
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
        let id = self.connection.query_row("SELECT id FROM versions WHERE path = ?1 AND hash = ?2 ORDER BY id DESC LIMIT 1", (path, hash), |row| row.get(0)).optional()?;
        id.map(|id| Ok(self.version(id)?.1)).transpose()
    }

    /// Forgets a file's history, such as when the file is deleted.
    pub(crate) fn forget(&self, path: &str) -> rusqlite::Result<()> {
        self.clear(path)
    }

    /// Keeps a change to `path` as its newest entry, dropping what could be redone, and the
    /// oldest entries past `changes` entries or `bytes` of text. A change that changed nothing
    /// isn't kept. Gives the entry's group: `group`, or its own number to start one.
    fn append(&self, path: &str, change: &Change<'_>, by: &By<'_>, group: Option<i64>, changes: usize, bytes: u64) -> rusqlite::Result<Option<i64>> {
        self.append_in(path, change, by, group, (changes, bytes), false)
    }

    /// Keeps changes to several files as one step (spec issue 353, PR E6): a model file and its
    /// draft of a library. The first, the model file's, is kept even when its text didn't change,
    /// so undoing the model's step finds the others. Gives the step's group.
    fn append_together(&self, parts: &[(&str, &Change<'_>)], by: &By<'_>, group: Option<i64>, changes: usize, bytes: u64) -> rusqlite::Result<Option<i64>> {
        let mut group = group;
        for (place, (path, change)) in parts.iter().enumerate() {
            let kept = self.append_in(path, change, by, group, (changes, bytes), place == 0)?;
            group = group.or(kept);
        }
        Ok(group)
    }

    /// `append`, `unchanged_too` keeping a change that left the text as it was.
    fn append_in(&self, path: &str, change: &Change<'_>, by: &By<'_>, group: Option<i64>, (changes, bytes): (usize, u64), unchanged_too: bool) -> rusqlite::Result<Option<i64>> {
        self.before_change(path)?;
        let head = self.head(path)?;
        let after_hash = crate::edit::hash(change.after);
        let before = match (&change.before, head) {
            (Before::Text(text), Some((version, hash))) if hash == crate::edit::hash(text) => Some((version, hash)),
            (Before::Head(expected), Some((version, hash))) if hash == *expected => Some((version, hash)),
            (before, head) => {
                // The history doesn't end at this text, or there is none: it starts afresh.
                if head.is_some() {
                    self.clear(path)?;
                }
                match before {
                    Before::Text(text) => Some((self.insert_version(path, text)?, crate::edit::hash(text))),
                    Before::Head(_) => None,
                }
            }
        };
        let Some((before, before_hash)) = before.filter(|(_, hash)| unchanged_too || *hash != after_hash) else {
            self.prune(path)?;
            return Ok(None);
        };
        self.connection.execute("DELETE FROM entries WHERE path = ?1 AND undone = 1", [path])?;
        // A text that didn't change is kept once.
        let after = if before_hash == after_hash { before } else { self.insert_version(path, change.after)? };
        self.connection.execute(
            "INSERT INTO entries (path, at, author, process, kind, wording, grp, before, after, doing) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9)",
            (path, by.at as i64, by.author, by.process, change.kind.name(), &change.wording, before, after, by.doing),
        )?;
        let id = self.connection.last_insert_rowid();
        let group = group.unwrap_or(id);
        self.connection.execute("UPDATE entries SET grp = ?1 WHERE id = ?2", (group, id))?;
        loop {
            self.prune(path)?;
            let count: i64 = self.connection.query_row("SELECT COUNT(*) FROM entries WHERE path = ?1", [path], |row| row.get(0))?;
            let size = self.size(path)?;
            if count <= 1 || (count as usize <= changes && size as u64 <= bytes) {
                break;
            }
            self.connection.execute("DELETE FROM entries WHERE id = (SELECT MIN(id) FROM entries WHERE path = ?1)", [path])?;
        }
        if let Some(file) = self.file {
            crate::unsaved::count(self.connection, 1, Some(group))?;
            file.counted();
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
    /// new text, and `files` saves it.
    /// A step that changed other files too, a model's draft of a library with it (spec issue
    /// 353, PR E6), puts them back too, refused if one isn't as the step left it. All of it
    /// happens or none. The inner error is a refusal that dropped a history not of this file any
    /// more, which is kept.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step(
        &self,
        way: Way,
        path: &str,
        steps: usize,
        agent: Option<&str>,
        current: &str,
        check: impl FnOnce(&str) -> Result<(), OperationError>,
        files: &dyn Files,
    ) -> Result<Result<Stepped, OperationError>, OperationError> {
        let nothing = |what: &str| OperationError::new(ErrorKind::NothingToUndo, what.to_string());
        match self.head(path).map_err(failed)? {
            None => return Err(nothing(if way == Way::Undo { "there is nothing to undo: this model file's history is empty" } else { "there is nothing to redo" })),
            Some((_, hash)) if hash != crate::edit::hash(current) => {
                self.clear(path).map_err(failed)?;
                return Ok(Err(nothing("this model file's history didn't match the file any more, so it was dropped: there is nothing to undo")));
            }
            Some(_) => {}
        }
        // The entries a step could take, nearest first: the newest in effect, or the oldest undone.
        let (undone, order) = if way == Way::Undo { (0, "DESC") } else { (1, "ASC") };
        let candidates = {
            let mut statement = self.connection.prepare(&format!("SELECT {COLUMNS} FROM entries WHERE path = ?1 AND undone = ?2 ORDER BY id {order}")).map_err(failed)?;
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
        let (_, text) = self.version(version).map_err(failed)?;
        // The other files the steps changed, each with the text it must have now and the one it
        // gets: undone, after its latest entry and before its earliest; redone, the other way.
        let mut groups: Vec<i64> = taken.iter().map(|entry| entry.group).collect();
        groups.dedup();
        let mut rows: Vec<(String, i64, i64, i64)> = Vec::new();
        for group in groups {
            let mut statement = self.connection.prepare("SELECT path, id, before, after FROM entries WHERE grp = ?1 AND path != ?2 AND undone = ?3").map_err(failed)?;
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
        let mut putting = Vec::new();
        for (other, now, gets, _) in &also {
            let (expected, _) = self.version(*now).map_err(failed)?;
            if files.read(other).map(|text| crate::edit::hash(&text)) != Some(expected) {
                let what = if way == Way::Undo { "undone" } else { "redone" };
                return Err(OperationError::new(ErrorKind::ChangedOutside, format!("`{other}`, which this step changed too, changed since, so the step can't be {what}")));
            }
            putting.push((other, self.version(*gets).map_err(failed)?.1));
        }
        for changed in std::iter::once(path).chain(also.iter().map(|(other, ..)| other.as_str())) {
            self.before_change(changed).map_err(failed)?;
        }
        for entry in &taken {
            self.connection.execute("UPDATE entries SET undone = ?1 WHERE id = ?2", (i64::from(way == Way::Undo), entry.id)).map_err(failed)?;
        }
        for (_, _, _, ids) in &also {
            for id in ids {
                self.connection.execute("UPDATE entries SET undone = ?1 WHERE id = ?2", (i64::from(way == Way::Undo), id)).map_err(failed)?;
            }
        }
        if let Some(file) = self.file {
            for step in taken.chunk_by(|a, b| a.group == b.group) {
                crate::unsaved::count_step(self.connection, step[0].id, way == Way::Undo).map_err(failed)?;
            }
            file.counted();
        }
        check(&text)?;
        // The file itself goes last, so where another can't be written it was never touched.
        for (other, text) in putting {
            files.save_other(other, &text)?;
        }
        files.save(path, &text)?;
        Ok(Ok(Stepped { entries: taken, text, stopped }))
    }
}

impl Catalogue {
    /// Reads the change history, opened on first use.
    fn read_history<T>(&self, read: impl FnOnce(&History<'_>) -> rusqlite::Result<T>) -> Result<T, OperationError> {
        match self.folder().file() {
            Some(file) => file.with(|connection| read(&History { connection, file: Some(file) })).map_err(failed),
            None => self.in_own_database(|connection| read(&History { connection, file: None }).map_err(failed)),
        }
    }

    /// Changes the change history by `work`, all of it or none: in a crabsim file as part of the
    /// step that is open. `taken_back` has the say on an error once `work` is done.
    pub(crate) fn change_history<T>(&self, work: impl FnOnce(&History<'_>) -> Result<T, OperationError>, taken_back: impl FnOnce(OperationError) -> OperationError) -> Result<T, OperationError> {
        match self.folder().file() {
            Some(file) => file.change(|connection| work(&History { connection, file: Some(file) })),
            None => self.in_own_database(|connection| {
                let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate).map_err(failed)?;
                let done = work(&History { connection: &transaction, file: None })?;
                transaction.commit().map_err(|error| taken_back(failed(error)))?;
                Ok(done)
            }),
        }
    }

    fn in_own_database<T>(&self, with: impl FnOnce(&Connection) -> Result<T, OperationError>) -> Result<T, OperationError> {
        let mut history = self.history.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if history.is_none() {
            *history = Some(open(&self.folder().crabsim_folder())?);
        }
        with(history.as_ref().expect("opened above"))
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

/// What the answer to a change to `path` says when it wasn't `kept` in the history, for the user
/// or agent to know. The next undo finds a history that doesn't end at the file's text and drops
/// it, so the changes before it can't be undone either.
fn unkept(path: &str, kept: Result<(), OperationError>) -> Option<String> {
    let error = kept.err()?;
    log::warn!("a change to `{path}` wasn't kept in its history: {error}");
    Some(format!("the change to `{path}` is saved, but it can't be undone, nor can those before it, since it couldn't be kept in the change history: {}", error.message))
}

/// Keeps a change to the model file at `path`, already saved, in its history, made by whoever
/// holds `editing`. A history that can't be written never fails the change: why it can't be
/// undone, then, for its answer to say.
pub(crate) fn keep(catalogue: &Catalogue, editing: &Editing, path: &str, change: Change<'_>) -> Option<String> {
    let kept = (|| -> Result<(), OperationError> {
        let key = crate::editing::key_of(catalogue, path)?;
        let (author, process) = editing.author();
        let doing = editing.activity(&key);
        let by = By { author: &author, process: process.as_deref(), doing: doing.as_deref(), at: editing.now() };
        let mut group = catalogue.group.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let open = group.is_some();
        let joined = (*group).flatten();
        let (changes, bytes) = catalogue.history_limits;
        let started = catalogue.change_history(|history| history.append(&key, &change, &by, joined, changes, bytes).map_err(failed), |error| error)?;
        if open && joined.is_none() {
            *group = Some(started);
        }
        Ok(())
    })();
    unkept(path, kept)
}

/// Keeps changes to the model file at `path` and to other files, by their keys, already saved, as
/// one step in its history, made by whoever holds `editing` (spec issue 353, PR E6): a class
/// changed in the model's draft of a library and carried into the model. Undoing the model's step
/// puts them all back. Never fails, giving why it can't be undone, as `keep`.
pub(crate) fn keep_together(catalogue: &Catalogue, editing: &Editing, path: &str, change: Change<'_>, others: &[(String, Change<'_>)]) -> Option<String> {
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
        let started = catalogue.change_history(|history| history.append_together(&parts, &by, joined, changes, bytes).map_err(failed), |error| error)?;
        if open && joined.is_none() {
            *group = Some(started);
        }
        Ok(())
    })();
    unkept(path, kept)
}

/// Keeps a change crabsim made itself to the model file at `key`, such as reading in phase 4's
/// code as libraries (ADR 0040), authored by crabsim. Logged, never failing.
pub(crate) fn keep_by_crabsim(catalogue: &Catalogue, key: &str, at: u64, change: Change<'_>) {
    let (changes, bytes) = catalogue.history_limits;
    let by = By { author: "crabsim", process: None, doing: None, at };
    if let Err(error) = catalogue.change_history(|history| history.append(key, &change, &by, None, changes, bytes).map_err(failed), |error| error) {
        log::warn!("crabsim's change to `{key}` wasn't kept in its history: {error}");
    }
}

/// The newest change to the model file at `path` still in effect, by its number.
pub(crate) fn newest(catalogue: &Catalogue, path: &str) -> Option<i64> {
    let key = crate::editing::key_of(catalogue, path).ok()?;
    catalogue.read_history(|history| history.newest(&key)).ok().flatten()
}

/// The changes to the model file at `path` in effect after the one numbered `after`, answers to
/// requests left out: the oldest of them and how many.
pub(crate) fn since(catalogue: &Catalogue, path: &str, after: Option<i64>) -> (Option<i64>, u32) {
    let Ok(key) = crate::editing::key_of(catalogue, path) else { return (None, 0) };
    catalogue.read_history(|history| history.since(&key, after)).unwrap_or((None, 0))
}

/// The text of the model file at `path` with this hash, if its history keeps it.
pub(crate) fn text_with(catalogue: &Catalogue, path: &str, hash: &str) -> Option<String> {
    let key = crate::editing::key_of(catalogue, path).ok()?;
    catalogue.read_history(|history| history.text_with(&key, hash)).ok().flatten()
}

/// Keeps a change to a model's code file at `key` (its path in the models folder, spec issue 156,
/// PR 3b), as `keep` does a model file's.
pub(crate) fn keep_at(catalogue: &Catalogue, editing: &Editing, key: &str, change: Change<'_>) -> Option<String> {
    let kept = (|| -> Result<(), OperationError> {
        let (author, process) = editing.author();
        let by = By { author: &author, process: process.as_deref(), doing: None, at: editing.now() };
        let (changes, bytes) = catalogue.history_limits;
        catalogue.change_history(|history| history.append(key, &change, &by, None, changes, bytes).map_err(failed), |error| error)?;
        Ok(())
    })();
    unkept(key, kept)
}

/// Whether the history of the file at `key` ends with the file gone, as a library draft's
/// `library.json` does once the draft was thrown away or published.
pub(crate) fn ends_gone(catalogue: &Catalogue, key: &str) -> bool {
    let head = catalogue.read_history(|history| history.head_hash(key)).ok().flatten();
    head.is_some_and(|hash| hash == crate::edit::hash(""))
}

/// Forgets the history of a model's code file at `key`, which is new, or of a library draft's file,
/// which goes with its model.
pub(crate) fn forget_at(catalogue: &Catalogue, key: &str) {
    if let Err(error) = catalogue.change_history(|history| history.forget(key).map_err(failed), |error| error) {
        log::warn!("the history of `{key}` wasn't dropped: {error}");
    }
}

/// Forgets the history of the model file at `path`, which was deleted or is new.
pub(crate) fn forget(catalogue: &Catalogue, path: &str) {
    let forgotten = crate::editing::key_of(catalogue, path).and_then(|key| catalogue.change_history(|history| history.forget(&key).map_err(failed), |error| error));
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
        let (rows, more) = catalogue.read_history(|history| history.list(&key, limit))?;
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
    let mut opened = crate::step::open(catalogue, &input.path, Purpose::Step, Opening::default())?;
    opened.text()?;
    let stepped = opened.step(way, steps)?;
    let (_, agent) = opened.editing.author();
    Ok((stepped.entries.iter().map(|row| row.stepped_view(agent.as_deref())).collect(), crate::edit::hash(&stepped.text), stepped.stopped))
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
