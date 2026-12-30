//! The crabsim file (ADR 0049, spec issue 478 F4): one SQLite file, `Seat line.crabsim`, holding
//! the project's tree of models, code, libraries and layouts, with every model's history and the results.
//!
//! Each content is kept once, compressed, by its hash: a file of the tree and the versions of its
//! history name it. What one step changes is one transaction with its history ([`Step`]), so a file
//! holds the old step or the new one, whatever happens. SQLite writes through its log (WAL), whose
//! content moves into the file with each save, so the file is whole between saves; on a network
//! drive, where that can't be, through its older journal.
//!
//! Outside it, in a work folder of its own in crabsim's home, lies what belongs to this computer:
//! claims, process locks, code unpacked to be built, agents' drafts and pictures, and the safety
//! copies (`safety_copies.rs`). Beside it lies a small lock file while it is open (`file_lock.rs`).
//!
//! A file may come from a stranger: its tables must be exactly crabsim's own, so nothing in it is
//! run by SQLite, and no trigger or view.

use crate::contents::Contents;
use crate::error::{ErrorKind, OperationError};
use crate::file_lock::{Beside, Holder, Taking};
use crate::process::ProcessLock;
use crate::store::TABLES_VERSION;
use crate::unseen::{is_code, As, Seen};
use crate::unsaved::When;
use crabsim_model::{FileTree, Stamp};
use parking_lot::{ReentrantMutex, ReentrantMutexGuard};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What a crabsim file's name ends in.
pub const FILE_EXTENSION: &str = "crabsim";

/// Where a newer crabsim is got.
const RELEASES: &str = "https://github.com/MarcHoff94/crabsim/releases";

/// SQLite's `application_id` of a crabsim file: `crab`.
const APPLICATION_ID: i32 = 0x6372_6162;

/// The format's version, in SQLite's `user_version`. Whoever changes a table in the file, the
/// results' among them, raises it and converts the older files at their first change, after a
/// safety copy (ADR 0049).
const FILE_VERSION: i64 = 1;
const _: () = assert!(TABLES_VERSION == 18, "the results' tables are in crabsim files too: raise FILE_VERSION with them");

/// The first crabsim that reads this format, which an older one names when it refuses the file. Not
/// the version being built: raising `FILE_VERSION` asks for one here.
const NEEDS: &str = match FILE_VERSION {
    1 => "0.1.0",
    _ => panic!("say which crabsim is the first to read this version of the file"),
};

/// The tree. A path is one file whatever its capitals, as on Windows, so a file goes from any
/// computer to any other.
const TABLES: &str = "
CREATE TABLE about (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE contents (id INTEGER PRIMARY KEY, hash TEXT NOT NULL UNIQUE, size INTEGER NOT NULL, packed BLOB NOT NULL);
CREATE TABLE files (path TEXT PRIMARY KEY COLLATE NOCASE, content INTEGER NOT NULL, changed INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX files_by_content ON files (content);
";

/// The tables `query_results` may not read: a project's files and their history go through the
/// operations made for them.
pub(crate) const NOT_RESULTS: [&str; 11] = ["about", "contents", "files", "versions", "entries", "unsaved", "saved_files", "saved_histories", "saved_versions", "saved_entries", "saved_runs"];

/// Where crabsim keeps files of its own in the tree.
const OWN_FOLDER: &str = ".crabsim/";

/// How long a program waits for another that writes, asking every millisecond rather than as
/// SQLite does, after up to 100: a save waits no longer than it must.
const PATIENCE_MS: i32 = 10_000;

/// The largest content a file is read with, whatever it says of itself.
const LARGEST: u64 = 1 << 30;

/// How many bytes of contents are kept as last read or written, so a large model isn't unpacked
/// for every operation.
const REMEMBERED: usize = 32 << 20;

// ---------- Opening ----------

/// An open crabsim file.
pub(crate) struct CrabsimFile {
    /// Where it is, canonical.
    path: PathBuf,
    database: Database,
    /// Whoever can't write it looks at a copy, which goes with this.
    looking: Option<Looking>,
    when: Option<When>,
    /// Reads, seeing what is saved.
    reading: Mutex<Connection>,
    /// Writes, one step at a time.
    writing: ReentrantMutex<Writing>,
    remembered: Mutex<Vec<(String, Arc<Vec<u8>>)>>,
    /// The hash of what each content really is, by its id and the hash the file states.
    real_hashes: Mutex<HashMap<(i64, String), String>>,
    /// What was seen on this computer, of this file and others.
    seen: Seen,
    /// crabsim's folder for it on this computer.
    work: PathBuf,
    /// The thread making the safety copy.
    copying: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Writes the readable folder after saves.
    readable: crate::readable_folder::Writer,
    /// After the connections, so the file is closed before anyone else may take it.
    _copy: Option<LookedAt>,
    _beside: Option<Beside>,
}

/// Why a crabsim file is only looked at: runs work, but nothing is kept, and nothing in it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Looking {
    /// Someone else has it open: their computer and name, as their crabsim says.
    OpenElsewhere { computer: String, user: String },
    /// It, or its folder, can't be written.
    ReadOnly,
}

impl std::fmt::Display for Looking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Looking::OpenElsewhere { computer, user } => write!(f, "{user} has it open on {computer}"),
            Looking::ReadOnly => write!(f, "it can't be written here"),
        }
    }
}

impl Looking {
    /// What to tell whoever opened it.
    pub fn notice(&self) -> String {
        self.refusal("nothing in it can be changed")
    }

    /// That `what` can't be done to the file, and what can.
    pub(crate) fn refusal(&self, what: &str) -> String {
        format!("this crabsim file is open to look at only, since {self}, so {what}. Runs work, but aren't kept: to change it, work on a copy of the file")
    }
}

/// The SQLite file, and how it is written.
#[derive(Debug, Clone)]
pub(crate) struct Database {
    path: PathBuf,
    /// Through the older journal, for a network drive.
    older_journal: bool,
}

/// The copy of a file that is only looked at, gone with it.
struct LookedAt {
    folder: PathBuf,
    _process: ProcessLock,
}

impl Drop for LookedAt {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// The folder in a file's work folder with the copies being looked at, one for each process.
const LOOKING_FOLDER: &str = "looking";

/// The folder in it where code is unpacked to be built.
const UNPACKED_FOLDER: &str = "unpacked";

/// The folder in a crabsim file with what code last read of each CSV file beside it, by the CSV
/// file's own path, for a computer without that file (spec issue 478 F7).
pub(crate) const CSV_KEPT: &str = ".crabsim/csv";

/// What SQLite says of a file that isn't one or is broken, as a refusal, naming the safety copies.
fn unreadable(path: &Path, work: &Path, why: &str) -> OperationError {
    let copies = crate::safety_copies::in_folder(work);
    let copies = match copies.first() {
        None => String::new(),
        Some(newest) => format!(". crabsim kept a copy of its models, code, libraries and layouts, without results: {}", plain(&newest.path)),
    };
    OperationError::new(ErrorKind::Damaged, format!("{} can't be read: {why}{copies}", plain(path)))
}

pub(crate) fn plain(path: &Path) -> String {
    crate::defaults::plain(path)
}

/// The words for a file cut short or changed at random, or for whatever else went wrong.
pub(crate) fn why(error: &rusqlite::Error) -> String {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => format!("it is damaged ({error})"),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => "another program kept it for 10 seconds".to_string(),
        Some(rusqlite::ErrorCode::DiskFull) => "the disk is full".to_string(),
        _ => error.to_string(),
    }
}

