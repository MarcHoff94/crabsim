//! The readable folder of a crabsim file (ADR 0049, spec issue 478 F5): a folder the user may choose,
//! into which each save writes the file's models, code, library sources, layouts, macros and texts
//! for agents as plain files, so that Git shows what changed. Never results, history or modules built
//! from sources beside them. crabsim never reads it back: a file changed there is written over.
//!
//! Which folder it is belongs to this computer, so it lies in the file's work folder, not in the
//! file. A save only wakes a thread ([`Writer`]), which writes what the last saves together changed,
//! as one of the programs that have the file open at a time. What can't be written is kept as a
//! problem, said once ([`crate::Catalogue::take_readable_folder_problem`]).
//!
//! A crabsim file may come from a stranger, and other programs run what lies in a folder under names
//! they know, such as `.git/hooks` or `.vscode/tasks.json`: no name beginning with a dot is written.

use crate::crabsim_file::{broken, plain, read_content, Database};
use crate::error::{ErrorKind, OperationError};
use crate::folder::ModelsFolder;
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation};
use rusqlite::Connection;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::UNIX_EPOCH;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<SetReadableFolder>(), entry::<GetReadableFolder>()]
}

/// In a crabsim file's work folder: which folder it is.
const CHOSEN_FILE: &str = "readable-folder.json";
/// What was written into it.
const WRITTEN_FILE: &str = "readable-folder-written.json";
/// Held by whoever writes.
const LOCK_FILE: &str = "readable-folder.lock";

/// The folder the user chose.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Chosen {
    folder: PathBuf,
    /// Why the last writing failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    /// The user was told so.
    #[serde(default)]
    told: bool,
}

/// A file as it was written: its content, and its size and time there, by which one changed since is
/// known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Written {
    hash: String,
    size: u64,
    modified: Option<u64>,
}

type AllWritten = BTreeMap<String, Written>;

fn read_json<T: serde::de::DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn write_json(file: &Path, value: &impl Serialize) -> io::Result<()> {
    crate::contents::write_file(file, &serde_json::to_vec_pretty(value).expect("it serialises"))
}

/// Has one program at a time write, or change which folder it is.
fn hold(work: &Path) -> io::Result<File> {
    let lock = File::options().create(true).truncate(false).write(true).open(work.join(LOCK_FILE))?;
    lock.lock()?;
    Ok(lock)
}

// ---------- After a save ----------

/// Writes a crabsim file's readable folder, if it has one, in a thread of its own after saves.
pub(crate) struct Writer {
    at: Arc<At>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

struct At {
    database: Database,
    work: PathBuf,
    chosen: PathBuf,
    /// What the thread has to do.
    waiting: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    saved: bool,
    writing: bool,
}

impl Writer {
    pub(crate) fn new(database: &Database, work: &Path) -> Writer {
        let at = At { database: database.clone(), work: work.to_path_buf(), chosen: work.join(CHOSEN_FILE), waiting: Mutex::default() };
        Writer { at: Arc::new(at), thread: Mutex::default() }
    }

    /// Something was saved. Costs one look for a file unless a readable folder is chosen, and nobody
    /// waits for the writing.
    pub(crate) fn saved(&self) {
        if !self.at.chosen.exists() {
            return;
        }
        let mut waiting = self.at.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.saved = true;
        if waiting.writing {
            return;
        }
        waiting.writing = true;
        let at = self.at.clone();
        *self.thread.lock().unwrap_or_else(PoisonError::into_inner) = Some(std::thread::spawn(move || at.write_until_done()));
    }
}

impl Drop for Writer {
    /// The last save is written before the program ends.
    fn drop(&mut self) {
        if let Some(thread) = self.thread.get_mut().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = thread.join();
        }
    }
}

impl At {
    fn write_until_done(&self) {
        loop {
            {
                let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
                if !std::mem::take(&mut waiting.saved) {
                    waiting.writing = false;
                    return;
                }
            }
            if let Err(error) = self.write() {
                log::warn!("the readable folder's state in {} can't be kept: {error}", self.work.display());
            }
        }
    }

    /// Brings the folder up to date with what is saved, noting what went wrong.
    fn write(&self) -> io::Result<()> {
        let _held = hold(&self.work)?;
        let Some(mut chosen) = read_json::<Chosen>(&self.chosen) else { return Ok(()) };
        let problem = bring_up_to_date(&self.database, &self.work, &chosen.folder).err();
        if problem != chosen.problem {
            chosen.told = false;
            chosen.problem = problem;
            write_json(&self.chosen, &chosen)?;
        }
        Ok(())
    }
}

