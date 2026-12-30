//! The CSV files user code reads and writes (ADR 0047, spec issue 447's F4). The engine asks for a
//! file and gives out what was written; this is where they are: files beside the crabsim file, kept with
//! a stored run.
//!
//! - **Reading.** `code_files` names and reads them, one for a whole experiment
//!   (`SharedFiles`), so all its runs see the same. What a run read goes into the results store, the
//!   content once for each different one, and `read_by` gives it back for running an observation again.
//!   The crabsim file (ADR 0049) keeps what was last read of each, which is read where the CSV file is
//!   missing, or while code from someone else may not use the folder (`unseen.rs`):
//!   such a content has no time of its own, which is how it is told apart (`is_kept`).
//! - **Writing.** Each observation's files go into `files/<run>/<observation>/` in the work folder, and with
//!   `always` the experiment's first run's first observation writes the file itself.
//! - **What has changed since.** `changed_since` compares the files a stored run read with those there
//!   are now by size and time, and by hash only where one differs, which makes a scenario's check
//!   outdated. `changed_modules` does the same for the code modules it ran (issue 464).

use crate::beside::Beside;
use crate::crabsim_file::{CrabsimFile, CSV_KEPT};
use crate::error::OperationError;
use crate::project::Project;
use crate::Catalogue;
use crabsim::{CodeFiles, CsvWrites, FileContent, FileFound, ModelFiles, WrittenFile};
use crabsim_model::Stamp;
use rusqlite::{params, Connection, OptionalExtension};
use schemars::JsonSchema;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder inside the work folder where the files of experiments and checks go.
pub const FILES_FOLDER: &str = "files";

/// The most bytes of a file code may read, as many as a run may write.
const READ_BYTES_LIMIT: u64 = crabsim::files::WRITTEN_BYTES_LIMIT as u64;

/// The most files `run_results` names of those a run read, and of those it wrote.
const NAMED_MOST: usize = 20;
/// The most failed writes it names of one file.
const FAILED_MOST: usize = 5;

// ---------- The files code uses ----------

/// The CSV files in a folder, as code may use them, and the crabsim file that keeps what code read of
/// them, if the model is in one.
struct ForCode {
    beside: Beside,
    file: Option<Arc<CrabsimFile>>,
}

/// The files code of a single model file in `folder` may read: each read once, until a Reset.
pub fn code_files(folder: &Path) -> std::io::Result<Arc<CodeFiles>> {
    Ok(CodeFiles::new(Arc::new(ForCode { beside: Beside::open(folder)?, file: None })))
}

/// Writes a file that code of a single model file in `folder` wrote where it named it. Whole or not at
/// all, and why not as text to pass on.
pub fn write_code_file(folder: &Path, written: &WrittenFile) -> Result<(), String> {
    write_named(&Beside::open(folder).map_err(|error| error.to_string())?, &written.file, &written.text)
}

impl Project {
    /// The files code of the project's models may read, for a run of them outside the catalogue's
    /// own, such as the window's: each read once, until a Reset.
    pub fn code_files(&self) -> Arc<CodeFiles> {
        CodeFiles::new(self.files_for_code())
    }

    /// Where those are found and read, for a window that looks at what its run is given
    /// (`is_kept`).
    pub fn files_for_code(&self) -> Arc<dyn ModelFiles> {
        Arc::new(ForCode::of(self))
    }

    /// Writes a file that code wrote where it named it, as a run in the window does. Whole or not at
    /// all, and why not as text to pass on.
    pub fn write_code_file(&self, written: &WrittenFile) -> Result<(), String> {
        self.write_named(&written.file, &written.text)
    }

    fn write_named(&self, name: &str, text: &str) -> Result<(), String> {
        if !crate::unseen::code_is_seen(self.file()) {
            // What it can't be called at all is said first.
            return self.beside().code_file(name).and(Err(NOT_ALLOWED.to_string()));
        }
        write_named(self.beside(), name, text)
    }
}