/// Whether the drive `path`, a canonical one, lies on is another computer's, where SQLite's log
/// can't be shared.
fn on_network(path: &Path) -> bool {
    if cfg!(windows) {
        // A drive letter given to a network drive is followed to its server too.
        let path = path.to_string_lossy();
        return path.starts_with(r"\\?\UNC\") || (path.starts_with(r"\\") && !path.starts_with(r"\\?\"));
    }
    let Ok(mounts) = std::fs::read_to_string("/proc/mounts") else { return false };
    let mounted = mounts.lines().filter_map(|line| {
        let mut parts = line.split(' ').skip(1);
        Some((parts.next()?.replace("\\040", " "), parts.next()?))
    });
    let nearest = mounted.filter(|(place, _)| path.starts_with(place)).max_by_key(|(place, _)| place.len());
    nearest.is_some_and(|(_, kind)| ["nfs", "nfs4", "cifs", "smb3", "smbfs", "9p", "fuse.sshfs"].contains(&kind))
}

impl Database {
    /// A connection to the file, which triggers, views and changes to its schema are off for.
    pub(crate) fn connect(&self) -> rusqlite::Result<Connection> {
        let mut connection = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        guard(&mut connection)?;
        let journal = if self.older_journal { "DELETE" } else { "WAL" };
        connection.query_row(&format!("PRAGMA journal_mode = {journal}"), [], |_| Ok(()))?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        // The log's content moves into the file with every save, as far as nobody still reads what
        // it replaces.
        connection.query_row("PRAGMA wal_autocheckpoint = 1", [], |_| Ok(()))?;
        Ok(connection)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Changes a file written through SQLite's log to the older journal, without sharing memory
    /// with other programs, which the log needs and a network drive can't.
    fn leave_log(&self) -> rusqlite::Result<()> {
        let mut connection = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        guard(&mut connection)?;
        connection.query_row("PRAGMA locking_mode = EXCLUSIVE", [], |_| Ok(()))?;
        connection.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))
    }
}

/// Has `connection` run nothing a stranger's file may hold, and wait for whoever writes.
pub(crate) fn guard(connection: &mut Connection) -> rusqlite::Result<()> {
    for (setting, on) in [
        (DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false),
        (DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
        (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true),
    ] {
        connection.set_db_config(setting, on)?;
    }
    connection.pragma_update(None, "cell_size_check", "ON")?;
    connection.busy_handler(Some(|tries| {
        std::thread::sleep(Duration::from_millis(1));
        tries < PATIENCE_MS
    }))
}

/// Every table and index of `connection`'s file, as the SQL that made it.
fn schema(connection: &Connection) -> rusqlite::Result<Vec<(String, String, String, Option<String>)>> {
    let mut statement = connection.prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
    rows.collect()
}

fn make_tables(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(TABLES)?;
    crate::history::make_tables(connection)?;
    crate::unsaved::make_tables(connection)?;
    connection.execute_batch(crate::store::TABLES)
}

/// crabsim's own schema.
pub(crate) fn own_schema() -> rusqlite::Result<Vec<(String, String, String, Option<String>)>> {
    let connection = Connection::open_in_memory()?;
    make_tables(&connection)?;
    schema(&connection)
}

/// The crabsim file a front-end's `--file` names, which is there. `models` is what a `--models` of
/// before named, a models folder (ADR 0049), which gets the way to a crabsim file.
pub fn project_file(file: Option<&Path>, models: Option<&Path>) -> Result<PathBuf, OperationError> {
    let of_folder = |folder: &Path| {
        let folder = plain(folder);
        OperationError::invalid_input(format!(
            "crabsim works on a crabsim file rather than a models folder: make one of {folder} with `crabsim new \"My project.{FILE_EXTENSION}\" --from \"{folder}\"`, which leaves the folder as it is, and give it with --file"
        ))
    };
    match (file, models) {
        (_, Some(models)) => Err(of_folder(models)),
        (Some(file), None) if file.is_dir() => Err(of_folder(file)),
        (Some(file), None) if !file.exists() => Err(OperationError::not_found(format!("there is no crabsim file {}: `crabsim new` makes one", plain(file)))),
        (Some(file), None) => Ok(file.to_path_buf()),
        (None, None) => Err(OperationError::invalid_input("give a crabsim file with --file")),
    }
}

/// Makes an empty crabsim file at `path`, refused if anything is there.
pub fn make_file(path: &Path) -> Result<(), OperationError> {
    if !is_crabsim_file(path) {
        return Err(OperationError::invalid_input(format!("{} isn't a name for a crabsim file: end it in .{FILE_EXTENSION}", plain(path))));
    }
    let failed = |why: String| OperationError::run_error(format!("{} can't be made: {why}", plain(path)));
    match std::fs::File::create_new(path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(OperationError::new(ErrorKind::AlreadyExists, format!("{} already exists: choose another name", plain(path)))),
        Err(error) => return Err(failed(error.to_string())),
    }
    fill_new(path, |_| Ok(())).map_err(|error| {
        let _ = std::fs::remove_file(path);
        failed(why(&error))
    })
}

/// Makes the empty file at `path` a crabsim file and has `fill` put into it what it begins with, in
/// the older journal, which leaves nothing beside it.
pub(crate) fn fill_new(path: &Path, fill: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> rusqlite::Result<()> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    connection.pragma_update(None, "application_id", APPLICATION_ID)?;
    connection.execute_batch("BEGIN IMMEDIATE")?;
    make_tables(&connection)?;
    connection.execute("INSERT INTO about (name, value) VALUES ('needs', ?1)", [NEEDS])?;
    connection.pragma_update(None, "user_version", FILE_VERSION)?;
    fill(&connection)?;
    connection.execute_batch("COMMIT")
}

/// Copies the rows `select` gives from one crabsim file into another by `insert`, which takes as
/// many values as a row has.
pub(crate) fn copy_rows(from: &Connection, select: &str, into: &Connection, insert: &str) -> rusqlite::Result<()> {
    let mut select = from.prepare(select)?;
    let columns = select.column_count();
    let mut rows = select.query([])?;
    let mut insert = into.prepare(insert)?;
    while let Some(row) = rows.next()? {
        for column in 0..columns {
            insert.raw_bind_parameter(column + 1, rusqlite::types::ToSqlOutput::Borrowed(row.get_ref(column)?))?;
        }
        insert.raw_execute()?;
    }
    Ok(())
}

/// Whether `path` is named as a crabsim file.
pub fn is_crabsim_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(FILE_EXTENSION))
}

