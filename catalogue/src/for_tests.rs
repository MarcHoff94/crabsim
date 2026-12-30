//! What the tests of every crate do to a crabsim file behind the operations' backs: put a file into it
//! as it is, such as a model no operation would write, and look at one. Nothing else uses it.

use crate::crabsim_file::{work_folder, CrabsimFile};
use crate::sharing::{copy_sequence, copy_table};
use crate::store::Store;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The crabsim file at `file`, for whoever's crabsim home is `home`.
fn open(file: &Path, home: &Path) -> Arc<CrabsimFile> {
    let opened = CrabsimFile::open(file, home).unwrap_or_else(|error| panic!("{} can't be opened: {error}", file.display()));
    assert!(opened.looking().is_none(), "{} is only looked at", file.display());
    opened
}

/// Puts `bytes` into the crabsim file at `file` under `path`, in place of what is there.
pub fn put(file: &Path, home: &Path, path: &str, bytes: &[u8]) {
    open(file, home).put(path, bytes, false).unwrap_or_else(|error| panic!("{path} can't be put into the file: {error}"));
}

/// Takes the file or folder called `path` out of the crabsim file at `file`.
pub fn remove(file: &Path, home: &Path, path: &str) {
    open(file, home).remove(path).unwrap_or_else(|error| panic!("{path} can't be taken out of the file: {error}"));
}

/// What the crabsim file at `file` holds under `path`, if it holds a file there.
pub fn read(file: &Path, home: &Path, path: &str) -> Option<Vec<u8>> {
    open(file, home).read(path).ok()
}

/// The paths of every file in the folder called `folder`, or in the whole crabsim file for `""`.
pub fn all_in(file: &Path, home: &Path, folder: &str) -> Vec<String> {
    let mut all = open(file, home).all_in(folder).unwrap_or_else(|error| panic!("{folder} can't be listed: {error}"));
    all.sort();
    all
}

/// crabsim's own folder for the crabsim file at `file` in its `home`.
pub fn work(file: &Path, home: &Path) -> PathBuf {
    work_folder(home, &std::fs::canonicalize(file).expect("the crabsim file is there"))
}

/// Writes what the crabsim file at `file` holds into `folder` as a crabsim of before crabsim files
/// left it there: its files with their results, their undo history and what runs wrote in `.crabsim`.
pub fn leave_as_a_folder(file: &Path, home: &Path, folder: &Path) {
    let opened = open(file, home);
    let contents: Vec<(String, Vec<u8>)> = opened.all_in("").unwrap().into_iter().map(|path| (path.clone(), opened.read(&path).unwrap())).collect();
    crate::contents::write_into(folder, &contents).unwrap();
    let own = folder.join(crate::project::CRABSIM_FOLDER);
    let connection = opened.database().connect().unwrap();
    let store = Store::open(&own).unwrap();
    let into = store.connection();
    let tables: Vec<String> = into.prepare("SELECT name FROM sqlite_schema WHERE type = 'table'").unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    for table in tables {
        into.execute(&format!("DELETE FROM {table}"), []).unwrap();
        copy_table(&connection, into, &table, "1").unwrap();
    }
    let history = crate::history::open_old(&own).unwrap();
    copy_table(&connection, &history, "entries", "1").unwrap();
    let mut versions = connection.prepare("SELECT id, path, hash, content FROM versions").unwrap();
    let mut rows = versions.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let text = String::from_utf8(opened.content(&connection, row.get(3).unwrap()).unwrap().to_vec()).unwrap();
        history.execute("INSERT INTO versions (id, path, hash, text) VALUES (?1, ?2, ?3, ?4)", (row.get::<_, i64>(0).unwrap(), row.get::<_, String>(1).unwrap(), row.get::<_, String>(2).unwrap(), text)).unwrap();
    }
    for table in ["versions", "entries"] {
        copy_sequence(&connection, &history, table).unwrap();
    }
    // All of it in the two files themselves, however they are copied.
    for database in [into, &history] {
        database.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
    }
}