impl ModelFiles for ForCode {
    fn place(&self, name: &str) -> Result<Arc<str>, String> {
        self.beside.code_file(name).map(Arc::from)
    }

    fn read(&self, file: &str) -> Result<Option<FileFound>, String> {
        let Some(project) = &self.file else { return self.read_on_disk(file) };
        let allowed = crate::unseen::code_is_seen(project);
        if allowed && let Some(found) = self.read_on_disk(file)? {
            if let Err(error) = project.keep_csv(file, &found.bytes) {
                log::warn!("the crabsim file couldn't keep what code read of {file}: {error}");
            }
            return Ok(Some(found));
        }
        match project.read(&format!("{CSV_KEPT}/{file}")) {
            Ok(bytes) if bytes.len() as u64 > READ_BYTES_LIMIT => Err(too_long()),
            Ok(bytes) => Ok(Some(FileFound { bytes: bytes.into(), modified: None })),
            Err(error) if is_missing(&error) && allowed => Ok(None),
            Err(error) if is_missing(&error) => Err(NOT_ALLOWED.to_string()),
            Err(error) => Err(format!("the crabsim file can't give what it kept of it: {error}")),
        }
    }
}

/// Why code of a crabsim file from someone else uses no CSV file beside it.
const NOT_ALLOWED: &str = "this crabsim file's code hasn't been seen on this computer, so it uses no CSV files beside it before the user allows that";

fn too_long() -> String {
    format!("it has more than {} MB, the most code may read of a file", READ_BYTES_LIMIT / 1_000_000)
}

/// Whether what code read is what the crabsim file kept of a CSV file, not the file beside it, for
/// a window to say so of its own run (`SimulationRun::files_read`).
pub fn is_kept(content: &FileContent) -> bool {
    matches!(&content.found, Ok(Some(found)) if found.modified.is_none())
}

impl ForCode {
    fn of(project: &Project) -> ForCode {
        ForCode { beside: project.beside().clone(), file: Some(project.file().clone()) }
    }

    fn read_on_disk(&self, file: &str) -> Result<Option<FileFound>, String> {
        let opened = match std::fs::File::open(self.beside.folder().join(file)) {
            Ok(opened) => opened,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        // The time from before it is read: one changed meanwhile has a later one, and is looked at again.
        let about = opened.metadata().map_err(|error| error.to_string())?;
        if !about.is_file() {
            return Err("it isn't a file".to_string());
        }
        if about.len() > READ_BYTES_LIMIT {
            return Err(too_long());
        }
        let mut bytes = Vec::with_capacity(about.len() as usize);
        std::io::Read::read_to_end(&mut std::io::Read::take(opened, READ_BYTES_LIMIT + 1), &mut bytes).map_err(|error| error.to_string())?;
        if bytes.len() as u64 > READ_BYTES_LIMIT {
            return Err(too_long());
        }
        Ok(Some(FileFound { bytes: bytes.into(), modified: Some(about.modified().unwrap_or(UNIX_EPOCH)) }))
    }
}

fn is_missing(error: &std::io::Error) -> bool {
    matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory)
}

/// Writes `text` into the file code calls `name`, looked at once more: links may have changed since.
fn write_named(beside: &Beside, name: &str, text: &str) -> Result<(), String> {
    let place = beside.code_file(name)?;
    write_whole(&beside.folder().join(place), text).map_err(|error| format!("it can't be written, which a program that has it open, such as Excel, may prevent: {error}"))
}