/// crabsim's folder for the file at `path`, a canonical path, in its `home`: named as the file, so
/// a person finds it, and by the path's hash.
pub(crate) fn work_folder(home: &Path, path: &Path) -> PathBuf {
    let named: String = path.file_stem().unwrap_or_default().to_string_lossy().chars().take(24).map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' }).collect();
    home.join("files").join(format!("{named}-{}", &crate::edit::hash(&path.to_string_lossy())[..16]))
}

/// The first bytes of a file that tell what it is.
struct Header {
    /// It was last written through SQLite's log.
    log: bool,
}

/// Reads whether the file at `path` is a crabsim file at all, before SQLite opens it.
fn header(path: &Path) -> io::Result<Result<Header, &'static str>> {
    let mut bytes = [0u8; 100];
    let mut file = std::fs::File::open(path)?;
    if let Err(error) = file.read_exact(&mut bytes) {
        return if error.kind() == io::ErrorKind::UnexpectedEof { Ok(Err("it is cut short, or no crabsim file")) } else { Err(error) };
    }
    if !bytes.starts_with(b"SQLite format 3\0") || bytes[68..72] != APPLICATION_ID.to_be_bytes() {
        return Ok(Err("it is no crabsim file"));
    }
    Ok(Ok(Header { log: bytes[18] == 2 || bytes[19] == 2 }))
}

/// Copies the file at `from` as it stands between two saves to `to`, for someone who may not write
/// it, nor even beside it, which SQLite would have to. With it goes SQLite's log, which holds the
/// saves that aren't in the file yet: a program that still reads what was there before keeps them
/// out of it, and until they are all in it the file alone may be neither the old step nor the new.
fn copy_whole(from: &Path, to: &Path) -> io::Result<()> {
    let beside = |file: &Path, what: &str| PathBuf::from(format!("{}-{what}", file.display()));
    let (journal, log, log_copy) = (beside(from, "journal"), beside(from, "wal"), beside(to, "wal"));
    let stamp = || std::fs::metadata(from).and_then(|about| Ok((about.len(), about.modified()?)));
    let attempt = || -> io::Result<bool> {
        let before = stamp()?;
        let written = journal.exists();
        // The log first: what moves from it into the file meanwhile is then in both.
        match std::fs::copy(&log, &log_copy) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => std::fs::write(&log_copy, "")?,
            copied => drop(copied?),
        }
        std::fs::copy(from, to)?;
        // One that can't be written stays so when copied.
        for copy in [to, &log_copy] {
            let mut may = std::fs::metadata(copy)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            may.set_readonly(false);
            std::fs::set_permissions(copy, may)?;
        }
        Ok(!written && !journal.exists() && stamp()? == before && same_log(&log, &log_copy)?)
    };
    for tries in 0.. {
        match attempt() {
            Ok(true) => break,
            Ok(false) if tries == 19 => return Err(io::Error::other("it was written again and again meanwhile")),
            Err(error) if tries == 19 => return Err(error),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    Ok(())
}

/// Whether SQLite's log at `log` still holds what its `copy` does, where none is an empty one. Its
/// bytes tell: it is written over from its start, so its size stays, and Windows tells the time of a
/// file that is open late.
fn same_log(log: &Path, copy: &Path) -> io::Result<bool> {
    let mut copy = io::BufReader::new(std::fs::File::open(copy)?);
    let mut log = match std::fs::File::open(log) {
        Ok(log) => io::BufReader::new(log),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(copy.fill_buf()?.is_empty()),
        Err(error) => return Err(error),
    };
    loop {
        let (now, then) = (log.fill_buf()?, copy.fill_buf()?);
        let both = now.len().min(then.len());
        if now[..both] != then[..both] || (both == 0 && now.len() != then.len()) {
            return Ok(false);
        }
        if both == 0 {
            return Ok(true);
        }
        log.consume(both);
        copy.consume(both);
    }
}

impl CrabsimFile {
    /// Opens the crabsim file at `path`, with its work folder in crabsim's `home`. One that someone
    /// else has open, or that can't be written, is looked at. Refused, saying why, when it isn't a
    /// crabsim file, is damaged or needs a newer crabsim.
    pub(crate) fn open(path: &Path, home: &Path) -> Result<Arc<CrabsimFile>, OperationError> {
        CrabsimFile::open_as(path, home, None)
    }

    /// `open`, on a drive that is `network`'s if that is given.
    fn open_as(path: &Path, home: &Path, network: Option<bool>) -> Result<Arc<CrabsimFile>, OperationError> {
        let path = std::fs::canonicalize(path).map_err(|error| OperationError::not_found(format!("the crabsim file {} can't be opened: {error}", path.display())))?;
        let work = work_folder(home, &path);
        let broken = |why: &str| unreadable(&path, &work, why);
        let header = header(&path).map_err(|error| broken(&error.to_string()))?.map_err(broken)?;
        std::fs::create_dir_all(&work).map_err(|error| OperationError::run_error(format!("crabsim's folder for {} can't be made: {error}", plain(&path))))?;

        let may_write = std::fs::File::options().write(true).open(&path).is_ok();
        let (beside, looking) = match may_write.then(|| crate::file_lock::take(&path, &Holder::me(home))) {
            Some(Taking::Ours(beside)) => (beside, None),
            Some(Taking::Theirs(holder)) => (None, Some(Looking::OpenElsewhere { computer: holder.computer, user: holder.user })),
            Some(Taking::Unwritable) | None => (None, Some(Looking::ReadOnly)),
        };
        let (database, copy) = match &looking {
            None => {
                let database = Database { older_journal: network.unwrap_or_else(|| on_network(&path)), path: path.clone() };
                if database.older_journal && header.log {
                    database.leave_log().map_err(|error| broken(&why(&error)))?;
                }
                (database, None)
            }
            Some(_) => {
                let copy = look_at(&path, &work).map_err(|error| OperationError::run_error(format!("{} can't be copied to look at it: {error}", plain(&path))))?;
                (Database { path: copy.folder.join("file.crabsim"), older_journal: false }, Some(copy))
            }
        };

        let failed = |error: rusqlite::Error| broken(&why(&error));
        let writing = database.connect().map_err(failed)?;
        check(&writing, &path).map_err(|refused| match refused {
            Refused::Sql(error) => failed(error),
            Refused::Foreign => broken("it holds tables that aren't crabsim's"),
            Refused::BadPath => broken("it holds a file whose name leads out of the project"),
            Refused::TooNew(error) => error,
        })?;
        let reading = database.connect().map_err(failed)?;
        reading.pragma_update(None, "query_only", "ON").map_err(failed)?;
        // In a copy to look at nothing is kept, so nothing waits to be.
        let when = looking.is_none().then(|| When { home: home.to_path_buf(), work: work.clone() });
        let file = Arc::new(CrabsimFile {
            path,
            looking,
            when: when.clone(),
            reading: Mutex::new(reading),
            writing: ReentrantMutex::new(Writing { connection: writing, at: Cell::new(At::Idle), when, new: RefCell::default(), changed: Cell::default(), counted: Cell::default(), waited: Cell::default(), saved: Cell::default() }),
            remembered: Mutex::default(),
            readable: crate::readable_folder::Writer::new(&database, &work),
            database,
            real_hashes: Mutex::default(),
            seen: Seen::in_home(home),
            work,
            copying: Mutex::default(),
            _copy: copy,
            _beside: beside,
        });
        if file.looking.is_none() {
            let (database, work) = (file.database.clone(), file.work.clone());
            *file.copying.lock().unwrap_or_else(PoisonError::into_inner) = Some(std::thread::spawn(move || crate::safety_copies::make(&database, &work)));
        }
        Ok(file)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn work(&self) -> &Path {
        &self.work
    }

    pub(crate) fn looking(&self) -> Option<&Looking> {
        self.looking.as_ref()
    }

    pub(crate) fn database(&self) -> &Database {
        &self.database
    }

    /// What was seen on this computer.
    pub(crate) fn seen(&self) -> &Seen {
        &self.seen
    }

    /// What decides whether a change waits for the user to save it. None in a copy to look at.
    pub(crate) fn when(&self) -> Option<&When> {
        self.when.as_ref()
    }

    /// The tree in it, which doesn't keep the file open: whoever still reads from it once the file
    /// is closed finds nothing.
    pub(crate) fn tree(self: &Arc<Self>) -> Arc<dyn FileTree> {
        Arc::new(InFile { file: Arc::downgrade(self), path: self.path.clone() })
    }

    /// Unpacks the folder called `key` onto the disk, for a program that works on files alone, and
    /// says where. What is there already stays as it is, time and all, so a build does only what
    /// changed; what is gone from the file goes, but what a build made.
    pub(crate) fn unpack(self: &Arc<Self>, key: &str) -> io::Result<PathBuf> {
        let folder = self.work.join(UNPACKED_FOLDER).join(key);
        let tree = crabsim_model::TreeFolder::new(self.tree()).folder(key);
        let contents = crate::contents::contents_of(&tree)?;
        for there in crate::contents::files_of(&folder.as_path().into()) {
            // Cargo's own.
            if there != "Cargo.lock" && !contents.iter().any(|(file, _)| *file == there) {
                std::fs::remove_file(folder.join(there))?;
            }
        }
        let changed: Contents = contents.into_iter().filter(|(file, bytes)| std::fs::read(folder.join(file)).ok().as_ref() != Some(bytes)).collect();
        crate::contents::write_into(&folder, &changed)?;
        Ok(folder)
    }
}

impl std::fmt::Debug for CrabsimFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CrabsimFile").field(&self.path).finish()
    }
}