/// Writes into `folder` what changed since it was last written, and removes what is gone. As much as
/// can be done is, and the first thing that couldn't be is the error.
fn bring_up_to_date(database: &Database, work: &Path, folder: &Path) -> Result<(), String> {
    let unread = |error: io::Error| format!("the crabsim file can't be read: {error}");
    let connection = database.connect().map_err(broken).map_err(unread)?;
    // One moment of the file, however long the writing takes.
    connection.execute_batch("BEGIN").map_err(broken).map_err(unread)?;
    let files = files_for(&connection).map_err(broken).map_err(unread)?;
    if !folder.is_dir() {
        return Err(format!("the readable folder {} isn't there", plain(folder)));
    }
    let mut written: AllWritten = read_json(&work.join(WRITTEN_FILE)).unwrap_or_default();
    let before = written.clone();
    let mut problem = None;
    for (path, (content, hash)) in &files {
        let place = folder.join(path);
        if written.get(path).is_some_and(|written| written.hash == *hash && as_written(&place, hash).as_ref() == Some(written)) {
            continue;
        }
        let done = read_content(&connection, *content).and_then(|bytes| match std::fs::read(&place) {
            // Not touched, so Git and editors see nothing new.
            Ok(there) if there == bytes => Ok(()),
            _ => crate::contents::write_file(&place, &bytes),
        });
        match done {
            Ok(()) => written.extend(as_written(&place, hash).map(|as_written| (path.clone(), as_written))),
            Err(error) => {
                problem.get_or_insert_with(|| format!("{} can't be written: {error}", plain(&place)));
            }
        }
    }
    let gone: Vec<String> = written.keys().filter(|path| !files.contains_key(*path)).cloned().collect();
    for path in gone {
        let place = folder.join(&path);
        // One the user changed since is no longer crabsim's to delete.
        let ours = written.get(&path).is_some_and(|written| as_written(&place, &written.hash).as_ref() == Some(written));
        if let Err(error) = if ours { std::fs::remove_file(&place) } else { Ok(()) } {
            problem.get_or_insert_with(|| format!("{} can't be removed: {error}", plain(&place)));
            continue;
        }
        written.remove(&path);
        // The folders it was in, as far as nothing else is there.
        let mut parent = place.parent();
        while let Some(empty) = parent.filter(|parent| *parent != folder && std::fs::remove_dir(parent).is_ok()) {
            parent = empty.parent();
        }
    }
    if written != before
        && let Err(error) = write_json(&work.join(WRITTEN_FILE), &written)
    {
        problem.get_or_insert_with(|| format!("what was written can't be noted: {error}"));
    }
    problem.map_or(Ok(()), Err)
}

/// The file at `place` as one written there with this content, if it is there.
fn as_written(place: &Path, hash: &str) -> Option<Written> {
    let about = std::fs::metadata(place).ok().filter(std::fs::Metadata::is_file)?;
    let modified = about.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|since| since.as_nanos() as u64);
    Some(Written { hash: hash.to_string(), size: about.len(), modified })
}

/// Every file that is written into a readable folder, by its path, with its content's id and hash:
/// as the user last saved it, where changes wait.
fn files_for(connection: &Connection) -> rusqlite::Result<BTreeMap<String, (i64, String)>> {
    let files = if crate::unsaved::is_marked(connection)? { "saved_files" } else { "files" };
    let mut statement = connection.prepare(&format!("SELECT f.path, c.id, c.hash FROM {files} f JOIN contents c ON c.id = f.content"))?;
    let all: BTreeMap<String, (i64, String)> = statement.query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?.collect::<rusqlite::Result<_>>()?;
    let is_built = |path: &str| path.strip_suffix(".wasm").is_some_and(|module| all.contains_key(&format!("{module}/Cargo.toml")));
    let is_hidden = |path: &str| path.split('/').any(|name| name.starts_with('.'));
    let written: Vec<String> = all.keys().filter(|path| !is_hidden(path) && !is_built(path)).cloned().collect();
    let mut all = all;
    Ok(written.into_iter().filter_map(|path| all.remove_entry(&path)).collect())
}

impl Catalogue {
    /// Why the readable folder of the crabsim file couldn't be written, once for each problem: a
    /// front-end asks now and then and tells the user. Reads one small file.
    pub fn take_readable_folder_problem(&self) -> Option<String> {
        let work = self.folder().file()?.work().to_path_buf();
        let untold = |chosen: &Chosen| !chosen.told && chosen.problem.is_some();
        read_json::<Chosen>(&work.join(CHOSEN_FILE)).filter(untold)?;
        let _held = hold(&work).ok()?;
        let mut chosen = read_json::<Chosen>(&work.join(CHOSEN_FILE)).filter(untold)?;
        chosen.told = true;
        let _ = write_json(&work.join(CHOSEN_FILE), &chosen);
        Some(format!("What was saved isn't in the readable folder: {}", chosen.problem?))
    }
}

// --- the operations ---

pub struct SetReadableFolder;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetReadableFolderInput {
    /// The folder, made if it isn't there: whole, or from where the crabsim file lies. Left out,
    /// crabsim stops writing one, and leaves what is there.
    pub folder: Option<String>,
    /// Writes over files that are there already with other content.
    #[serde(default)]
    pub replace: bool,
}

pub struct GetReadableFolder;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetReadableFolderInput {}

