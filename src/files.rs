//! CSV files for user code (ADR 0047): code never touches a file, it asks the run to read one into a
//! table or to write one from it.
//!
//! - **Reading.** A run keeps what it read of a file from the first read until Reset, so the same
//!   seed gives the same result whatever becomes of the file. `CodeFiles` holds those contents, once,
//!   for every run that shares it: an experiment's observations, and a run's checkpoints.
//! - **Writing.** The run gives a written file out (`SimulationRun::take_written_files`) and never
//!   writes one itself: whoever advances it does, at the time that fits.
//!
//! Where files are and what their text means the engine doesn't know: `ModelFiles` finds and reads
//! them, and `CsvForm` turns their text into a table's rows and back.

use crate::attributes::{SetTo, Texts};
use crate::tables::{Contents, TableError, TableErrorKind, TableId};
use crate::time::SimTime;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// How many different files one run may write, and how many bytes they may have together, so code
/// that names a new file for every MU ends in a refusal rather than out of memory.
pub const WRITTEN_FILES_LIMIT: usize = 1_000;
pub const WRITTEN_BYTES_LIMIT: usize = 256_000_000;

/// The files code may use: those of a models folder, or those a stored run kept.
pub trait ModelFiles: Send + Sync {
    /// The one name of the file that code calls `name`, the same for every way of writing it, or
    /// why code may not use it.
    fn place(&self, name: &str) -> Result<Arc<str>, String>;

    /// What is in the file `place` named, `None` if there is none, or why it can't be read.
    fn read(&self, file: &str) -> Result<Option<FileFound>, String>;
}

/// A file as it was when read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFound {
    pub bytes: Arc<[u8]>,
    /// When it was last changed, where that is known.
    pub modified: Option<SystemTime>,
}

/// What a run read of a file, or that it wasn't there or couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileContent {
    pub file: Arc<str>,
    pub found: Result<Option<FileFound>, String>,
}

/// How a table's rows stand in a CSV file. Tables are the model's, by id.
pub trait CsvForm: Send + Sync {
    /// The cells in a file's bytes, one row after another, an empty one being `EMPTY`. Or what is
    /// wrong, as said after the file's name: `, line 5: …`.
    fn rows(&self, table: TableId, bytes: &[u8]) -> Result<Vec<SetTo>, String>;

    /// The file with these rows, or why a CSV file can't hold them.
    fn text(&self, table: TableId, rows: &Contents, texts: Option<&Texts>) -> Result<String, String>;
}

/// Where a file that code writes goes, a setting of the table (`csv_writes`). The run only passes it
/// on, but for `Never`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CsvWrites {
    /// The file itself from a run in the window or a single run, and one for each observation of an
    /// experiment or check.
    #[default]
    PerRun,
    /// The file itself also from the first observation of an experiment or check.
    Always,
    /// Nowhere: the call succeeds and nothing is written.
    Never,
}

/// A table's file and where code's go.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableCsv {
    /// The file it was last read from, which code means when it names none.
    pub file: Option<Arc<str>>,
    pub writes: CsvWrites,
}

/// A file code wrote, for whoever advances the run to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenFile {
    /// Which of the run's writes it is, counted from 0: the same after going back and on again.
    pub number: u64,
    pub time: SimTime,
    pub table: TableId,
    pub file: Arc<str>,
    pub text: Arc<str>,
    /// `Never` ones aren't given out.
    pub writes: CsvWrites,
}

/// Leaves only the newest of each file, in the order they were written.
pub(crate) fn newest_of_each(files: &mut Vec<WrittenFile>) {
    let last: HashMap<Arc<str>, u64> = files.iter().map(|written| (written.file.clone(), written.number)).collect();
    files.retain(|written| last[&written.file] == written.number);
}

// ---------- What is read ----------