impl Drop for CrabsimFile {
    fn drop(&mut self) {
        if let Some(copying) = self.copying.get_mut().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = copying.join();
        }
    }
}

/// Copies the file at `path` into its `work` folder to look at it, taking away the copies of
/// processes that ended.
fn look_at(path: &Path, work: &Path) -> io::Result<LookedAt> {
    let all = work.join(LOOKING_FOLDER);
    for left in std::fs::read_dir(&all).into_iter().flatten().flatten() {
        if !crate::process::is_alive(work, &left.file_name().to_string_lossy()) {
            let _ = std::fs::remove_dir_all(left.path());
        }
    }
    let process = ProcessLock::acquire(work)?;
    let copy = LookedAt { folder: all.join(process.id()), _process: process };
    std::fs::create_dir_all(&copy.folder)?;
    copy_whole(path, &copy.folder.join("file.crabsim"))?;
    Ok(copy)
}

enum Refused {
    Sql(rusqlite::Error),
    /// Its tables aren't crabsim's.
    Foreign,
    /// One of its files is called as no file of a project can be.
    BadPath,
    TooNew(OperationError),
}

impl From<rusqlite::Error> for Refused {
    fn from(error: rusqlite::Error) -> Refused {
        Refused::Sql(error)
    }
}

/// Whether this crabsim can work on the file open as `connection`: its version, its tables, and its
/// list of files, which is read.
fn check(connection: &Connection, path: &Path) -> Result<(), Refused> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version > FILE_VERSION {
        // What the file says, which may be anything, is only told as far as it is a version.
        let needs: Option<String> = connection.query_row("SELECT value FROM about WHERE name = 'needs'", [], |row| row.get(0)).optional().unwrap_or_default();
        let needs = needs.filter(|needs| (1..=20).contains(&needs.len()) && needs.chars().all(|c| c.is_ascii_digit() || c == '.'));
        let needs = needs.map_or_else(|| "a newer crabsim".to_string(), |needs| format!("crabsim {needs}"));
        return Err(Refused::TooNew(OperationError::new(ErrorKind::TooNew, format!("{} needs {needs} or later, and this is crabsim {}: get it from {RELEASES}", plain(path), env!("CARGO_PKG_VERSION")))));
    }
    if version < 1 || schema(connection)? != own_schema()? {
        return Err(Refused::Foreign);
    }
    let mut statement = connection.prepare("SELECT f.path, c.size FROM files f LEFT JOIN contents c ON c.id = f.content")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (path, _): (String, i64) = (row.get(0)?, row.get(1)?);
        // What is unpacked onto the disk by it must stay where it is unpacked.
        if !is_plain_path(&path) {
            return Err(Refused::BadPath);
        }
    }
    Ok(())
}

/// Whether a file of the tree may be called `path`: plain names with `/` between them, which on no
/// computer lead out of a folder, nor into Git's own, where they would be run.
pub(crate) fn is_plain_path(path: &str) -> bool {
    path.split('/').all(|name| {
        let short = name.trim_end_matches(['.', ' ']);
        let gits = short.eq_ignore_ascii_case(crate::project::GIT_FOLDER) || short.eq_ignore_ascii_case("git~1");
        !short.is_empty() && !gits && !name.contains(['\\', ':']) && !name.contains(char::is_control)
    })
}

/// Refuses a name `is_plain_path` says no to, which would keep the file from being opened again.
fn refuse_name(path: &str) -> io::Result<()> {
    match is_plain_path(path) {
        true => Ok(()),
        false => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("no file in a crabsim file can be called `{path}`"))),
    }
}

// ---------- Reading ----------