#[derive(Serialize, JsonSchema)]
pub struct ReadableFolderOutput {
    /// The folder each save is written to, if there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// How many files crabsim wrote there.
    pub files: usize,
    /// Why the last save isn't all there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The work folder of the crabsim file the project is in.
fn work_of(folder: &ModelsFolder) -> Result<&Path, OperationError> {
    let file = folder.file().ok_or_else(|| OperationError::invalid_input("only a crabsim file has a readable folder: a models folder is one itself"))?;
    Ok(file.work())
}

fn now(work: &Path) -> ReadableFolderOutput {
    let Some(chosen) = read_json::<Chosen>(&work.join(CHOSEN_FILE)) else { return ReadableFolderOutput { folder: None, files: 0, problem: None } };
    let written: AllWritten = read_json(&work.join(WRITTEN_FILE)).unwrap_or_default();
    ReadableFolderOutput { folder: Some(plain(&chosen.folder)), files: written.len(), problem: chosen.problem }
}

impl Operation for GetReadableFolder {
    const NAME: &'static str = "get_readable_folder";
    const DESCRIPTION: &'static str = "The folder each save of this crabsim file is written to as plain files, for Git, if the user chose one, and what went wrong with it.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: Audience = Audience::User;
    type Input = GetReadableFolderInput;
    type Output = ReadableFolderOutput;

    fn run(catalogue: &Catalogue, _: GetReadableFolderInput) -> Result<ReadableFolderOutput, OperationError> {
        work_of(catalogue.folder()).map(now)
    }
}

impl Operation for SetReadableFolder {
    const NAME: &'static str = "set_readable_folder";
    const DESCRIPTION: &'static str = "Chooses a folder that each save of this crabsim file writes its models, code, library sources and layouts to as plain files, so Git shows what changed, or without `folder` stops that. Never results or history. crabsim never reads changes made there back, and writes over them. Refused while files with other content are in its way, unless `replace`.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    const CHANGES_MODELS: bool = true;
    type Input = SetReadableFolderInput;
    type Output = ReadableFolderOutput;

    fn run(catalogue: &Catalogue, input: SetReadableFolderInput) -> Result<ReadableFolderOutput, OperationError> {
        let work = work_of(catalogue.folder())?;
        let file = catalogue.folder().file().expect("it has a work folder");
        let kept = |error: io::Error| OperationError::run_error(format!("which folder it is can't be kept: {error}"));
        let _held = hold(work).map_err(kept)?;
        let Some(folder) = input.folder else {
            for name in [CHOSEN_FILE, WRITTEN_FILE] {
                match std::fs::remove_file(work.join(name)) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(kept(error)),
                    _ => {}
                }
            }
            return Ok(now(work));
        };
        let folder = catalogue.folder().root().join(folder);
        let unusable = |error: io::Error| OperationError::invalid_input(format!("{} can't be the readable folder: {error}", plain(&folder)));
        std::fs::create_dir_all(&folder).map_err(unusable)?;
        let folder = std::fs::canonicalize(&folder).map_err(unusable)?;
        let home = std::fs::canonicalize(catalogue.home()).unwrap_or_else(|_| catalogue.home().to_path_buf());
        if folder.starts_with(&home) {
            return Err(OperationError::invalid_input(format!("{} is crabsim's own: choose another folder", plain(&folder))));
        }
        let before = read_json::<Chosen>(&work.join(CHOSEN_FILE));
        if !input.replace {
            // What crabsim wrote there itself is in nobody's way.
            let ours: AllWritten = before.as_ref().filter(|before| before.folder == folder).and_then(|_| read_json(&work.join(WRITTEN_FILE))).unwrap_or_default();
            let in_the_way = in_the_way(&file.database().connect()?, &folder, &ours)?;
            if let Some(first) = in_the_way.first() {
                let more = if in_the_way.len() > 1 { format!(" and {} more", in_the_way.len() - 1) } else { String::new() };
                return Err(OperationError::new(
                    ErrorKind::AlreadyExists,
                    format!("{} holds `{first}`{more} with other content, which each save would write over: choose an empty folder, or allow that with `replace`. Nothing was written", plain(&folder)),
                ));
            }
        }
        if before.is_none_or(|before| before.folder != folder) {
            let _ = std::fs::remove_file(work.join(WRITTEN_FILE));
        }
        // Said by this answer, so not once more.
        let problem = bring_up_to_date(file.database(), work, &folder).err();
        write_json(&work.join(CHOSEN_FILE), &Chosen { folder, told: true, problem }).map_err(kept)?;
        Ok(now(work))
    }
}

/// The files in `folder` that would be written over, but `ours` as they were written.
fn in_the_way(connection: &Connection, folder: &Path, ours: &AllWritten) -> Result<Vec<String>, OperationError> {
    let mut found = Vec::new();
    for (path, (content, _)) in files_for(connection)? {
        let place = folder.join(&path);
        if std::fs::symlink_metadata(&place).is_err() || ours.get(&path).is_some_and(|written| as_written(&place, &written.hash).as_ref() == Some(written)) {
            continue;
        }
        let wanted = read_content(connection, content).map_err(|error| OperationError::run_error(format!("the crabsim file can't be read: {error}")))?;
        if std::fs::read(&place).ok().as_ref() != Some(&wanted) {
            found.push(path);
        }
    }
    Ok(found)
}
