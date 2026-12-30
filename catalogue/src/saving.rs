//! Saving the files that have an undo history: model files, a model's library drafts, layouts and
//! a model's own code (ADR 0048, spec issue 475).
//!
//! What one step changes is saved through one [`Files`]: every file of it or none. A file is
//! written beside the models, in `.crabsim/saving/`, flushed to the disk and then swapped in, so
//! it is whole whatever happens, the old one or the new one. What was there before waits beside it
//! until the step is done, and goes back when the step can't be finished, or is refused.
//!
//! Another program that has a file open, such as a virus scanner or an editor on Windows, may keep
//! it from being swapped: crabsim tries again for up to a second, then refuses the step. The
//! window saves away from its drawing thread, so nobody sees it wait.
//!
//! In a crabsim file (ADR 0049) a step is one transaction with its history: `finish` saves it, and
//! until then nobody else sees anything of it.

use crate::contents::Contents;
use crate::crabsim_file::{CrabsimFile, Step};
use crate::error::OperationError;
use crate::Catalogue;
use std::cell::Cell;
use std::fs::{File, Metadata};
use std::io::{Error, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The folder in `.crabsim` files are written in before they are swapped in. Only a crabsim that
/// was stopped leaves anything there, which the next save removes.
const SAVING_FOLDER: &str = "saving";

/// How long a step tries to swap files another program has open.
const PATIENCE: Duration = Duration::from_secs(1);

/// How long it waits between two tries.
const PAUSE: Duration = Duration::from_millis(20);

/// The files of one step, saved as they are given, and put back as they were unless `keep` says
/// that the step is done: when one can't be saved, or when this is dropped.
pub(crate) struct Files<'a> {
    catalogue: &'a Catalogue,
    /// Where files are written first, following a link.
    folder: PathBuf,
    done: Vec<Done>,
    /// How many files were written there.
    count: usize,
    /// When a file another program has open was first tried.
    tried_since: Cell<Option<Instant>>,
    /// What a refusal says didn't happen: `Nothing was changed`.
    word: &'static str,
    /// In a crabsim file, the step all of it is part of.
    step: Option<(&'a CrabsimFile, Step<'a>)>,
    /// In a crabsim file, `keep` was said, but the step isn't saved yet.
    kept: bool,
}

/// One thing a step did, by which it is put back.
enum Done {
    /// The file called `key` was swapped, or removed: `was` is the one before, if there was one.
    File { key: String, file: PathBuf, was: Option<PathBuf> },
    /// The folder called `key` was made.
    Folder { key: String, folder: PathBuf },
    /// The library draft called `key` was made in `folder`.
    NewDraft { key: String, folder: PathBuf },
    /// The library draft called `key` was moved.
    Draft { key: String, from: PathBuf, to: PathBuf },
}

/// What a file is swapped for.
#[derive(Clone, Copy)]
enum New<'a> {
    Text(&'a str),
    /// A file on its way in, on the same disk.
    File(&'a Path),
}

/// Why a file wasn't swapped.
struct Stuck {
    error: Error,
    /// Another program has it open.
    in_use: bool,
}

impl Stuck {
    /// Says that `key` can't be `what`, such as `written`, and why.
    fn refusal(self, key: &str, what: &str) -> OperationError {
        let Stuck { error, in_use } = self;
        OperationError::run_error(match in_use {
            true => format!("`{key}` can't be {what}, since another program has it open, and still had after a second ({error}). Close it there, or wait until it is done with it, and try again"),
            false => format!("`{key}` can't be {what}: {error}"),
        })
    }
}

impl From<Error> for Stuck {
    fn from(error: Error) -> Stuck {
        Stuck { error, in_use: false }
    }
}

/// The text of the file called `key`, `None` if there is none, or it isn't text: a file another
/// program has open for itself alone is tried for as long as one to be written.
pub(crate) fn read(folder: &crate::ModelsFolder, key: &str) -> Result<Option<String>, OperationError> {
    if folder.tree().has_folder(key) {
        return Ok(None);
    }
    match patiently(&Cell::default(), || folder.tree().read_text(key)) {
        Ok(text) => Ok(Some(text)),
        Err(Stuck { error, .. }) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidData) => Ok(None),
        Err(stuck) => {
            let mut error = stuck.refusal(key, "read");
            error.message.push_str(". Nothing was changed");
            Err(error)
        }
    }
}