/// Writes a file beside its place first, so nobody reads half of one and two runs writing the same
/// don't mix.
fn write_whole(file: &Path, text: &str) -> std::io::Result<()> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let beside = file.with_file_name(name);
    let written = std::fs::write(&beside, text).and_then(|()| std::fs::rename(&beside, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A time as the store keeps it, in nanoseconds since 1970.
fn nanoseconds(time: SystemTime) -> Option<i64> {
    i64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()
}

// ---------- An experiment's files ----------

/// The files of one experiment, its base's runs and its variants', or of one check.
pub(crate) struct SharedFiles {
    pub files: Arc<CodeFiles>,
    project: Project,
    /// The hashes of what was read, by file, each worked out once.
    hashes: Mutex<HashMap<Arc<str>, Arc<str>>>,
}

/// A file code wrote and where it went, or why it didn't.
pub(crate) struct Put {
    file: Arc<str>,
    /// Where it is: itself by its name, else whole.
    path: String,
    size: usize,
    time_s: f64,
    error: Option<String>,
}

impl SharedFiles {
    pub(crate) fn new(project: &Project) -> Arc<SharedFiles> {
        Arc::new(SharedFiles { files: project.code_files(), project: project.clone(), hashes: Mutex::default() })
    }

    fn hash(&self, file: &Arc<str>, found: &FileFound) -> Arc<str> {
        let hashes = || self.hashes.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hash) = hashes().get(file) {
            return hash.clone();
        }
        let hash: Arc<str> = sha256(&found.bytes).into();
        hashes().insert(file.clone(), hash.clone());
        hash
    }

    /// Writes what observation `k` of `run` wrote: into the run's folder, or with `always` the file
    /// itself, where the observation is the one that may.
    pub(crate) fn write(&self, run: &str, k: u32, may_write_itself: bool, written: Vec<WrittenFile>) -> Vec<Put> {
        if written.is_empty() {
            return Vec::new();
        }
        let own = run_folder(&self.project, run).join(k.to_string());
        // Left by a run of this number in a results store that is gone.
        let _ = std::fs::remove_dir_all(&own);
        written
            .into_iter()
            .map(|written| {
                let itself = may_write_itself && written.writes == CsvWrites::Always;
                let (path, done) = if itself {
                    (written.file.to_string(), self.project.write_named(&written.file, &written.text))
                } else {
                    let to = own.join(&*written.file);
                    (self.project.name_of(&to), write_whole(&to, &written.text).map_err(|error| format!("it can't be written: {error}")))
                };
                Put { file: written.file, path, size: written.text.len(), time_s: written.time.as_secs_f64(), error: done.err() }
            })
            .collect()
    }
}

/// The folder of a run's files, which is there only once one was written.
fn run_folder(project: &Project, run: &str) -> PathBuf {
    project.work_folder().join(FILES_FOLDER).join(run)
}

// ---------- With the stored run ----------

/// Something a run read, as the store keeps it.
pub(crate) struct Noted {
    content: Arc<FileContent>,
    hash: Option<Arc<str>>,
}

impl Noted {
    pub(crate) fn file(&self) -> Arc<str> {
        self.content.file.clone()
    }
}

/// What of `read` isn't among `known`, a run's files noted already, its hashes worked out: before the
/// store is held.
pub(crate) fn to_note(shared: &SharedFiles, read: &[Arc<FileContent>], known: &Mutex<Vec<Arc<str>>>) -> Vec<Noted> {
    let known = known.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let new = read.iter().filter(|content| !known.contains(&content.file));
    new.map(|content| Noted { content: content.clone(), hash: content.found.as_ref().ok().and_then(Option::as_ref).map(|found| shared.hash(&content.file, found)) }).collect()
}

/// Keeps what a run's code read and wrote in an observation.
pub(crate) fn record(connection: &Connection, run: &str, k: u32, noted: &[Noted], put: &[Put]) -> rusqlite::Result<()> {
    for Noted { content, hash } in noted {
        let (size, modified, error) = match &content.found {
            Ok(Some(found)) => {
                connection.execute("INSERT OR IGNORE INTO file_contents (hash, content) VALUES (?1, ?2)", params![hash.as_deref(), &*found.bytes])?;
                (Some(found.bytes.len() as i64), found.modified.and_then(nanoseconds), None)
            }
            Ok(None) => (None, None, None),
            Err(why) => (None, None, Some(why.as_str())),
        };
        // Another observation may have noted it meanwhile.
        connection.execute(
            "INSERT OR IGNORE INTO files_read (run, file, hash, size, modified_ns, error) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![run, &*content.file, hash.as_deref(), size, modified, error],
        )?;
    }
    for put in put {
        connection.execute(
            "INSERT INTO files_written (run, observation, file, path, size, time_s, error) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![run, k, &*put.file, put.path, put.size as i64, put.time_s, put.error],
        )?;
    }
    Ok(())
}

/// Forgets a run's files in the store, with every content no other run read.
pub(crate) fn forget(connection: &Connection, run: &str) -> rusqlite::Result<()> {
    connection.execute("DELETE FROM files_written WHERE run = ?1", [run])?;
    if connection.execute("DELETE FROM files_read WHERE run = ?1", [run])? > 0 {
        connection.execute("DELETE FROM file_contents WHERE NOT EXISTS (SELECT 1 FROM files_read WHERE files_read.hash = file_contents.hash)", [])?;
    }
    Ok(())
}

/// Deletes the folder of the files a forgotten run wrote.
pub(crate) fn remove_folder(project: &Project, run: &str) {
    let folder = run_folder(project, run);
    if let Err(error) = std::fs::remove_dir_all(&folder)
        && !is_missing(&error)
    {
        log::warn!("the files `{run}` wrote, in {}, can't all be deleted: {error}", folder.display());
    }
}

/// A file as a stored run read it: its content's hash, size and time, that it wasn't there, or why it
/// couldn't be read.
struct Stored {
    file: String,
    hash: Option<String>,
    size: Option<i64>,
    modified: Option<i64>,
    error: Option<String>,
}

fn stored(connection: &Connection, run: &str) -> rusqlite::Result<Vec<Stored>> {
    let mut statement = connection.prepare("SELECT file, hash, size, modified_ns, error FROM files_read WHERE run = ?1 ORDER BY file")?;
    let rows = statement.query_map([run], |row| Ok(Stored { file: row.get(0)?, hash: row.get(1)?, size: row.get(2)?, modified: row.get(3)?, error: row.get(4)? }))?;
    rows.collect()
}

/// The files for running an observation of `run` again: what the run read as it was then, and any
/// other as it is now. With the names of those it read.
pub(crate) fn read_by(catalogue: &Catalogue, run: &str) -> Result<(Arc<CodeFiles>, Vec<String>), OperationError> {
    let store = catalogue.store()?;
    let connection = store.connection();
    let mut contents = Vec::new();
    for Stored { file, hash, modified, error, .. } in stored(connection, run)? {
        let found = match (hash, error) {
            (_, Some(why)) => Err(why),
            (None, None) => Ok(None),
            (Some(hash), None) => {
                let bytes: Option<Vec<u8>> = connection.query_row("SELECT content FROM file_contents WHERE hash = ?1", [&hash], |row| row.get(0)).optional()?;
                let bytes = bytes.ok_or_else(|| OperationError::run_error(format!("the results store has lost what `{run}` read of `{file}`")))?;
                let modified = modified.and_then(|time| Some(UNIX_EPOCH + std::time::Duration::from_nanos(u64::try_from(time).ok()?)));
                Ok(Some(FileFound { bytes: bytes.into(), modified }))
            }
        };
        contents.push(Arc::new(FileContent { file: file.into(), found }));
    }
    let names = contents.iter().map(|content| content.file.to_string()).collect();
    Ok((CodeFiles::with_contents(Arc::new(ForCode::of(catalogue.project())), contents), names))
}

/// A note naming the files a run again read that the stored run kept nothing of, if there are any.
pub(crate) fn not_kept(read: &[Arc<FileContent>], kept: &[String]) -> Option<String> {
    let new: Vec<String> = read.iter().filter(|content| !kept.iter().any(|kept| **kept == *content.file)).map(|content| format!("`{}`", content.file)).collect();
    (!new.is_empty()).then(|| format!("Its code read {} as the folder has {} now, since the run kept no content of {}: its decisions may differ.", new.join(", "), it(&new), it(&new)))
}

fn it(of: &[String]) -> &'static str {
    if of.len() == 1 { "it" } else { "them" }
}