/// An error of the file as one of reading or writing.
pub(crate) fn broken(error: rusqlite::Error) -> io::Error {
    io::Error::other(why(&error))
}

/// The range of paths in the folder called `folder`: from the first, to the first after them.
pub(crate) fn range(folder: &str) -> (String, String) {
    match folder {
        "" => (String::new(), "\u{10FFFF}".to_string()),
        // `0` follows `/`.
        _ => (format!("{folder}/"), format!("{folder}0")),
    }
}

fn packed(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::with_capacity(bytes.len() / 8), flate2::Compression::fast());
    encoder.write_all(bytes).and_then(|()| encoder.finish()).expect("memory takes what it is given")
}

/// What `packed` holds, `size` bytes as the file says, and no more.
fn unpacked(packed: &[u8], size: i64) -> io::Result<Vec<u8>> {
    let size = u64::try_from(size).ok().filter(|size| *size <= LARGEST).ok_or_else(|| io::Error::other("it is damaged (a content of an impossible size)"))?;
    // As far as compressing can go, so a wrong size takes no memory.
    let mut bytes = Vec::with_capacity(size.min(packed.len() as u64 * 1032) as usize);
    flate2::read::ZlibDecoder::new(packed).take(size + 1).read_to_end(&mut bytes).map_err(|error| io::Error::other(format!("it is damaged ({error})")))?;
    if bytes.len() as u64 != size {
        return Err(io::Error::other("it is damaged (a content of another size)"));
    }
    Ok(bytes)
}

pub(crate) fn hash_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The content with this id, unpacked.
pub(crate) fn read_content(connection: &Connection, id: i64) -> io::Result<Vec<u8>> {
    let mut statement = connection.prepare("SELECT size, packed FROM contents WHERE id = ?1").map_err(broken)?;
    let mut rows = statement.query([id]).map_err(broken)?;
    let row = rows.next().map_err(broken)?.ok_or_else(|| io::Error::other("it is damaged (a content is missing)"))?;
    let size: i64 = row.get(0).map_err(broken)?;
    unpacked(row.get_ref(1).map_err(broken)?.as_blob().map_err(|_| io::Error::other("it is damaged (a content is no content)"))?, size)
}

impl CrabsimFile {
    /// Does `read` on what is saved or, in the thread of a step, on what the step made of it.
    pub(crate) fn with<T>(&self, read: impl FnOnce(&Connection) -> T) -> T {
        if self.writing.is_owned_by_current_thread() {
            return read(&self.writing.lock().connection);
        }
        read(&self.reading.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn remember(&self, hash: &str, bytes: Arc<Vec<u8>>) {
        if bytes.len() > REMEMBERED / 2 {
            return;
        }
        let mut remembered = self.remembered.lock().unwrap_or_else(PoisonError::into_inner);
        remembered.retain(|(known, _)| known != hash);
        remembered.insert(0, (hash.to_string(), bytes));
        let mut total = 0;
        remembered.retain(|(_, bytes)| {
            total += bytes.len();
            total <= REMEMBERED
        });
    }

    /// The content with this id.
    pub(crate) fn content(&self, connection: &Connection, id: i64) -> io::Result<Arc<Vec<u8>>> {
        let hash: String = connection.query_row("SELECT hash FROM contents WHERE id = ?1", [id], |row| row.get(0)).map_err(broken)?;
        let known = self.remembered.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(known, _)| *known == hash).map(|(_, bytes)| bytes.clone());
        if let Some(bytes) = known {
            return Ok(bytes);
        }
        let bytes = Arc::new(read_content(connection, id)?);
        self.remember(&hash, bytes.clone());
        Ok(bytes)
    }

    /// Every file in `folder` and the folders in it, by path, with the hash of what it really holds,
    /// where the one a stranger's file states may be another's.
    pub(crate) fn hashes_in(&self, folder: &str) -> io::Result<Vec<(String, String)>> {
        let (from, to) = range(folder);
        self.with(|connection| {
            let files = || -> rusqlite::Result<Vec<(String, i64, String)>> {
                let mut statement = connection.prepare("SELECT f.path, c.id, c.hash FROM files f JOIN contents c ON c.id = f.content WHERE f.path >= ?1 AND f.path < ?2 ORDER BY f.path")?;
                statement.query_map([&from, &to], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
            };
            files().map_err(broken)?.into_iter().map(|(path, id, stated)| Ok((path, self.real_hash(connection, id, stated)?))).collect()
        })
    }

    /// The hash of the content with this id, worked out once: crabsim itself never keeps another
    /// content by the hash of one.
    fn real_hash(&self, connection: &Connection, id: i64, stated: String) -> io::Result<String> {
        let known = || self.real_hashes.lock().unwrap_or_else(PoisonError::into_inner);
        let content = (id, stated);
        if let Some(hash) = known().get(&content) {
            return Ok(hash.clone());
        }
        let hash = hash_of(&self.content(connection, id)?);
        known().insert(content, hash.clone());
        Ok(hash)
    }

    /// The names of what lies directly in `folder`: its files, or the folders in it.
    fn names(&self, folder: &str, folders: bool) -> Vec<String> {
        let (from, to) = range(folder);
        let start = if folder.is_empty() { 0 } else { folder.len() + 1 };
        let read = |connection: &Connection| -> rusqlite::Result<Vec<String>> {
            let mut statement = connection.prepare("SELECT path FROM files WHERE path >= ?1 AND path < ?2 ORDER BY path")?;
            let mut rows = statement.query([&from, &to])?;
            let mut names: Vec<String> = Vec::new();
            while let Some(row) = rows.next()? {
                let path = row.get_ref(0)?.as_str()?;
                // The rest of a path in the folder begins on a character, since `/` is one.
                let Some(rest) = path.get(start..) else { continue };
                match rest.split_once('/') {
                    None if !folders => names.push(rest.to_string()),
                    Some((name, _)) if folders && !names.last().is_some_and(|last| last.eq_ignore_ascii_case(name)) && !names.iter().any(|known| known.eq_ignore_ascii_case(name)) => names.push(name.to_string()),
                    _ => {}
                }
            }
            Ok(names)
        };
        self.with(read).unwrap_or_else(|error| {
            log::error!("the files in `{folder}` can't be listed: {error}");
            Vec::new()
        })
    }

    /// Every file in the folder called `folder` and those in it, by its path.
    pub(crate) fn all_in(&self, folder: &str) -> io::Result<Vec<String>> {
        let (from, to) = range(folder);
        self.with(|connection| {
            let mut statement = connection.prepare("SELECT path FROM files WHERE path >= ?1 AND path < ?2 ORDER BY path")?;
            let rows = statement.query_map([&from, &to], |row| row.get(0))?;
            rows.collect::<rusqlite::Result<Vec<String>>>()
        })
        .map_err(broken)
    }

    /// The path of a file as it is kept, whichever capitals it is asked by.
    pub(crate) fn kept_as(&self, path: &str) -> Option<String> {
        self.with(|connection| connection.prepare("SELECT path FROM files WHERE path = ?1")?.query_row([path], |row| row.get(0)).optional()).ok().flatten()
    }

    pub(crate) fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.with(|connection| {
            let id: Option<i64> = connection.prepare("SELECT content FROM files WHERE path = ?1").and_then(|mut found| found.query_row([path], |row| row.get(0)).optional()).map_err(broken)?;
            let id = id.ok_or(io::ErrorKind::NotFound)?;
            Ok(self.content(connection, id)?.to_vec())
        })
    }

    fn has_file(&self, path: &str) -> bool {
        self.with(|connection| has_file(connection, path)).unwrap_or(false)
    }

    fn has_folder(&self, path: &str) -> bool {
        path.is_empty() || self.with(|connection| has_folder(connection, path)).unwrap_or(false)
    }

    fn stamp(&self, path: &str) -> Option<Stamp> {
        let found = self.with(|connection| {
            connection
                .prepare("SELECT c.size, f.changed FROM files f JOIN contents c ON c.id = f.content WHERE f.path = ?1")?
                .query_row([path], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
                .optional()
        });
        let (size, changed) = found.ok().flatten()?;
        Some(Stamp { size: size as u64, modified: UNIX_EPOCH.checked_add(Duration::from_nanos(u64::try_from(changed).ok()?)) })
    }
}

fn has_file(connection: &Connection, path: &str) -> rusqlite::Result<bool> {
    connection.prepare("SELECT 1 FROM files WHERE path = ?1")?.exists([path])
}

fn has_folder(connection: &Connection, path: &str) -> rusqlite::Result<bool> {
    let (from, to) = range(path);
    connection.prepare("SELECT 1 FROM files WHERE path >= ?1 AND path < ?2 LIMIT 1")?.exists([from, to])
}

/// The tree in a crabsim file, for whoever reads it as they would a folder.
struct InFile {
    file: Weak<CrabsimFile>,
    path: PathBuf,
}

impl FileTree for InFile {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.file.upgrade().ok_or_else(|| io::Error::other("its crabsim file was closed"))?.read(path)
    }

    fn has_file(&self, path: &str) -> bool {
        self.file.upgrade().is_some_and(|file| file.has_file(path))
    }

    fn has_folder(&self, path: &str) -> bool {
        self.file.upgrade().is_some_and(|file| file.has_folder(path.trim_end_matches('/')))
    }

    fn files(&self, folder: &str) -> Vec<String> {
        self.file.upgrade().map(|file| file.names(folder.trim_end_matches('/'), false)).unwrap_or_default()
    }

    fn folders(&self, folder: &str) -> Vec<String> {
        self.file.upgrade().map(|file| file.names(folder.trim_end_matches('/'), true)).unwrap_or_default()
    }

    fn stamp(&self, path: &str) -> Option<Stamp> {
        self.file.upgrade()?.stamp(path)
    }

    fn place(&self, path: &str) -> PathBuf {
        let mut place = self.path.clone();
        place.extend(path.split('/').filter(|part| !part.is_empty()));
        place
    }
}

// ---------- Writing ----------

/// The connection that writes.
struct Writing {
    connection: Connection,
    at: Cell<At>,
    /// The hashes of the contents the open transaction, or the last one, brought.
    new: RefCell<HashSet<String>>,
    /// What decides whether a change waits for the user to save it. None in a copy to look at.
    when: Option<When>,
    /// Whether the open transaction changed the tree, and whether the history counted that among
    /// the unsaved changes.
    changed: Cell<bool>,
    counted: Cell<bool>,
    /// Whether something waited to be saved before the open transaction, and whether the user's
    /// files as last saved may be others since the last one.
    waited: Cell<bool>,
    saved: Cell<bool>,
}

/// Where the connection that writes is.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Idle,
    /// A step is open that changed nothing yet, so others may still write.
    Step,
    /// A transaction is open.
    Begun,
}