/// Does `work`, again and again while another program has its file open, until `since`, when it
/// first had, is [`PATIENCE`] ago.
fn patiently<T>(since: &Cell<Option<Instant>>, work: impl Fn() -> std::io::Result<T>) -> Result<T, Stuck> {
    loop {
        let error = match work() {
            Ok(done) => return Ok(done),
            Err(error) if !is_in_use(&error) => return Err(error.into()),
            Err(error) => error,
        };
        let first = since.get().unwrap_or_else(Instant::now);
        since.set(Some(first));
        if first.elapsed() >= PATIENCE {
            return Err(Stuck { error, in_use: true });
        }
        std::thread::sleep(PAUSE);
    }
}

impl<'a> Files<'a> {
    /// The files of a step made while the edit state is held, which lets one save at a time: got
    /// from `Editing::files`.
    pub(crate) fn open(catalogue: &'a Catalogue) -> Files<'a> {
        let step = catalogue.folder().file().map(|file| (&**file, file.step()));
        let folder = catalogue.folder().crabsim_folder().join(SAVING_FOLDER);
        for left in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let _ = std::fs::remove_file(left.path());
        }
        Files { catalogue, folder, done: Vec::new(), count: 0, tried_since: Cell::default(), word: "changed", step, kept: false }
    }

    /// Has a refusal say that nothing was `word`, such as `undone`.
    pub(crate) fn wording(&mut self, word: &'static str) {
        self.word = word;
    }

    /// Saves the file called `key`, its path in the models folder, as `text`. If it can't be, the
    /// whole step is put back.
    pub(crate) fn write(&mut self, key: &str, text: &str) -> Result<(), OperationError> {
        self.save(key, New::Text(text), false)
    }

    /// Saves a file called `key` that isn't there yet, refused if one is, also one another program
    /// made since anyone looked.
    pub(crate) fn create(&mut self, key: &str, text: &str) -> Result<(), OperationError> {
        self.save(key, New::Text(text), true)
    }

    /// Puts the file `from` in the place of the one called `key`, as `write` saves a text.
    pub(crate) fn place(&mut self, key: &str, from: &Path) -> Result<(), OperationError> {
        self.save(key, New::File(from), false)
    }

    fn save(&mut self, key: &str, new: New<'_>, only_new: bool) -> Result<(), OperationError> {
        if self.step.is_some() {
            let key = self.catalogue.folder().key(key)?;
            return self.in_file(&key, "written", |file| match new {
                New::Text(text) => file.put(&key, text.as_bytes(), only_new),
                New::File(from) => file.put(&key, &std::fs::read(from)?, only_new),
            });
        }
        let file = self.catalogue.folder().subfolder(key)?;
        let swapped = self.swap(&file, new, only_new);
        self.did(key, swapped)
    }