/// The files code may use, each read once: by the first run asking for it, the others waiting for
/// that, and never again. Give one to every run that is to see the same files, such as all an
/// experiment's (`ModelDescription::set_files`). A run's Reset gives that run a new one.
pub struct CodeFiles {
    from: Arc<dyn ModelFiles>,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    /// By the name code gave.
    places: HashMap<Box<str>, Result<Arc<str>, String>>,
    contents: HashMap<Arc<str>, Arc<OnceLock<Arc<FileContent>>>>,
}

impl CodeFiles {
    pub fn new(from: Arc<dyn ModelFiles>) -> Arc<CodeFiles> {
        Arc::new(CodeFiles { from, known: Mutex::default() })
    }

    /// The same with what an earlier run read (`SimulationRun::files_read`), so that running it again
    /// reads that whatever has become of the files: `from` only names them.
    pub fn with_contents(from: Arc<dyn ModelFiles>, contents: impl IntoIterator<Item = Arc<FileContent>>) -> Arc<CodeFiles> {
        let contents = contents.into_iter().map(|content| (content.file.clone(), Arc::new(OnceLock::from(content)))).collect();
        Arc::new(CodeFiles { from, known: Mutex::new(Known { contents, ..Known::default() }) })
    }

    /// The same files, none read yet.
    fn afresh(&self) -> Arc<CodeFiles> {
        CodeFiles::new(self.from.clone())
    }

    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        // A panic of `place` leaves nothing half done.
        self.known.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn place(&self, name: &str) -> Result<Arc<str>, TableError> {
        let mut known = self.known();
        let place = known.places.entry(name.into()).or_insert_with(|| self.from.place(name));
        place.clone().map_err(|why| TableError::new(TableErrorKind::NotAllowed, why))
    }

    fn content(&self, file: &Arc<str>) -> Arc<FileContent> {
        let content = self.known().contents.entry(file.clone()).or_default().clone();
        // Reading may take a while, so nobody waits for it who wants another file.
        content.get_or_init(|| Arc::new(FileContent { file: file.clone(), found: self.from.read(file) })).clone()
    }

    /// Every file read so far by any run sharing this, by name.
    pub fn read(&self) -> Vec<Arc<FileContent>> {
        let mut read: Vec<Arc<FileContent>> = self.known().contents.values().filter_map(|content| content.get().cloned()).collect();
        read.sort_by(|a, b| a.file.cmp(&b.file));
        read
    }
}

impl std::fmt::Debug for CodeFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeFiles").finish_non_exhaustive()
    }
}

// ---------- A run's files ----------

/// The files of one run: what it read, and what it wrote. A checkpoint copies it, so that a run
/// going on from one reads what it read and wrote by then.
#[derive(Clone, Default)]
pub(crate) struct RunFiles {
    shared: Option<Arc<CodeFiles>>,
    form: Option<Arc<dyn CsvForm>>,
    /// The files this run read, by name, shared with its checkpoints until it reads another.
    read: Arc<Vec<Arc<FileContent>>>,
    /// The newest text of each file it wrote, which it reads from then on.
    own: Arc<HashMap<Arc<str>, Arc<str>>>,
    own_bytes: usize,
    /// Written and not yet taken.
    out: Vec<WrittenFile>,
    /// Whether every write is kept to be taken, rather than the newest of each file alone.
    every: bool,
    made: u64,
    /// The tables whose `Never` the Log was told of.
    told: Vec<TableId>,
}

/// What code reads of a file: another's bytes, or its own text.
pub(crate) enum Bytes {
    Read(Arc<FileContent>),
    Own(Arc<str>),
}

impl Bytes {
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Bytes::Read(content) => match &content.found {
                Ok(Some(found)) => &found.bytes,
                _ => &[],
            },
            Bytes::Own(text) => text.as_bytes(),
        }
    }
}

fn no_files() -> TableError {
    TableError::other("this run was given no folder for code's files")
}

impl RunFiles {
    pub(crate) fn new(shared: Option<Arc<CodeFiles>>, form: Option<Arc<dyn CsvForm>>) -> RunFiles {
        RunFiles { shared, form, ..RunFiles::default() }
    }