impl Writing {
    fn begin(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("BEGIN IMMEDIATE")?;
        self.new.borrow_mut().clear();
        self.at.set(At::Begun);
        self.changed.set(false);
        self.counted.set(false);
        crate::unsaved::is_marked(&self.connection)
            .and_then(|waited| {
                self.waited.set(waited);
                crate::unsaved::before_change(&self.connection, self.when.as_ref())
            })
            .inspect_err(|_| self.roll_back(At::Idle))
    }

    /// Ends the transaction, having counted a change to the tree that the history doesn't keep,
    /// such as a new model.
    fn end(&self) -> rusqlite::Result<()> {
        if self.changed.get() && !self.counted.get() {
            crate::unsaved::count(&self.connection, 1, None)?;
        }
        let saved = (self.changed.get() || self.waited.get()) && !crate::unsaved::is_marked(&self.connection)?;
        self.connection.execute_batch("COMMIT")?;
        self.saved.set(saved);
        Ok(())
    }

    fn roll_back(&self, to: At) {
        if self.at.get() == At::Begun
            && !self.connection.is_autocommit()
            && let Err(error) = self.connection.execute_batch("ROLLBACK")
        {
            log::error!("a change to the crabsim file couldn't be taken back: {error}");
        }
        self.at.set(to);
    }

    fn commit(&self, to: At) -> rusqlite::Result<()> {
        if self.at.get() == At::Begun
            && let Err(error) = self.end()
        {
            self.roll_back(to);
            return Err(error);
        }
        self.at.set(to);
        Ok(())
    }
}

/// Takes a change back that ends otherwise than by being kept, such as in a panic.
struct Undone<'a>(&'a Writing);

impl Drop for Undone<'_> {
    fn drop(&mut self) {
        self.0.roll_back(At::Idle);
    }
}

/// An error a change to the file ends in.
pub(crate) trait Failure {
    fn of(error: rusqlite::Error) -> Self;
}

impl Failure for io::Error {
    fn of(error: rusqlite::Error) -> io::Error {
        broken(error)
    }
}

impl Failure for OperationError {
    fn of(error: rusqlite::Error) -> OperationError {
        OperationError::run_error(format!("the crabsim file can't be written: {}", why(&error)))
    }
}

/// One step's changes to the file: its files and their history, all of it or none. While it is
/// open this thread reads what it made, and everyone else what was saved before.
pub(crate) struct Step<'a> {
    file: &'a CrabsimFile,
    writing: ReentrantMutexGuard<'a, Writing>,
}

impl Step<'_> {
    /// Saves what the step did, which ends it: a change after it is saved by itself. Taken back if
    /// it can't be saved.
    pub(crate) fn save(&self) -> Result<(), OperationError> {
        self.writing.commit(At::Idle).map_err(OperationError::of)?;
        self.file.saved(&self.writing);
        Ok(())
    }

    /// Takes back what the step did, unless it was saved.
    pub(crate) fn take_back(&self) {
        self.writing.roll_back(At::Step);
    }
}