    /// Does `work` on the crabsim file, or takes the whole step back, saying that `key` can't be
    /// `what`.
    fn in_file(&mut self, key: &str, what: &str, work: impl FnOnce(&CrabsimFile) -> std::io::Result<()>) -> Result<(), OperationError> {
        let (file, _) = self.step.as_ref().expect("asked only in a crabsim file");
        #[cfg(test)]
        let done = tests::refuse().and_then(|()| work(file));
        #[cfg(not(test))]
        let done = work(file);
        match done {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                self.back();
                Err(already_there(key))
            }
            Err(error) => Err(self.put_back(Stuck::from(error).refusal(key, what))),
        }
    }

    /// Removes the file called `key`, if it is there, as `write` saves one.
    pub(crate) fn remove(&mut self, key: &str) -> Result<(), OperationError> {
        if self.step.is_some() {
            let key = self.catalogue.folder().key(key)?;
            if !self.catalogue.folder().tree().has_file(&key) {
                return Ok(());
            }
            return self.in_file(&key, "written", |file| file.remove(&key));
        }
        let file = self.catalogue.folder().subfolder(key)?;
        if std::fs::symlink_metadata(&file).is_err() {
            return Ok(());
        }
        let was = self.beside("was");
        #[cfg(test)]
        if let Err(error) = tests::refuse() {
            return self.did(key, Err(error.into()));
        }
        let removed = self.made_folder_beside().map_err(Stuck::from).and_then(|()| self.patiently(|| moved(&file, &was))).map(|()| (file, Some(was)));
        self.did(key, removed)
    }

    /// Notes that the folder called `key` was made for this step, which goes with all in it if the
    /// step is put back.
    pub(crate) fn made_folder(&mut self, key: &str) -> Result<(), OperationError> {
        // In a crabsim file it is part of the step as it is.
        if self.step.is_some() {
            return Ok(());
        }
        let folder = self.catalogue.folder().subfolder(key)?;
        self.done.push(Done::Folder { key: key.to_string(), folder });
        Ok(())
    }

    /// Makes the folder called `key`, which isn't there, hold what `contents` gives: a hidden one
    /// beside it, moved in place once it is whole. If it can't be made, the whole step is put back.
    pub(crate) fn make_folder(&mut self, key: &str, contents: impl FnOnce() -> std::io::Result<Contents>) -> Result<(), OperationError> {
        if self.step.is_some() {
            return self.fill_in_file(key, contents);
        }
        self.fill_folder(key, contents, |partial, folder| std::fs::rename(partial, folder))?;
        self.made_folder(key)
    }

    /// Makes the library draft called `key` as `make_folder` a folder, also where the folder is
    /// there with the drafts of models in a folder called as this one.
    pub(crate) fn make_draft(&mut self, key: &str, contents: impl FnOnce() -> std::io::Result<Contents>) -> Result<(), OperationError> {
        if self.step.is_some() {
            return self.fill_in_file(key, || Ok(crate::library_drafts::own_contents(contents()?)));
        }
        let folder = self.fill_folder(key, contents, crate::library_drafts::move_draft)?;
        self.done.push(Done::NewDraft { key: key.to_string(), folder });
        Ok(())
    }

    fn fill_in_file(&mut self, key: &str, contents: impl FnOnce() -> std::io::Result<Contents>) -> Result<(), OperationError> {
        let key = self.catalogue.folder().key(key)?;
        self.in_file(&key, "written", |file| file.put_folder(&key, &contents()?))
    }

    /// Fills a hidden folder beside the one called `key` with `contents` and has `move_in` move it
    /// there.
    fn fill_folder(&mut self, key: &str, contents: impl FnOnce() -> std::io::Result<Contents>, move_in: impl Fn(&Path, &Path) -> std::io::Result<()>) -> Result<PathBuf, OperationError> {
        let folder = self.catalogue.folder().subfolder(key)?;
        let partial = folder.with_file_name(format!(".{}.partial", folder.file_name().and_then(|name| name.to_str()).unwrap_or("folder")));
        let _ = std::fs::remove_dir_all(&partial);
        let filled = contents().and_then(|contents| crate::contents::write_into(&partial, &contents));
        let made = filled.map_err(Stuck::from).and_then(|()| self.patiently(|| move_in(&partial, &folder)));
        let _ = std::fs::remove_dir_all(&partial);
        match made {
            Ok(()) => Ok(folder),
            Err(stuck) => Err(self.put_back(stuck.refusal(key, "written"))),
        }
    }

    /// Moves the library draft called `key` from one path in the models folder to another. If it
    /// can't be, the whole step is put back, saying that the draft can't be `what`, such as
    /// `removed`.
    pub(crate) fn move_draft(&mut self, key: &str, (from, to): (&str, &str), what: &str) -> Result<(), OperationError> {
        let tree = self.catalogue.folder().tree();
        if self.step.is_some() {
            let moves: Vec<(String, String)> = crate::library_drafts::own_files(&tree.folder(from)).into_iter().map(|file| (format!("{from}/{file}"), format!("{to}/{file}"))).collect();
            return self.in_file(key, what, |file| file.move_files(&moves));
        }
        let (from, to) = (tree.place_of(from), tree.place_of(to));
        if let Err(stuck) = self.patiently(|| crate::library_drafts::move_draft(&from, &to)) {
            let _ = std::fs::remove_dir(&to);
            return Err(self.put_back(stuck.refusal(key, what)));
        }
        self.done.push(Done::Draft { key: key.to_string(), from, to });
        Ok(())
    }

    /// The step is done: what was there before it goes. In a crabsim file it is saved by `finish`,
    /// with the history written until then, or when this is dropped.
    pub(crate) fn keep(&mut self) {
        self.kept = self.step.is_some();
        for done in self.done.drain(..) {
            if let Done::File { was: Some(was), .. } = done {
                let _ = std::fs::remove_file(was);
            }
        }
    }

    /// Saves the step kept, in a crabsim file, or takes all of it back, saying why.
    pub(crate) fn finish(&mut self) -> Result<(), OperationError> {
        let Some((_, step)) = self.step.as_ref().filter(|_| self.kept) else { return Ok(()) };
        let saved = step.save();
        self.kept = false;
        saved.map_err(|error| self.put_back(error))
    }

    /// Puts everything back, for a step that can't be done for `error`, which then says so.
    pub(crate) fn put_back(&mut self, mut error: OperationError) -> OperationError {
        let left = self.back();
        error.message = match left.is_empty() {
            true => format!("{}. Nothing was {}", error.message, self.word),
            false => format!("{}. Nothing was {}, but {} couldn't be put back as it was: look at it before you go on", error.message, self.word, crate::edit::quoted(&left)),
        };
        error
    }

    /// Notes a file swapped or removed, or puts the step back and says why it wasn't.
    fn did(&mut self, key: &str, done: Result<(PathBuf, Option<PathBuf>), Stuck>) -> Result<(), OperationError> {
        match done {
            Ok((file, was)) => {
                self.done.push(Done::File { key: key.to_string(), file, was });
                Ok(())
            }
            Err(Stuck { error, .. }) if error.kind() == ErrorKind::AlreadyExists => {
                self.back();
                Err(already_there(key))
            }
            Err(stuck) => Err(self.put_back(stuck.refusal(key, "written"))),
        }
    }

    fn made_folder_beside(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)
    }

    /// A name of its own in the folder files are written in first.
    fn beside(&mut self, ending: &str) -> PathBuf {
        self.count += 1;
        self.folder.join(format!("{}.{ending}", self.count))
    }

    /// Swaps `file` for `new`, or, for `only_new`, only if there is none. The file, any link
    /// followed, and the one before it.
    fn swap(&mut self, file: &Path, new: New<'_>, only_new: bool) -> Result<(PathBuf, Option<PathBuf>), Stuck> {
        #[cfg(test)]
        tests::refuse()?;
        self.made_folder_beside()?;
        // A link stays one: the file it leads to is swapped.
        let file = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
        let there = match std::fs::metadata(&file) {
            Ok(_) if only_new => return Err(Error::from(ErrorKind::AlreadyExists).into()),
            Ok(there) => Some(there),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let written = match new {
            New::Text(_) => self.beside("new"),
            New::File(from) => from.to_path_buf(),
        };
        let swapped = self.swap_in(&file, there, &written, new, only_new);
        if swapped.is_err() && matches!(new, New::Text(_)) {
            let _ = std::fs::remove_file(&written);
        }
        swapped.map(|was| (file, was))
    }

    fn swap_in(&mut self, file: &Path, there: Option<Metadata>, written: &Path, new: New<'_>, only_new: bool) -> Result<Option<PathBuf>, Stuck> {
        if let New::Text(text) = new {
            write_through(written, text.as_bytes())?;
        }
        let Some(there) = there else {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            // Linked rather than moved, since a move would go over a file that came meanwhile.
            if only_new {
                match std::fs::hard_link(written, file) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(written);
                        return Ok(None);
                    }
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(error.into()),
                    // A disk without links.
                    Err(_) => {}
                }
            }
            moved(written, file)?;
            return Ok(None);
        };
        // Asked of the file itself, since one that may not be written could still be swapped.
        let may_write = || File::options().write(true).open(file).map(drop);
        if there.permissions().readonly() { may_write()? } else { self.patiently(may_write)? }
        std::fs::set_permissions(written, there.permissions())?;
        let was = self.beside("was");
        std::fs::hard_link(file, &was).or_else(|_| std::fs::copy(file, &was).map(drop))?;
        if let Err(stuck) = self.patiently(|| moved(written, file)) {
            let _ = std::fs::remove_file(&was);
            return Err(stuck);
        }
        Ok(Some(was))
    }

    /// Does `work`, tried until the step has tried for [`PATIENCE`].
    fn patiently(&self, work: impl Fn() -> std::io::Result<()>) -> Result<(), Stuck> {
        patiently(&self.tried_since, work)
    }

    /// Puts back what was done, the last first. What couldn't be.
    fn back(&mut self) -> Vec<String> {
        if let Some((_, step)) = &self.step {
            self.kept = false;
            step.take_back();
        }
        self.tried_since.take();
        let mut left = Vec::new();
        while let Some(done) = self.done.pop() {
            let (key, back) = match done {
                Done::File { key, file, was: Some(was) } => (key, self.patiently(|| moved(&was, &file)).map_err(|stuck| stuck.error)),
                Done::File { key, file, was: None } => (key, self.patiently(|| std::fs::remove_file(&file)).map_err(|stuck| stuck.error)),
                Done::Folder { key, folder } => (key, std::fs::remove_dir_all(folder).or_else(|error| if error.kind() == ErrorKind::NotFound { Ok(()) } else { Err(error) })),
                Done::NewDraft { key, folder } => (key, crate::library_drafts::remove_draft(&folder)),
                Done::Draft { key, from, to } => (key, crate::library_drafts::move_draft(&to, &from)),
            };
            if let Err(error) = back {
                log::warn!("`{key}` couldn't be put back as it was before a step that wasn't done: {error}");
                left.push(key);
            }
        }
        left
    }
}

