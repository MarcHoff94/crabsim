//! The safety copies of a crabsim file (ADR 0049, spec issue 478 F4): each time it is opened, its
//! models, code, libraries and layouts, without results and history, are copied into its work
//! folder on this computer, each copy a crabsim file of its own, and the last [`KEPT`] stay. They
//! are for a file that can't be read any more, whose refusal names the newest.

use crate::crabsim_file::{broken, copy_rows, fill_new, work_folder, Database, FILE_EXTENSION};
use rusqlite::Connection;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How many copies stay.
const KEPT: usize = 5;

/// Files are opened again and again by the CLI and by agents: one copy in so long is enough, so
/// the last ones reach back further than a minute's work.
const APART: Duration = Duration::from_secs(600);

const FOLDER: &str = "safety-copies";

/// Of `files`, all but crabsim's own: the library drafts kept for undo, and what is kept of CSV
/// files (`crabsim_file::CSV_KEPT`), which lie beside the file, may be large, and are kept again
/// when code reads them.
const NOT_CRABSIMS: &str = "path NOT LIKE '.crabsim/%'";

/// A copy crabsim kept of a file's models, code, libraries and layouts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyCopy {
    /// A crabsim file, to be copied before it is worked on.
    pub path: PathBuf,
    pub made: SystemTime,
}

/// The copies kept of the crabsim file at `path`, there or not, in crabsim's `home`, newest first.
pub fn safety_copies(path: &Path, home: &Path) -> Vec<SafetyCopy> {
    in_folder(&work_folder(home, &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())))
}

/// The copies in a file's `work` folder, newest first.
pub(crate) fn in_folder(work: &Path) -> Vec<SafetyCopy> {
    let entries = std::fs::read_dir(work.join(FOLDER)).into_iter().flatten().flatten();
    let mut copies: Vec<SafetyCopy> = entries
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == FILE_EXTENSION))
        .filter_map(|entry| Some(SafetyCopy { path: entry.path(), made: entry.metadata().ok()?.modified().ok()? }))
        .collect();
    // Their names begin with their time.
    copies.sort_by(|a, b| b.path.file_name().cmp(&a.path.file_name()));
    copies
}

/// Copies what `database` holds into its `work` folder, unless the newest copy holds the same or is
/// too young. What goes wrong is only logged: a damaged file must not push out its good copies.
pub(crate) fn make(database: &Database, work: &Path) {
    if let Err(error) = made(database, work) {
        log::warn!("no safety copy of {} was made: {error}", database.path().display());
    }
}

fn made(database: &Database, work: &Path) -> io::Result<()> {
    let copies = in_folder(work);
    if copies.first().is_some_and(|newest| newest.made.elapsed().is_ok_and(|age| age < APART)) {
        return Ok(());
    }
    let connection = database.connect().map_err(broken)?;
    // One moment of the file, however long the copying takes.
    connection.execute_batch("BEGIN").map_err(broken)?;
    let Some(content) = what_it_holds(&connection).map_err(broken)? else { return Ok(()) };
    let same = |copy: &SafetyCopy| copy.path.file_stem().is_some_and(|name| name.to_string_lossy().ends_with(&content));
    if copies.first().is_some_and(same) {
        return Ok(());
    }
    let folder = work.join(FOLDER);
    std::fs::create_dir_all(&folder)?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
    let name = format!("{}-{content}", crate::editing::iso(now).replace(':', ""));
    let partial = folder.join(format!("{name}-{}.partial", std::process::id()));
    std::fs::write(&partial, "")?;
    let copied = fill_new(&partial, |into| copy(&connection, into)).map_err(broken).and_then(|()| std::fs::rename(&partial, folder.join(format!("{name}.{FILE_EXTENSION}"))));
    if copied.is_err() {
        let _ = std::fs::remove_file(&partial);
        return copied;
    }
    for old in in_folder(work).into_iter().skip(KEPT) {
        let _ = std::fs::remove_file(old.path);
    }
    Ok(())
}

/// A short name for the files and their contents, by which two copies are the same. None for a file
/// that holds nothing yet.
fn what_it_holds(connection: &Connection) -> rusqlite::Result<Option<String>> {
    let mut statement = connection.prepare(&format!("SELECT f.path, c.hash FROM files f JOIN contents c ON c.id = f.content WHERE {NOT_CRABSIMS} ORDER BY f.path"))?;
    let mut rows = statement.query([])?;
    let mut all = String::new();
    while let Some(row) = rows.next()? {
        all.push_str(row.get_ref(0)?.as_str()?);
        all.push('\n');
        all.push_str(row.get_ref(1)?.as_str()?);
        all.push('\n');
    }
    Ok((!all.is_empty()).then(|| crate::edit::hash(&all)[..12].to_string()))
}

/// Copies the files of the tree with their contents, but nothing of their history: no version of
/// one, nor what crabsim keeps for itself.
pub(crate) fn copy(from: &Connection, into: &Connection) -> rusqlite::Result<()> {
    let files = format!("FROM files WHERE {NOT_CRABSIMS}");
    copy_rows(from, &format!("SELECT path, content, changed {files}"), into, "INSERT INTO files (path, content, changed) VALUES (?1, ?2, ?3)")?;
    copy_rows(from, &format!("SELECT id, hash, size, packed FROM contents WHERE id IN (SELECT content {files})"), into, "INSERT INTO contents (id, hash, size, packed) VALUES (?1, ?2, ?3, ?4)")
}