    /// As Reset leaves them: every file is read afresh. What was written and not taken stays to be.
    pub(crate) fn at_reset(&self) -> RunFiles {
        RunFiles {
            shared: self.shared.as_deref().map(CodeFiles::afresh),
            form: self.form.clone(),
            out: self.out.clone(),
            every: self.every,
            made: self.made,
            ..RunFiles::default()
        }
    }

    pub(crate) fn give_every_write(&mut self, on: bool) {
        self.every = on;
        if !on {
            newest_of_each(&mut self.out);
        }
    }

    pub(crate) fn place(&self, name: &str) -> Result<Arc<str>, TableError> {
        self.shared.as_ref().ok_or_else(no_files)?.place(name)
    }

    pub(crate) fn form(&self) -> Result<Arc<dyn CsvForm>, TableError> {
        self.form.clone().ok_or_else(|| TableError::other("this run was given no form for CSV files"))
    }

    /// What this run reads of a file: what it wrote itself, or what was in it at the first read.
    pub(crate) fn content(&mut self, file: &Arc<str>) -> Result<Bytes, TableError> {
        if let Some(own) = self.own.get(file) {
            return Ok(Bytes::Own(own.clone()));
        }
        let content = match self.read.binary_search_by(|read| read.file.cmp(file)) {
            Ok(at) => self.read[at].clone(),
            Err(at) => {
                let content = self.shared.as_ref().ok_or_else(no_files)?.content(file);
                Arc::make_mut(&mut self.read).insert(at, content.clone());
                content
            }
        };
        match &content.found {
            Ok(Some(_)) => Ok(Bytes::Read(content)),
            Ok(None) => Err(TableError::new(TableErrorKind::NoFile, format!("there is no file {file}"))),
            Err(why) => Err(TableError::new(TableErrorKind::BadFile, format!("{file} can't be read: {why}"))),
        }
    }

    /// Takes a file code wrote. Says whether the Log is to be told, once, that nothing is written.
    pub(crate) fn write(&mut self, time: SimTime, table: TableId, file: Arc<str>, text: String, writes: CsvWrites) -> Result<bool, TableError> {
        let before = self.own.get(&file).map(|text| text.len());
        let bytes = self.own_bytes - before.unwrap_or(0) + text.len();
        if before.is_none() && self.own.len() >= WRITTEN_FILES_LIMIT {
            return Err(TableError::other(format!("{file} isn't written: the run has written {WRITTEN_FILES_LIMIT} different files, the most it may")));
        }
        if bytes > WRITTEN_BYTES_LIMIT {
            return Err(TableError::other(format!("{file} isn't written: the run's files would have more than {} MB together, the most they may", WRITTEN_BYTES_LIMIT / 1_000_000)));
        }
        let text: Arc<str> = text.into();
        Arc::make_mut(&mut self.own).insert(file.clone(), text.clone());
        self.own_bytes = bytes;
        if writes == CsvWrites::Never {
            let tell = !self.told.contains(&table);
            if tell {
                self.told.push(table);
            }
            return Ok(tell);
        }
        if !self.every {
            self.out.retain(|written| written.file != file);
        }
        self.out.push(WrittenFile { number: self.made, time, table, file, text, writes });
        self.made += 1;
        Ok(false)
    }

    /// How many writes the run has made to be given out.
    pub(crate) fn made(&self) -> u64 {
        self.made
    }

    pub(crate) fn take_written(&mut self) -> Vec<WrittenFile> {
        std::mem::take(&mut self.out)
    }

    pub(crate) fn read(&self) -> &[Arc<FileContent>] {
        &self.read
    }

    /// About how many bytes a checkpoint holds of them, should the run write each file anew.
    pub(crate) fn bytes(&self) -> usize {
        self.own_bytes + self.out.iter().map(|written| written.text.len()).sum::<usize>()
    }
}