impl Drop for Step<'_> {
    fn drop(&mut self) {
        self.writing.roll_back(At::Idle);
    }
}

impl CrabsimFile {
    /// After a commit: writes the readable folder if the user's files are saved as others now, not
    /// for changes that wait to be.
    fn saved(&self, writing: &Writing) {
        if writing.saved.take() {
            self.readable.saved();
        }
    }

    /// Opens a step, which every change this thread makes until it is dropped belongs to.
    pub(crate) fn step(&self) -> Step<'_> {
        let writing = self.writing.lock();
        writing.at.set(At::Step);
        Step { file: self, writing }
    }

    /// Changes the file by `work`, all of it or none: as part of the open step, or saved at once.
    pub(crate) fn change<T, E: Failure>(&self, work: impl FnOnce(&Connection) -> Result<T, E>) -> Result<T, E> {
        let writing = self.writing.lock();
        let connection = &writing.connection;
        if writing.at.get() == At::Idle {
            writing.begin().map_err(E::of)?;
            let undone = Undone(&writing);
            let done = work(connection)?;
            writing.commit(At::Idle).map_err(E::of)?;
            drop(undone);
            self.saved(&writing);
            return Ok(done);
        }
        if writing.at.get() == At::Step {
            writing.begin().map_err(E::of)?;
        }
        connection.execute_batch("SAVEPOINT part").map_err(E::of)?;
        let done = work(connection);
        // The whole step may have been taken back within.
        if writing.at.get() == At::Begun {
            let end = if done.is_ok() { "RELEASE part" } else { "ROLLBACK TO part; RELEASE part" };
            connection.execute_batch(end).map_err(E::of)?;
        }
        done
    }

    /// Gives the pages nothing uses any more back to the disk, writing the file anew and in order.
    /// Reading goes on meanwhile, and every save waits.
    pub(crate) fn compact(&self) -> rusqlite::Result<()> {
        let writing = self.writing.lock();
        writing.connection.execute_batch("VACUUM")?;
        // Moved into the file at once, or with a later save where someone still reads.
        if !self.database.older_journal {
            writing.connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(())
    }

    /// The history counted the open step among the unsaved changes.
    pub(crate) fn counted(&self) {
        self.writing.lock().counted.set(true);
    }

    /// Whether the file held no content of this hash before the open transaction, whose history may
    /// have kept it by now.
    fn is_new(&self, connection: &Connection, hash: &str) -> rusqlite::Result<bool> {
        Ok(self.writing.lock().new.borrow().contains(hash) || !connection.prepare("SELECT 1 FROM contents WHERE hash = ?1")?.exists([hash])?)
    }

    /// `change` to the tree at `path`, refused in a file that is only looked at. What crabsim keeps
    /// for itself, in `.crabsim/`, is no change the user would save.
    fn change_tree<T>(&self, path: &str, work: impl FnOnce(&Connection) -> io::Result<T>) -> io::Result<T> {
        if let Some(looking) = &self.looking {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, looking.refusal("nothing in it changes")));
        }
        self.change(|connection| {
            let done = work(connection)?;
            if !path.starts_with(OWN_FOLDER) {
                self.writing.lock().changed.set(true);
            }
            Ok(done)
        })
    }

    /// Keeps `bytes` once, giving its id: as `ready` if whoever calls packed them before. A
    /// stranger's file may hold other bytes under their hash, which are never taken for them.
    pub(crate) fn keep_content(&self, connection: &Connection, bytes: &[u8], ready: Option<Vec<u8>>) -> rusqlite::Result<i64> {
        let hash = hash_of(bytes);
        if let Some(id) = kept_as(connection, &hash)? {
            return if self.content(connection, id).is_ok_and(|kept| *kept == bytes) { Ok(id) } else { Err(another_content()) };
        }
        let id = add_content(connection, &hash, bytes, ready)?;
        self.writing.lock().new.borrow_mut().insert(hash.clone());
        self.real_hashes.lock().unwrap_or_else(PoisonError::into_inner).insert((id, hash.clone()), hash.clone());
        self.remember(&hash, Arc::new(bytes.to_vec()));
        Ok(id)
    }

    /// Writes the file called `path`: over the one there, or, with `only_new`, only if there is none.
    pub(crate) fn put(&self, path: &str, bytes: &[u8], only_new: bool) -> io::Result<()> {
        self.change_tree(path, |connection| {
            if only_new && has_file(connection, path).map_err(broken)? {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            self.put_in(connection, path, bytes, None)
        })
    }

    /// Keeps what code read of the CSV file called `name` beside the file, for when it isn't there,
    /// unless the same is kept. A file that is only looked at keeps nothing.
    pub(crate) fn keep_csv(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        if self.looking.is_some() || self.kept_csv_hash(name)?.is_some_and(|kept| kept == hash_of(bytes)) {
            return Ok(());
        }
        // Packed before anyone has to wait for it: it may be hundreds of megabytes.
        let ready = packed(bytes);
        self.change(|connection| self.put_in(connection, &format!("{CSV_KEPT}/{name}"), bytes, Some(ready)))
    }

    /// The hash of what is kept of the CSV file called `name`, if anything is.
    pub(crate) fn kept_csv_hash(&self, name: &str) -> io::Result<Option<String>> {
        let path = format!("{CSV_KEPT}/{name}");
        self.with(|connection| {
            let mut statement = connection.prepare("SELECT c.id, c.hash FROM files f JOIN contents c ON c.id = f.content WHERE f.path = ?1").map_err(broken)?;
            let found: Option<(i64, String)> = statement.query_row([path], |row| Ok((row.get(0)?, row.get(1)?))).optional().map_err(broken)?;
            found.map(|(id, stated)| self.real_hash(connection, id, stated)).transpose()
        })
    }

    /// Puts `bytes` at `path`, packed as `ready` if whoever calls packed them before.
    fn put_in(&self, connection: &Connection, path: &str, bytes: &[u8], ready: Option<Vec<u8>>) -> io::Result<()> {
        refuse_name(path)?;
        if has_folder(connection, path).map_err(broken)? {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a folder is called so"));
        }
        // No file is a folder too.
        for (at, _) in path.match_indices('/') {
            if has_file(connection, &path[..at]).map_err(broken)? {
                return Err(io::Error::new(io::ErrorKind::NotADirectory, format!("`{}` is a file, not a folder", &path[..at])));
            }
        }
        let was: Option<i64> = connection.prepare("SELECT content FROM files WHERE path = ?1").and_then(|mut was| was.query_row([path], |row| row.get(0)).optional()).map_err(broken)?;
        // Code written here is this computer's own, while all there was before is. What the file held
        // already, as in its history, may be a stranger's.
        if is_code(path)
            && self.is_new(connection, &hash_of(bytes)).map_err(broken)?
            && crate::unseen::code_is_seen(self)
            && let Err(error) = self.seen.add(As::Code, [&hash_of(bytes)])
        {
            log::warn!("the user will be asked about code written here, since crabsim's folder can't keep that it was: {error}");
        }
        let content = self.keep_content(connection, bytes, ready).map_err(broken)?;
        connection
            .prepare("INSERT INTO files (path, content, changed) VALUES (?1, ?2, ?3) ON CONFLICT (path) DO UPDATE SET content = ?2, changed = ?3")
            .and_then(|mut put| put.execute((path, content, next_change(connection)?)))
            .map_err(broken)?;
        release(connection, was).map_err(broken)
    }

    /// Makes the folder called `folder` hold `contents`: refused if any of them is there. A built
    /// module comes last, so it isn't older than its sources.
    pub(crate) fn put_folder(&self, folder: &str, contents: &Contents) -> io::Result<()> {
        self.change_tree(folder, |connection| {
            let is_module = |file: &str| file.ends_with(".wasm");
            let sources = contents.iter().filter(|(file, _)| !is_module(file));
            for (file, bytes) in sources.chain(contents.iter().filter(|(file, _)| is_module(file))) {
                let path = format!("{folder}/{file}");
                if has_file(connection, &path).map_err(broken)? {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                self.put_in(connection, &path, bytes, None)?;
            }
            Ok(())
        })
    }

    /// Moves files from the first path to the second of each.
    pub(crate) fn move_files(&self, moves: &[(String, String)]) -> io::Result<()> {
        self.change_tree("", |connection| {
            for (from, to) in moves {
                refuse_name(to)?;
                if has_file(connection, to).map_err(broken)? {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                let moved = connection.prepare("UPDATE files SET path = ?2 WHERE path = ?1").and_then(|mut moved| moved.execute([from, to])).map_err(broken)?;
                if moved == 0 {
                    return Err(io::ErrorKind::NotFound.into());
                }
            }
            Ok(())
        })
    }

    /// Removes the file or folder called `path` with all in it.
    pub(crate) fn remove(&self, path: &str) -> io::Result<()> {
        let (from, to) = range(path);
        self.change_tree(path, |connection| {
            let found: rusqlite::Result<Vec<i64>> = (|| {
                let mut statement = connection.prepare("SELECT content FROM files WHERE path = ?1 OR (path >= ?2 AND path < ?3)")?;
                statement.query_map([path, &from, &to], |row| row.get(0))?.collect()
            })();
            let found = found.map_err(broken)?;
            if found.is_empty() {
                return Err(io::ErrorKind::NotFound.into());
            }
            connection.prepare("DELETE FROM files WHERE path = ?1 OR (path >= ?2 AND path < ?3)").and_then(|mut delete| delete.execute([path, &from, &to])).map_err(broken)?;
            release(connection, found).map_err(broken)
        })
    }
}

/// The id of the content with this hash, if it is kept.
fn kept_as(connection: &Connection, hash: &str) -> rusqlite::Result<Option<i64>> {
    connection.prepare("SELECT id FROM contents WHERE hash = ?1")?.query_row([hash], |row| row.get(0)).optional()
}

/// Adds `bytes`, packed as `ready` if whoever calls packed them before, giving their id.
fn add_content(connection: &Connection, hash: &str, bytes: &[u8], ready: Option<Vec<u8>>) -> rusqlite::Result<i64> {
    connection.prepare("INSERT INTO contents (hash, size, packed) VALUES (?1, ?2, ?3)")?.execute((hash, bytes.len() as i64, ready.unwrap_or_else(|| packed(bytes))))?;
    Ok(connection.last_insert_rowid())
}

fn another_content() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT), Some("a content isn't what its hash says".to_string()))
}