// ---------- What has changed since ----------

/// The hash of the file at `path`, of this size and time, which `read` reads only once for them: the
/// window asks every few seconds, and a file saved again with the same content has another time for
/// good.
fn hash_of(path: &Path, Stamp { size, modified }: Stamp, read: impl FnOnce() -> std::io::Result<Vec<u8>>) -> std::io::Result<String> {
    type Known = HashMap<PathBuf, (u64, SystemTime, String)>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    const KEPT: usize = 1_000;
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(modified) = modified
        && let Some((_, _, hash)) = known().as_ref().and_then(|known| known.get(path)).filter(|(known_size, known_time, _)| (*known_size, *known_time) == (size, modified))
    {
        return Ok(hash.clone());
    }
    let hash = sha256(&read()?);
    if let Some(modified) = modified {
        let mut known = known();
        let known = known.get_or_insert_default();
        if known.len() >= KEPT {
            known.clear();
        }
        known.insert(path.to_path_buf(), (size, modified, hash.clone()));
    }
    Ok(hash)
}

impl Stored {
    /// Whether the file is no longer as the run read it.
    fn has_changed(&self, project: &Project) -> bool {
        let path = project.root().join(&self.file);
        let about = std::fs::metadata(&path);
        let allowed = crate::unseen::code_is_seen(project.file());
        if about.as_ref().is_err_and(is_missing) || !allowed {
            // A run now would read what the crabsim file kept.
            return match (&self.hash, project.file().kept_csv_hash(&self.file).ok().flatten()) {
                (Some(was), Some(now)) => *was != now,
                (None, None) => self.error.is_some() && allowed,
                _ => true,
            };
        }
        let (Some(hash), Some(size)) = (&self.hash, self.size) else {
            // It wasn't there, or couldn't be read, which only trying again shows.
            return self.error.is_none() || matches!(project.files_for_code().read(&self.file), Ok(Some(_)));
        };
        let Ok(about) = about else { return true };
        if !about.is_file() || about.len() != size as u64 {
            return true;
        }
        let modified = about.modified().ok();
        if self.modified.is_some() && modified.and_then(nanoseconds) == self.modified {
            return false;
        }
        hash_of(&path, Stamp { size: about.len(), modified }, || std::fs::read(&path)).ok().as_ref() != Some(hash)
    }
}