impl Drop for Files<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            log::error!("a step couldn't be saved: {error}");
        }
        self.back();
    }
}

fn already_there(key: &str) -> OperationError {
    OperationError::new(crate::error::ErrorKind::AlreadyExists, format!("`{key}` already exists: choose another path, or delete it first"))
}

/// Writes `file` and has the disk keep it.
fn write_through(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut written = File::create(file)?;
    written.write_all(bytes)?;
    written.sync_all()
}

/// Moves the file `from` over `to`. A folder that is a disk of its own, or `.crabsim` a link to
/// one, can't be moved into: there it is written once more, under a hidden name beside `to`.
fn moved(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {
            let beside = to.with_file_name(format!(".{}.saving", to.file_name().and_then(|name| name.to_str()).unwrap_or("file")));
            let over = std::fs::copy(from, &beside).and_then(|_| File::options().write(true).open(&beside)?.sync_all()).and_then(|()| std::fs::rename(&beside, to));
            if over.is_err() {
                let _ = std::fs::remove_file(&beside);
            }
            over?;
            let _ = std::fs::remove_file(from);
            Ok(())
        }
        done => done,
    }
}

/// Whether `error` is what Windows says of a file another program has open: that it is shared
/// (32), that a part is locked (33) or, of one to be replaced, that access is denied (5).
fn is_in_use(error: &Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, Source};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    thread_local! {
        /// Which of the files saved next is refused, counted from 1.
        static REFUSED: Cell<usize> = const { Cell::new(0) };
    }

    /// Refuses a file as a full disk would, once, when its turn has come.
    pub(super) fn refuse() -> std::io::Result<()> {
        let turn = REFUSED.get();
        REFUSED.set(turn.saturating_sub(1));
        if turn == 1 { Err(Error::other("the disk is full")) } else { Ok(()) }
    }

    struct Place {
        root: PathBuf,
        user: Catalogue,
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl Place {
        /// A models folder or a crabsim file with `line.json`, which uses the library conveyors
        /// installed in a crabsim home of its own.
        fn new(name: &str, in_file: bool) -> Place {
            let root = std::env::temp_dir().join(format!("crabsim-saving-{name}-{in_file}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let version = root.join("home/libraries/conveyors/v1");
            std::fs::create_dir_all(&version).unwrap();
            std::fs::create_dir_all(root.join("models")).unwrap();
            let library = json!({ "format_version": 1, "name": "conveyors", "version": 1, "classes": [{ "name": "Belt", "parent": "Station" }] });
            std::fs::write(version.join("library.json"), library.to_string()).unwrap();
            let project = root.join(if in_file { "models/line.crabsim" } else { "models" });
            if in_file {
                crate::make_file(&project).unwrap();
            }
            let mut settings = Settings::new(project, Source::Cli);
            settings.home = Some(root.join("home"));
            let place = Place { user: Catalogue::open(settings).unwrap(), root };
            let line = json!({ "format_version": 3, "libraries": { "conveyors": 1 }, "instances": [{ "name": "Work", "class": "conveyors/Belt", "position": { "x": 0, "y": 0 } }] });
            place.ok("write_model", json!({ "path": "line.json", "text": line.to_string() }));
            place
        }

        fn ok(&self, operation: &str, input: Value) -> Value {
            self.user.call(operation, input).unwrap_or_else(|error| panic!("{operation}: {error}"))
        }

        /// Every file of the project, but crabsim's own.
        fn files(&self) -> BTreeMap<String, String> {
            let tree = self.user.folder().tree();
            let files = crate::contents::files_of(tree).into_iter().filter(|file| !file.starts_with(".crabsim/"));
            files.map(|file| (file.clone(), tree.read_text(&file).unwrap())).collect()
        }

        fn history(&self) -> Value {
            self.ok("get_history", json!({ "path": "line.json" }))
        }

        fn being_saved(&self) -> usize {
            // A crabsim file has nothing beside it.
            std::fs::read_dir(self.root.join("models/.crabsim").join(SAVING_FOLDER)).map_or(0, Iterator::count)
        }

        /// Calls `operation` with its first file refused, then its second and so on, each time
        /// leaving everything as it was, until it saves them all, which are `files`.
        /// In a crabsim file making or moving a draft is refused in its turn too.
        fn refused_at_each(&self, operation: &str, input: Value, files: usize, nothing: &str) {
            let (before, history) = (self.files(), self.history());
            for turn in 1..=files {
                REFUSED.set(turn);
                let Err(error) = self.user.call(operation, input.clone()) else { panic!("{operation} saves fewer files than {files}") };
                assert!(error.message.ends_with(&format!(": the disk is full. {nothing}")) && error.message.contains("can't be "), "{operation}: {}", error.message);
                assert_eq!(self.files(), before, "{operation}, file {turn}");
                assert_eq!(self.history(), history, "{operation}, file {turn}");
                assert_eq!(self.being_saved(), 0, "{operation}, file {turn}");
            }
            REFUSED.set(files + 1);
            self.ok(operation, input);
            assert_eq!(REFUSED.replace(0), 1, "{operation} saves more files than {files}");
            assert_ne!(self.files(), before);
            assert_eq!(self.being_saved(), 0);
        }
    }

    #[test]
    fn a_step_saves_every_file_or_none() {
        every_file_or_none(false);
    }

    #[test]
    fn a_step_in_a_crabsim_file_saves_every_file_or_none() {
        every_file_or_none(true);
    }

    fn every_file_or_none(in_file: bool) {
        let place = Place::new("rollback", in_file);
        let moved = usize::from(in_file);
        let nothing = "Nothing was changed";
        // The draft's library file, its moves and the model, and in a crabsim file the draft made.
        let rename = json!({ "path": "line.json", "library": "conveyors", "name": "Belt", "to": "Band" });
        place.refused_at_each("rename_class", rename, 3 + moved, nothing);
        let draft = "libraries/conveyors/drafts/line/library.json";
        assert!(place.files().contains_key(draft));
        // Undone and redone, the draft still there.
        place.refused_at_each("undo_model", json!({ "path": "line.json" }), 3, "Nothing was undone");
        place.refused_at_each("redo_model", json!({ "path": "line.json" }), 3, "Nothing was redone");
        // The first file of a draft's code: its manifest, a lib.rs to start from, the library's
        // list of modules and the file itself.
        let code = json!({ "path": "line.json", "library": "conveyors", "module": "conveyors", "file": "src/sorting.rs", "text": "// sorts" });
        place.refused_at_each("write_code", code, 4, nothing);
        // The model alone, whose draft is set aside before it, and comes back.
        place.refused_at_each("discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }), 1 + moved, nothing);
        assert!(!place.files().contains_key(draft));
        place.refused_at_each("undo_model", json!({ "path": "line.json" }), 3 + moved, "Nothing was undone");
        place.refused_at_each("copy_model", json!({ "from": "line.json", "to": "copies/line.json" }), 1 + moved, nothing);
        place.refused_at_each("delete_model", json!({ "path": "copies/line.json" }), 1 + moved, nothing);
        place.refused_at_each("set_layout", json!({ "path": "layouts/hall.json", "description": "Hall 3" }), 1, nothing);
    }

    #[test]
    fn what_a_stopped_save_left_goes_with_the_next() {
        let place = Place::new("left", false);
        let saving = place.root.join("models/.crabsim").join(SAVING_FOLDER);
        std::fs::create_dir_all(&saving).unwrap();
        std::fs::write(saving.join("1.new"), "{\"format_ver").unwrap();
        assert_eq!(place.being_saved(), 1);
        place.ok("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Work", "position": { "x": 5, "y": 0 } }] }));
        assert_eq!(place.being_saved(), 0);
    }

    /// A measurement, printed: `cargo test --release -p crabsim-catalogue --lib -- --ignored --nocapture how_long`.
    /// The save alone, its history with it, without reading or checking the model.
    #[test]
    #[ignore = "a measurement, printed: run it on demand in release"]
    fn how_long_a_save_takes() {
        let demo: Value = serde_json::from_str(include_str!("../../models/demo.json")).unwrap();
        for copies in [1, 429, 640] {
            for in_file in [false, true] {
                let place = Place::new(&format!("speed-{copies}"), in_file);
                let mut model = demo.clone();
                for list in ["instances", "connections"] {
                    let one = demo[list].as_array().unwrap();
                    let all = (0..copies).flat_map(|copy| {
                        one.iter().cloned().map(move |mut entry| {
                            for name in ["name", "from", "to"] {
                                if let Some(value) = entry.get(name).and_then(Value::as_str) {
                                    entry[name] = json!(format!("Copy {copy}: {value}"));
                                }
                            }
                            if let Some(stream) = entry["stream"].as_u64() {
                                entry["stream"] = json!(stream + 100 * copy);
                            }
                            entry
                        })
                    });
                    model[list] = all.collect();
                }
                place.ok("write_model", json!({ "path": "large.json", "text": model.to_string() }));
                let text = place.files()["large.json"].clone();
                let mut times = Vec::new();
                for n in 0..40 {
                    let after = text.replacen("{", &format!("{{\n  \"description\": \"{n}\","), 1);
                    let mut opened = crate::step::open(&place.user, "large.json", crate::checks::Purpose::Step, Default::default()).unwrap();
                    let start = std::time::Instant::now();
                    assert_eq!(opened.save(&after, (crate::history::Kind::Change, n.to_string()), &[]).unwrap(), None);
                    times.push(start.elapsed());
                }
                times.sort();
                let start = std::time::Instant::now();
                place.ok("undo_model", json!({ "path": "large.json" }));
                let undo = start.elapsed();
                let project = if in_file { "models/line.crabsim" } else { "models" };
                let start = std::time::Instant::now();
                let mut settings = Settings::new(place.root.join(project), Source::Cli);
                settings.home = Some(place.root.join("home"));
                let again = Catalogue::open(settings).unwrap();
                let open = start.elapsed();
                again.folder().tree().read_text("large.json").unwrap();
                let read = start.elapsed() - open;
                println!("{} kB in a {}: a save {:.1?}, 95% {:.1?}, longest {:.1?}; an undo {undo:.1?}; opening {open:.1?}, then reading it {read:.1?}", text.len() / 1000, if in_file { "file" } else { "folder" }, times[20], times[38], times[39]);
            }
        }
    }

    /// A measurement, printed as the one above: what the user's saves cost with "Save
    /// automatically" off, in a project of many models with a full history each.
    #[test]
    #[ignore = "a measurement, printed: run it on demand in release"]
    fn how_long_the_first_unsaved_change_takes() {
        let place = Place::new("speed-by-hand", true);
        let model = include_str!("../../models/demo.json");
        let catalogue = |source| {
            let mut settings = Settings::new(place.root.join("models/line.crabsim"), source);
            settings.home = Some(place.root.join("home"));
            Catalogue::open(settings).unwrap()
        };
        let window = catalogue(Source::Ui);
        let ok = |name: &str, input: Value| window.call(name, input).unwrap();
        for n in 0..100 {
            ok("write_model", json!({ "path": format!("model-{n}.json"), "text": model }));
        }
        let change = |model: usize, n: usize| {
            let start = std::time::Instant::now();
            ok("set_model_description", json!({ "path": format!("model-{model}.json"), "description": format!("{model}, {n}") }));
            start.elapsed()
        };
        for model in 0..100 {
            for n in 0..200 {
                change(model, n);
            }
        }
        let mut automatic: Vec<_> = (0..20).map(|n| change(n, 1_000)).collect();
        ok("set_saving", json!({ "automatic": false }));
        let (mut first, mut next, mut saves, mut discards) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for n in 0..20 {
            first.push(change(n, 2_000));
            next.push(change(n, 3_000));
            let start = std::time::Instant::now();
            if n % 2 == 0 {
                ok("save_project", json!({}));
                saves.push(start.elapsed());
            } else {
                ok("discard_unsaved", json!({}));
                discards.push(start.elapsed());
            }
        }
        for (what, times) in [("a change, saved at once", &mut automatic), ("the first unsaved change", &mut first), ("the next", &mut next), ("Save", &mut saves), ("Don't save", &mut discards)] {
            times.sort();
            println!("100 models of 200 changes each: {what} {:.1?}, longest {:.1?}", times[times.len() / 2], times[times.len() - 1]);
        }
    }

    /// A measurement, printed as the ones above: what a crabsim file adds each time code reads a CSV
    /// file, whose content it keeps, after looking whether the user was asked about its code.
    #[test]
    #[ignore = "a measurement, printed: run it on demand in release"]
    fn how_long_keeping_a_csv_file_takes() {
        let place = Place::new("speed-csv", true);
        let file = place.user.folder().file().unwrap();
        for module in 0..10u32 {
            let code: Vec<u8> = (0..500_000u32).map(|n| (n.wrapping_mul(2_654_435_761 + module) >> 24) as u8).collect();
            file.put(&format!("code/module-{module}.wasm"), &code, false).unwrap();
        }
        for at in ["first", "next"] {
            let start = std::time::Instant::now();
            assert!(crate::unseen::code_is_seen(file));
            println!("10 modules, 5 MB: looked whether they were seen, {at} {:.1?}", start.elapsed());
        }
        for rows in [100_000u32, 1_000_000, 10_000_000] {
            let text = |of: u32| (0..rows).map(|n| format!("Frame {},{}\n", n % 7, n.wrapping_mul(of) % 1_000)).collect::<String>().into_bytes();
            let (one, another) = (text(7919), text(104_729));
            for (what, bytes) in [("new", &one), ("the same", &one), ("changed", &another)] {
                let start = std::time::Instant::now();
                file.keep_csv("orders.csv", bytes).unwrap();
                println!("{:.1} MB of CSV, {what}: {:.1?}", bytes.len() as f64 / 1e6, start.elapsed());
            }
        }
    }
}