/// Keeps `bytes` once in a file that isn't open as a [`CrabsimFile`], giving its id, as
/// [`CrabsimFile::keep_content`] does.
pub(crate) fn keep_content(connection: &Connection, bytes: &[u8]) -> rusqlite::Result<i64> {
    let hash = hash_of(bytes);
    match kept_as(connection, &hash)? {
        Some(id) if read_content(connection, id).is_ok_and(|kept| kept == bytes) => Ok(id),
        Some(_) => Err(another_content()),
        None => add_content(connection, &hash, bytes, None),
    }
}

/// The time of a file written now, later than of any before it.
fn next_change(connection: &Connection) -> rusqlite::Result<i64> {
    let last: Option<i64> = connection.prepare("SELECT MAX(changed) FROM files")?.query_row([], |row| row.get(0))?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos() as i64);
    Ok(last.map_or(now, |last| now.max(last.saturating_add(1))))
}

/// Forgets those of `contents` that no file and no version of the history names any more, now or as
/// the user last saved them.
pub(crate) fn release(connection: &Connection, contents: impl IntoIterator<Item = i64>) -> rusqlite::Result<()> {
    let mut delete = connection.prepare("DELETE FROM contents WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM files WHERE content = ?1) AND NOT EXISTS (SELECT 1 FROM versions WHERE content = ?1)
         AND NOT EXISTS (SELECT 1 FROM saved_files WHERE content = ?1) AND NOT EXISTS (SELECT 1 FROM saved_versions WHERE content = ?1)")?;
    for content in contents {
        delete.execute([content])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a network drive the file is written through the older journal, with nothing beside it
    /// that another computer couldn't read, and through the log again on a drive of its own.
    #[test]
    fn a_file_on_a_network_drive_is_written_through_the_older_journal() {
        let folder = std::env::temp_dir().join(format!("crabsim-older-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (path, home) = (folder.join("line.crabsim"), folder.join("home"));
        make_file(&path).unwrap();
        let log = || folder.join("line.crabsim-wal").exists();
        for (n, network) in [false, true, true, false].into_iter().enumerate() {
            let file = CrabsimFile::open_as(&path, &home, Some(network)).unwrap();
            assert_eq!(file.looking(), None);
            file.put(&format!("{n}.json"), b"{}", true).unwrap();
            assert_eq!(log(), !network, "opening {n}");
            // Another program sees it at once, and a step that is dropped leaves nothing.
            let other = CrabsimFile::open_as(&path, &home, Some(network)).unwrap();
            assert_eq!(other.names("", false).len(), n + 1);
            let step = file.step();
            file.put("dropped.json", b"{}", true).unwrap();
            assert!(file.has_file("dropped.json") && !other.has_file("dropped.json"));
            drop(step);
            assert!(!file.has_file("dropped.json"));
            other.put(&format!("{n}.json"), b"{ }", false).unwrap();
            assert_eq!(file.tree().read(&format!("{n}.json")).unwrap(), b"{ }");
        }
        assert!(!log(), "nothing stays beside a closed file");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