/// The files `run` read that aren't as they were, by name.
pub(crate) fn changed_since(connection: &Connection, project: &Project, run: &str) -> rusqlite::Result<Vec<String>> {
    Ok(stored(connection, run)?.into_iter().filter(|file| file.has_changed(project)).map(|file| file.file).collect())
}

/// The code modules `run` ran, of the model file `path`, whose `model` it is, that a run now wouldn't
/// find as they were: each by its `.wasm`, or by the folder of its sources where the model's own were
/// edited and not built yet, which the next run does. A run from before runs kept them has none.
pub(crate) fn changed_modules(connection: &Connection, project: &Project, run: &str, path: &str, model: &crabsim_model::Model) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare("SELECT module, hash FROM code_modules WHERE run = ?1 ORDER BY module")?;
    let ran = statement.query_map([run], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    let changed = |(module, hash): (String, String)| {
        let place = crate::code::module_place(project.tree(), path, model, &module);
        if place.from != crate::code::ModuleFrom::Library
            && let Some(sources) = crate::code::own_unbuilt(project.tree(), path, &module)
        {
            return Some(project.name_of(&sources.place()));
        }
        let wasm = place.folder.place_of(&place.wasm);
        let now = place.folder.stamp(&place.wasm).and_then(|stamp| hash_of(&wasm, stamp, || place.folder.read(&place.wasm)).ok());
        (now.as_ref() != Some(&hash)).then(|| project.name_of(&wasm))
    };
    Ok(ran.into_iter().filter_map(changed).collect())
}

/// `orders.csv` has changed since, or how many have.
pub(crate) fn changed_words(files: &[String]) -> Option<String> {
    const NAMED: usize = 3;
    let named: Vec<String> = files.iter().take(NAMED).map(|file| format!("`{file}`")).collect();
    match files.len() {
        0 => None,
        1 => Some(format!("{} has changed since", named[0])),
        many if many <= NAMED => Some(format!("{} have changed since", named.join(", "))),
        many => Some(format!("{} and {} more files have changed since", named.join(", "), many - NAMED)),
    }
}

// ---------- In a run's results ----------

/// A CSV file the run's code read.
#[derive(Serialize, JsonSchema)]
pub struct FileReadResult {
    pub file: String,
    /// Why it couldn't be read, or that it wasn't there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    /// The run read what the crabsim file kept of it from an earlier run, not the file beside it,
    /// which wasn't there or which the user hadn't allowed its code to use.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
    /// It isn't as the run read it any more: running it again would read other rows.
    pub changed_since: bool,
}

/// A CSV file the run's code wrote.
#[derive(Serialize, JsonSchema)]
pub struct FileWrittenResult {
    pub file: String,
    /// How many observations wrote one of their own, as `<observation>/<file>` in `files_folder`.
    pub observations: u32,
    /// The first observation wrote the file itself, as the table's `csv_writes` `always` says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub itself: bool,
    /// The first writes that failed, each with its observation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<FailedWrite>,
}

#[derive(Serialize, JsonSchema)]
pub struct FailedWrite {
    pub observation: u32,
    pub why: String,
}

/// What a run's code read and wrote, for its results.
#[derive(Default)]
pub(crate) struct FilesOfRun {
    pub read: Vec<FileReadResult>,
    pub written: Vec<FileWrittenResult>,
    /// How many files more it read or wrote than are named.
    pub more: usize,
    /// Where those of its observations are.
    pub folder: Option<String>,
}

pub(crate) fn of_run(connection: &Connection, project: &Project, run: &str) -> rusqlite::Result<FilesOfRun> {
    let mut stored = stored(connection, run)?;
    let mut more = stored.len().saturating_sub(NAMED_MOST);
    stored.truncate(NAMED_MOST);
    let read = stored
        .into_iter()
        .map(|file| FileReadResult {
            changed_since: file.has_changed(project),
            kept: file.hash.is_some() && file.modified.is_none(),
            why_not: file.error.clone().or_else(|| file.hash.is_none().then(|| "it wasn't there".to_string())),
            file: file.file,
        })
        .collect();
    let mut written: BTreeMap<String, FileWrittenResult> = BTreeMap::new();
    let mut in_folder = false;
    let mut statement = connection.prepare("SELECT file, observation, path, error FROM files_written WHERE run = ?1 ORDER BY observation")?;
    let mut rows = statement.query([run])?;
    while let Some(row) = rows.next()? {
        let (file, observation, path, error): (String, u32, String, Option<String>) = (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        let itself = path == file;
        let of = written.entry(file.clone()).or_insert_with(|| FileWrittenResult { file, observations: 0, itself: false, failed: Vec::new() });
        match error {
            Some(why) if of.failed.len() < FAILED_MOST => of.failed.push(FailedWrite { observation, why }),
            Some(_) => {}
            None if itself => of.itself = true,
            None => {
                of.observations += 1;
                in_folder = true;
            }
        }
    }
    more += written.len().saturating_sub(NAMED_MOST);
    Ok(FilesOfRun { read, written: written.into_values().take(NAMED_MOST).collect(), more, folder: in_folder.then(|| crate::model_files::plain(run_folder(project, run)).display().to_string()) })
}
