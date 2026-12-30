//! Library folders (ADR 0049, spec issue 478, F9): folders the user names once per computer, such as
//! one on a network drive or synchronised to a team site, through which libraries reach other
//! computers. Each version of a library lies there as one file, `<name>-v<N>.crablib`, written once
//! and never changed. crabsim's own home counts as the first of them.
//!
//! A library is told from another of its name by its id (`Held`), never by the name alone. The check
//! (`LibraryCheck`) looks for newer versions of the libraries a project uses and installs those it
//! finds in crabsim's home, so using one works as for any installed library, and without the folder.
//! No model changes until the user says so. Publishing puts the new version in the folder the library
//! lies in. A mark beside a library, `<name>.locked`, says who locked it, and nothing is published to
//! it while it is there.
//!
//! A folder on a drive that doesn't answer may keep whoever asks waiting for minutes, so each is
//! looked at in a thread of its own, and given up after `ANSWERS_WITHIN`.

use crate::crablib::{peek, Peek, CRABLIB_EXTENSION};
use crate::defaults::plain;
use crate::error::{ErrorKind, OperationError};
use crate::file_lock::Holder;
use crate::project::CRABSIM_FOLDER;
use crate::libraries::{draft_folder, installed_root, installed_versions, listed, places, Held, Kin, BUILT_IN_LIBRARY, STAYS_WAITING};
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation};
use crabsim_model::{LibraryPlaces, TreeFolder, LIBRARY_FILE};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

pub(crate) fn entries() -> Vec<Entry> {
    vec![
        entry::<GetLibraryFolders>(),
        entry::<AddLibraryFolder>(),
        entry::<RemoveLibraryFolder>(),
        entry::<CheckLibraries>(),
        entry::<SkipLibraryVersion>(),
        entry::<PutInLibraryFolder>(),
        entry::<LockLibrary>(),
    ]
}

/// In crabsim's home: the user's library folders.
pub const LIBRARY_FOLDERS_FILE: &str = "library-folders.json";

/// In the project, in crabsim's own folder: the versions of libraries the user skipped.
const SKIPPED_FILE: &str = "skipped-libraries.json";

/// The mark's file extension: `robots.locked`.
const LOCKED_EXTENSION: &str = "locked";

/// How long a folder is waited for.
const ANSWERS_WITHIN: Duration = Duration::from_secs(10);

// ---------- The user's list ----------

#[derive(Debug, Default, Serialize, Deserialize)]
struct KeptFile {
    folders: Vec<KeptFolder>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptFolder {
    folder: String,
    /// The libraries it held when it was last looked at, so publishing one isn't done without it
    /// while it can't be reached.
    #[serde(default)]
    seen: Vec<String>,
}

fn kept(home: &Path) -> Result<Vec<KeptFolder>, OperationError> {
    let file = home.join(LIBRARY_FOLDERS_FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(OperationError::run_error(format!("{} can't be read: {error}", file.display()))),
    };
    let kept: KeptFile = serde_json::from_str(&text).map_err(|error| OperationError::run_error(format!("{} isn't a list of library folders crabsim can read: {error}. Mend it, or remove the file to start a new list", file.display())))?;
    Ok(kept.folders)
}

/// Changes the list in `home` with `change`, one change at a time over every crabsim open.
fn change<T>(home: &Path, change: impl FnOnce(&mut Vec<KeptFolder>) -> Result<T, OperationError>) -> Result<T, OperationError> {
    let failed = |error: std::io::Error| OperationError::run_error(format!("the library folders can't be kept in {}: {error}", home.display()));
    std::fs::create_dir_all(home).map_err(failed)?;
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(home.join("library-folders.lock")).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let mut folders = kept(home)?;
    let changed = change(&mut folders)?;
    let mut text = serde_json::to_string_pretty(&KeptFile { folders }).expect("the folders always serialise");
    text.push('\n');
    crate::contents::write_file(&home.join(LIBRARY_FOLDERS_FILE), text.as_bytes()).map_err(failed)?;
    Ok(changed)
}

// ---------- Looking into the folders ----------

/// Who locked a library, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryLock {
    pub user: String,
    pub computer: String,
    /// In UTC, such as `2026-12-30T09:12:03Z`.
    pub at: String,
}

impl LibraryLock {
    /// The mark at `file`, if there is one. One that can't be read locks too.
    fn at(file: &Path) -> Option<LibraryLock> {
        let text = match std::fs::read_to_string(file) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            text => text.unwrap_or_default(),
        };
        let someone = || LibraryLock { user: "someone".to_string(), computer: "another computer".to_string(), at: String::new() };
        Some(serde_json::from_str(&text).unwrap_or_else(|_| someone()))
    }

    fn refusal(&self, library: &str, place: &str) -> OperationError {
        let at = if self.at.is_empty() { String::new() } else { format!(" at {}", self.at) };
        OperationError::new(
            ErrorKind::Locked,
            format!("library `{library}` is locked in {place}: {} did that on {}{at}. Nothing is published to it until someone unlocks it; the draft can be published as a library of your own under another name{STAYS_WAITING}", self.user, self.computer),
        )
    }
}

/// A library as one folder has it.
#[derive(Debug, Clone)]
struct OnShelf {
    versions: BTreeMap<u32, PathBuf>,
    /// What its newest version's file says, where that was asked for.
    newest: Option<Result<Peek, String>>,
    locked: Option<LibraryLock>,
}

impl OnShelf {
    fn held(&self) -> Held {
        self.newest.as_ref().and_then(|newest| newest.as_ref().ok()).map(|newest| newest.held.clone()).unwrap_or_default()
    }

    fn last(&self) -> u32 {
        self.versions.keys().last().copied().unwrap_or(0)
    }
}

/// A library folder as it was when last looked at.
#[derive(Debug, Clone)]
pub(crate) struct Shelf {
    folder: PathBuf,
    libraries: BTreeMap<String, OnShelf>,
}

/// Which libraries' files are looked into, over a network a small read each.
#[derive(Debug, Clone)]
enum Wanted {
    All,
    Named(Vec<String>),
}

fn file_name(library: &str, version: u32) -> String {
    format!("{library}-v{version}.{CRABLIB_EXTENSION}")
}

/// The library and version whose file is called `name`.
fn versioned(name: &str) -> Option<(&str, u32)> {
    let (library, version) = name.strip_suffix(&format!(".{CRABLIB_EXTENSION}"))?.rsplit_once("-v")?;
    let version = version.parse().ok().filter(|version| *version > 0)?;
    (crabsim_model::is_library_name(library) && file_name(library, version) == name).then_some((library, version))
}

impl Shelf {
    fn look(folder: &Path, wanted: &Wanted) -> Result<Shelf, String> {
        let mut shelf = Shelf { folder: folder.to_path_buf(), libraries: BTreeMap::new() };
        for entry in std::fs::read_dir(folder).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            if let Some((library, version)) = entry.file_name().to_str().and_then(versioned) {
                let there = shelf.libraries.entry(library.to_string()).or_insert_with(|| OnShelf { versions: BTreeMap::new(), newest: None, locked: None });
                there.versions.insert(version, entry.path());
            }
        }
        for (library, there) in &mut shelf.libraries {
            if matches!(wanted, Wanted::Named(named) if !named.contains(library)) {
                continue;
            }
            there.locked = LibraryLock::at(&mark(folder, library));
            let (version, file) = there.versions.last_key_value().expect("a library there has a version");
            there.newest = Some(match peek(file) {
                Ok(peek) if peek.library != *library || peek.version != *version => Err(format!("{} holds `{}` version {}", file.display(), peek.library, peek.version)),
                Ok(peek) => Ok(peek),
                Err(error) => Err(format!("{} can't be read: {error}", file.display())),
            });
        }
        Ok(shelf)
    }

    /// The folder, as the user is shown it.
    pub(crate) fn shown(&self) -> String {
        plain(&self.folder)
    }

    /// Puts version `version` of `library`, found in `places`, in the folder, and before it those
    /// published here since the folder's newest that it lacks. Refused, as a conflict, if someone put
    /// one there meanwhile: what is there is never written over.
    pub(crate) fn publish(&self, places: &LibraryPlaces, library: &str, version: u32) -> Result<(), OperationError> {
        let newest = self.libraries.get(library).map_or(0, OnShelf::last);
        for earlier in installed_versions(places, library).into_iter().filter(|earlier| (newest + 1..version).contains(earlier)) {
            self.put(places, library, earlier)?;
        }
        self.put(places, library, version)
    }

    fn put(&self, places: &LibraryPlaces, library: &str, version: u32) -> Result<(), OperationError> {
        let shown = self.shown();
        let failed = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => OperationError::new(ErrorKind::Conflict, format!("someone published `{library}` version {version} in {shown} meanwhile: publish again, as the version after it")),
            _ => OperationError::run_error(format!("`{library}` version {version} can't be put in {shown}: {error}")),
        };
        let target = self.folder.join(file_name(library, version));
        // Written beside its place under a name nobody reads or takes, so nobody sees half of it.
        let partial = self.folder.join(format!(".{library}-v{version}.{}.partial", crate::libraries::new_id(library)));
        crate::crablib::write(places, library, version, &partial)?;
        // A link is made only where there is nothing, where the drive knows links.
        let placed = match std::fs::hard_link(&partial, &target) {
            Ok(()) => Ok(()),
            Err(_) if target.exists() => Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(_) => std::fs::rename(&partial, &target),
        };
        let _ = std::fs::remove_file(&partial);
        placed.map_err(failed)
    }

    /// Removes the file just put in `folder` for a version that isn't published after all.
    pub(crate) fn take_back(folder: &Path, library: &str, version: u32) {
        let _ = std::fs::remove_file(folder.join(file_name(library, version)));
    }
}

/// The mark locking `library` in `folder`.
fn mark(folder: &Path, library: &str) -> PathBuf {
    folder.join(format!("{library}.{LOCKED_EXTENSION}"))
}

/// Each of `folders` as it is now, or why it can't be reached, in their order. Remembers in `home`
/// which libraries they hold.
fn look_at(home: &Path, folders: &[KeptFolder], wanted: Wanted, cancelled: &dyn Fn() -> bool) -> Result<Vec<(String, Result<Shelf, String>)>, OperationError> {
    let (answer, answers) = std::sync::mpsc::channel();
    for (place, kept) in folders.iter().enumerate() {
        let (answer, folder, wanted) = (answer.clone(), PathBuf::from(&kept.folder), wanted.clone());
        // Left alone if it never ends, as on a drive that is gone.
        let _ = std::thread::Builder::new().name("library folder".to_string()).spawn(move || answer.send((place, Shelf::look(&folder, &wanted))));
    }
    drop(answer);
    let mut looked: Vec<Result<Shelf, String>> = folders.iter().map(|_| Err(format!("it didn't answer within {} seconds", ANSWERS_WITHIN.as_secs()))).collect();
    let until = Instant::now() + ANSWERS_WITHIN;
    loop {
        if cancelled() {
            return Err(OperationError::new(ErrorKind::Cancelled, "the library folders weren't looked at to the end"));
        }
        let left = until.saturating_duration_since(Instant::now());
        match answers.recv_timeout(left.min(Duration::from_millis(100))) {
            Ok((place, shelf)) => looked[place] = shelf,
            Err(RecvTimeoutError::Timeout) if !left.is_zero() => {}
            Err(_) => break,
        }
    }
    let holds = |shelf: &Shelf| -> Vec<String> { shelf.libraries.keys().cloned().collect() };
    if folders.iter().zip(&looked).any(|(kept, shelf)| shelf.as_ref().is_ok_and(|shelf| holds(shelf) != kept.seen)) {
        // Only what publishing is refused by: not worth failing for.
        let _ = change(home, |list| {
            for (before, shelf) in folders.iter().zip(&looked) {
                if let (Ok(shelf), Some(kept)) = (shelf, list.iter_mut().find(|kept| kept.folder == before.folder)) {
                    kept.seen = holds(shelf);
                }
            }
            Ok(())
        });
    }
    Ok(folders.iter().map(|kept| kept.folder.clone()).zip(looked).collect())
}

// ---------- Publishing ----------

/// The folder `library` lies in, its newer versions installed here first, so a version published
/// there meanwhile counts as one published here. None if it lies in none. Refused if it is locked, or
/// if the folder that had it can't be reached, since the next version's number is then anyone's guess.
pub(crate) fn before_publishing(catalogue: &Catalogue, library: &str) -> Result<Option<Shelf>, OperationError> {
    let home = catalogue.home();
    let places = places(catalogue);
    let own = installed_root(home);
    if !places.installed_as(library).is_empty()
        && let Some(lock) = LibraryLock::at(&mark(&own, library))
    {
        return Err(lock.refusal(library, "crabsim"));
    }
    let folders = kept(home)?;
    if folders.is_empty() {
        return Ok(None);
    }
    let ours = Held::by(&places, library);
    if !ours.is_here() {
        // A new library, which lies nowhere yet.
        return Ok(None);
    }
    let looked = look_at(home, &folders, Wanted::Named(vec![library.to_string()]), &|| false)?;
    let mut lies_in = None;
    for (kept, (folder, shelf)) in folders.iter().zip(looked) {
        match shelf {
            Err(why) if kept.seen.iter().any(|seen| seen == library) => {
                return Err(OperationError::run_error(format!("`{library}` lies in the library folder {folder}, which can't be reached: {why}. It is published there, so publish once the folder can be reached, or take it off the list{STAYS_WAITING}")));
            }
            Ok(shelf) if lies_in.is_none() && shelf.libraries.get(library).is_some_and(|there| ours.kin(&there.held()) == Kin::Same) => lies_in = Some(shelf),
            _ => {}
        }
    }
    let Some(shelf) = lies_in else { return Ok(None) };
    let there = &shelf.libraries[library];
    if let Some(lock) = &there.locked {
        return Err(lock.refusal(library, &shelf.shown()));
    }
    let newest = installed_versions(&places, library).last().copied().unwrap_or(0);
    for (version, file) in there.versions.range(newest + 1..) {
        crate::crablib::bring(&places, home, file, library, *version, &ours)
            .map_err(|why| OperationError::run_error(format!("`{library}` version {version}, published in {} meanwhile, can't be installed: {why}{STAYS_WAITING}", shelf.shown())))?;
    }
    Ok(Some(shelf))
}

// ---------- The check ----------

/// The check for newer versions of the libraries a project uses (ADR 0049), made in a moment by
/// `Catalogue::library_check`. `run` may take long, so a front-end runs it in a thread of its own; it
/// doesn't need the catalogue, nor keep a crabsim file open.
#[derive(Debug, Clone)]
pub struct LibraryCheck {
    home: PathBuf,
    places: LibraryPlaces,
    /// Each library the project's models name, by name, with those models.
    used: BTreeMap<String, Vec<ModelUse>>,
    skipped: BTreeMap<String, u32>,
}

/// A model naming a library.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ModelUse {
    pub path: String,
    pub version: u32,
    /// Whether it uses its own draft of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
}

/// A library folder that can't be used now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FolderProblem {
    pub folder: String,
    pub problem: String,
}

/// Another library of the same name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AnotherLibrary {
    /// The library folder it lies in. Left out for crabsim, where it is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// False where nobody can tell whether it is another one: both are from before libraries had ids.
    pub certain: bool,
}

/// A library the project uses, and what is newer.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckedLibrary {
    pub library: String,
    /// The models that name it, each with the version it uses.
    pub models: Vec<ModelUse>,
    /// The newest version installed, if later than what one of `models` uses: use_library takes a
    /// model there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<u32>,
    /// Whether the user skipped `update`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
    /// The library folder it lies in, where its next version is published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<LibraryLock>,
    /// Where another library of its name is: it is never taken for this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<AnotherLibrary>,
    /// Why a newer version found can't be used, if one can't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckLibrariesOutput {
    /// Each library the project's models name, by name.
    pub libraries: Vec<CheckedLibrary>,
    /// The library folders that can't be reached.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<FolderProblem>,
}

fn skipped(project: &TreeFolder) -> BTreeMap<String, u32> {
    project.read_text(&format!("{CRABSIM_FOLDER}/{SKIPPED_FILE}")).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

impl Catalogue {
    /// The check for newer versions of the libraries the project uses, to `run` in a thread.
    pub fn library_check(&self) -> Result<LibraryCheck, OperationError> {
        let places = places(self);
        let mut used: BTreeMap<String, Vec<ModelUse>> = BTreeMap::new();
        crate::model_files::each_json_file(self, "", |path, text| {
            // Most files name none, and needn't be read as JSON.
            if !text.contains("\"libraries\"") || !crate::model_files::is_model_text(text) {
                return;
            }
            for (library, version) in crabsim_model::libraries_named(text) {
                let draft = places.project.has_file(&format!("{}/{LIBRARY_FILE}", draft_folder(&path, &library)));
                used.entry(library).or_default().push(ModelUse { path: path.clone(), version, draft });
            }
        })?;
        used.values_mut().for_each(|models| models.sort_by(|a, b| a.path.cmp(&b.path)));
        Ok(LibraryCheck { home: self.home().to_path_buf(), skipped: skipped(&places.project), places, used })
    }

    /// Runs the check in a thread nobody waits for, if the user has library folders, for a front-end
    /// that shows no libraries itself, so an agent finds newer versions installed.
    pub fn check_libraries_aside(&self) {
        if !kept(self.home()).is_ok_and(|folders| !folders.is_empty()) {
            return;
        }
        if let Ok(check) = self.library_check() {
            let _ = std::thread::Builder::new().name("library check".to_string()).spawn(move || check.run(&|| false).inspect_err(|error| log::warn!("newer libraries weren't looked for: {error}")));
        }
    }
}

impl LibraryCheck {
    /// Looks for newer versions and installs those it finds. Refused as `cancelled` once `cancelled`
    /// says so.
    pub fn run(&self, cancelled: &dyn Fn() -> bool) -> Result<CheckLibrariesOutput, OperationError> {
        let mut found = CheckLibrariesOutput { libraries: Vec::new(), folders: Vec::new() };
        let folders = if self.used.is_empty() { Vec::new() } else { kept(&self.home)? };
        let mut shelves = Vec::new();
        for (folder, shelf) in look_at(&self.home, &folders, Wanted::Named(self.used.keys().cloned().collect()), cancelled)? {
            match shelf {
                Ok(shelf) => shelves.push(shelf),
                Err(problem) => found.folders.push(FolderProblem { folder, problem }),
            }
        }
        for (library, models) in &self.used {
            if cancelled() {
                return Err(OperationError::new(ErrorKind::Cancelled, "the check for newer libraries ended early"));
            }
            found.libraries.push(self.of(library, models, &shelves));
        }
        Ok(found)
    }

    fn of(&self, library: &str, models: &[ModelUse], shelves: &[Shelf]) -> CheckedLibrary {
        let own = installed_root(&self.home);
        let ours = Held::by(&self.places, library);
        let mut checked = CheckedLibrary { library: library.to_string(), models: models.to_vec(), update: None, skipped: false, folder: None, locked: None, others: Vec::new(), problem: None };
        let another_here = self.places.another_installed(library).is_some();
        if another_here {
            checked.others.push(AnotherLibrary { folder: None, certain: true });
        } else {
            checked.locked = LibraryLock::at(&mark(&own, library));
        }
        // Every version the folders have of it, the first folder's before the others'.
        let mut there: BTreeMap<u32, &PathBuf> = BTreeMap::new();
        for shelf in shelves {
            let Some(on_shelf) = shelf.libraries.get(library) else { continue };
            if let Some(Err(why)) = &on_shelf.newest {
                checked.problem = Some(why.clone());
                continue;
            }
            match ours.kin(&on_shelf.held()) {
                Kin::Same => {
                    if checked.folder.is_none() {
                        checked.folder = Some(shelf.shown());
                        checked.locked = checked.locked.or(on_shelf.locked.clone());
                    }
                    on_shelf.versions.iter().for_each(|(version, file)| {
                        there.entry(*version).or_insert(file);
                    });
                }
                kin => checked.others.push(AnotherLibrary { folder: Some(shelf.shown()), certain: kin == Kin::Another }),
            }
        }
        let lowest = models.iter().map(|model| model.version).min().unwrap_or(0);
        let mut here = installed_versions(&self.places, library);
        let newest = there.keys().last().copied().max(here.last().copied()).unwrap_or(0);
        // An upgrade reads what every version on the way moved, so none may be missing.
        let mut reached = lowest;
        for version in lowest + 1..=newest {
            if !here.contains(&version) {
                let why = match there.get(&version) {
                    None => Some(format!("version {version} is nowhere to be found, and an upgrade to a later one needs it")),
                    Some(_) if another_here => Some(format!("version {version} is there, but another library called `{library}` is installed in crabsim, which can't have both")),
                    Some(file) => crate::crablib::bring(&self.places, &self.home, file, library, version, &ours).err().map(|why| format!("version {version} can't be installed: {why}")),
                };
                if why.is_some() {
                    checked.problem = why;
                    break;
                }
                here.push(version);
            }
            reached = version;
        }
        if reached > lowest {
            checked.update = Some(reached);
            checked.skipped = self.skipped.get(library).is_some_and(|skipped| reached <= *skipped);
        }
        checked
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckLibrariesInput {}

pub struct CheckLibraries;

impl Operation for CheckLibraries {
    const NAME: &'static str = "check_libraries";
    const DESCRIPTION: &'static str = "For the user: looks in the library folders, and in crabsim, for newer versions of the libraries the project's models use (ADR 0049), and installs those it finds in crabsim, so that they are there without the folder too. No model changes: use_library takes one to an `update`, and skip_library_version keeps it from being offered. A folder that can't be reached is named in `folders`.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = CheckLibrariesInput;
    type Output = CheckLibrariesOutput;

    fn run(catalogue: &Catalogue, _: CheckLibrariesInput) -> Result<CheckLibrariesOutput, OperationError> {
        catalogue.library_check()?.run(&|| false)
    }
}

// ---------- The folders and what lies in them ----------

/// A library in a library folder, or installed in crabsim.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FolderLibrary {
    pub library: String,
    pub versions: Vec<u32>,
    /// The newest version's file, which import_library installs. Left out for crabsim's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<LibraryLock>,
    /// Compared with the library of this name in the project, or else installed in crabsim: the same,
    /// another one that shares only the name, or unknown. Left out if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compared: Option<Kin>,
    /// Why its newest file can't be read, if so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LibraryFolderView {
    pub folder: String,
    /// Whether it is crabsim's own, which is always the first and stays on the list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// Why it can't be reached, if so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub libraries: Vec<FolderLibrary>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LibraryFoldersOutput {
    pub folders: Vec<LibraryFolderView>,
}

fn own_view(places: &LibraryPlaces, home: &Path) -> LibraryFolderView {
    let own = installed_root(home);
    let root = TreeFolder::from(&own);
    let names = root.folders().into_iter().filter(|name| crabsim_model::is_library_name(name));
    let libraries = names.filter_map(|library| {
        let versions = crabsim_model::versions_in(&root.folder(&library));
        let text = root.read_text(&format!("{library}/v{}/{LIBRARY_FILE}", versions.last()?)).ok();
        let read = text.map(|text| crabsim_model::load_library(&text));
        let ours = Held::in_folder(&places.copies(&library), &library);
        let compared = match places.another_installed(&library) {
            _ if !ours.is_here() => None,
            Some(_) => Some(Kin::Another),
            None => Some(ours.kin(&Held::in_folder(&root.folder(&library), &library))),
        };
        Some(FolderLibrary {
            versions,
            file: None,
            problem: read.as_ref().is_none_or(|read| read.is_err()).then(|| format!("its {LIBRARY_FILE} can't be read")),
            description: read.and_then(|read| read.ok()?.description),
            locked: LibraryLock::at(&mark(&own, &library)),
            compared,
            library,
        })
    });
    LibraryFolderView { folder: plain(&own), own: true, problem: None, libraries: libraries.collect() }
}

fn view(places: &LibraryPlaces, folder: String, shelf: Result<Shelf, String>) -> LibraryFolderView {
    let shelf = match shelf {
        Ok(shelf) => shelf,
        Err(problem) => return LibraryFolderView { folder, own: false, problem: Some(problem), libraries: Vec::new() },
    };
    let libraries = shelf.libraries.into_iter().map(|(library, there)| {
        let ours = Held::by(places, &library);
        let newest = there.newest.as_ref();
        FolderLibrary {
            compared: ours.is_here().then(|| ours.kin(&there.held())),
            file: there.versions.last_key_value().map(|(_, file)| plain(file)),
            description: newest.and_then(|newest| newest.as_ref().ok()?.description.clone()),
            problem: newest.and_then(|newest| newest.as_ref().err().cloned()),
            versions: there.versions.into_keys().collect(),
            locked: there.locked,
            library,
        }
    });
    LibraryFolderView { folder, own: false, problem: None, libraries: libraries.collect() }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetLibraryFoldersInput {
    /// False only lists the folders, at once: `libraries` is empty and `problem` left out.
    #[serde(default = "yes")]
    pub look: bool,
}

pub struct GetLibraryFolders;

impl Operation for GetLibraryFolders {
    const NAME: &'static str = "get_library_folders";
    const DESCRIPTION: &'static str = "For the user: this computer's library folders (ADR 0049), crabsim's own first, each with the libraries in it, their versions, who locked one, and whether it is the one of that name here. A folder that can't be reached says why.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: Audience = Audience::User;
    type Input = GetLibraryFoldersInput;
    type Output = LibraryFoldersOutput;

    fn run(catalogue: &Catalogue, input: GetLibraryFoldersInput) -> Result<LibraryFoldersOutput, OperationError> {
        let home = catalogue.home();
        if !input.look {
            let listed = |folder: String, own: bool| LibraryFolderView { folder, own, problem: None, libraries: Vec::new() };
            let folders = std::iter::once(listed(plain(&installed_root(home)), true)).chain(kept(home)?.into_iter().map(|kept| listed(kept.folder, false)));
            return Ok(LibraryFoldersOutput { folders: folders.collect() });
        }
        let places = places(catalogue);
        let mut folders = vec![own_view(&places, home)];
        folders.extend(look_at(home, &kept(home)?, Wanted::All, &|| false)?.into_iter().map(|(folder, shelf)| view(&places, folder, shelf)));
        Ok(LibraryFoldersOutput { folders })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LibraryFolderInput {
    /// The whole path of the folder, such as `S:\Simulation\Libraries`.
    pub folder: String,
}

#[derive(Serialize, JsonSchema)]
pub struct LibraryFolderListOutput {
    /// The library folders after the change, but crabsim's own, in the order they are looked at.
    pub folders: Vec<String>,
}

fn names_of(folders: &[KeptFolder]) -> Vec<String> {
    folders.iter().map(|kept| kept.folder.clone()).collect()
}

pub struct AddLibraryFolder;

impl Operation for AddLibraryFolder {
    const NAME: &'static str = "add_library_folder";
    const DESCRIPTION: &'static str = "For the user: names a folder, such as one on a network drive or synchronised to a team site, as a library folder for every project on this computer (ADR 0049). It must be there. Nothing is written into it: put_in_library_folder puts a library there.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = LibraryFolderInput;
    type Output = LibraryFolderListOutput;

    fn run(catalogue: &Catalogue, input: LibraryFolderInput) -> Result<LibraryFolderListOutput, OperationError> {
        let given = input.folder.trim();
        let path = Path::new(given);
        if !path.is_absolute() {
            return Err(OperationError::invalid_input(format!("`{given}` isn't the whole path of a folder, such as `S:\\Simulation\\Libraries`")));
        }
        let real = std::fs::canonicalize(path).map_err(|error| OperationError::not_found(format!("the folder {given} can't be reached: {error}")))?;
        if !real.is_dir() {
            return Err(OperationError::invalid_input(format!("{given} isn't a folder")));
        }
        if std::fs::canonicalize(catalogue.home()).is_ok_and(|home| real.starts_with(home)) {
            return Err(OperationError::invalid_input(format!("{given} is crabsim's own, which is always on the list")));
        }
        change(catalogue.home(), |folders| {
            if folders.iter().any(|kept| kept.folder == given || std::fs::canonicalize(&kept.folder).is_ok_and(|kept| kept == real)) {
                return Err(OperationError::new(ErrorKind::AlreadyExists, format!("{given} is a library folder already")));
            }
            folders.push(KeptFolder { folder: given.to_string(), seen: Vec::new() });
            Ok(LibraryFolderListOutput { folders: names_of(folders) })
        })
    }
}

pub struct RemoveLibraryFolder;

impl Operation for RemoveLibraryFolder {
    const NAME: &'static str = "remove_library_folder";
    const DESCRIPTION: &'static str = "For the user: takes a folder off this computer's list of library folders. The folder and what lies in it stay as they are, and so do the libraries installed here.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = LibraryFolderInput;
    type Output = LibraryFolderListOutput;

    fn run(catalogue: &Catalogue, input: LibraryFolderInput) -> Result<LibraryFolderListOutput, OperationError> {
        change(catalogue.home(), |folders| {
            let place = folders.iter().position(|kept| kept.folder == input.folder.trim()).ok_or_else(|| no_such_folder(&input.folder, folders))?;
            folders.remove(place);
            Ok(LibraryFolderListOutput { folders: names_of(folders) })
        })
    }
}

fn no_such_folder(folder: &str, folders: &[KeptFolder]) -> OperationError {
    let there = if folders.is_empty() { "none is on the list yet".to_string() } else { format!("there are {}", names_of(folders).join(", ")) };
    OperationError::not_found(format!("{folder} isn't a library folder: {there}"))
}

fn check_name(library: &str) -> Result<(), OperationError> {
    match crabsim_model::is_library_name(library) && library != BUILT_IN_LIBRARY {
        true => Ok(()),
        false => Err(OperationError::invalid_input(format!("`{library}` isn't a library's name"))),
    }
}

// ---------- Skipping a version ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkipLibraryVersionInput {
    pub library: String,
    /// The version not to offer, nor those before it.
    pub version: u32,
    /// False offers it again.
    #[serde(default = "yes")]
    pub skip: bool,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, JsonSchema)]
pub struct SkipLibraryVersionOutput {
    pub library: String,
    /// The newest version of it this project skips, if it skips one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<u32>,
}

pub struct SkipLibraryVersion;

impl Operation for SkipLibraryVersion {
    const NAME: &'static str = "skip_library_version";
    const DESCRIPTION: &'static str = "For the user: keeps check_libraries from offering this project a version of a library, and those before it, until a later one comes; `skip: false` offers it again. The project keeps the choice.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = SkipLibraryVersionInput;
    type Output = SkipLibraryVersionOutput;

    fn run(catalogue: &Catalogue, input: SkipLibraryVersionInput) -> Result<SkipLibraryVersionOutput, OperationError> {
        check_name(&input.library)?;
        if let Some(looking) = catalogue.looking() {
            return Err(OperationError::new(ErrorKind::OnlyLooking, looking.refusal("the choice can't be kept in it")));
        }
        let mut versions = skipped(catalogue.project().tree());
        if input.skip {
            versions.insert(input.library.clone(), input.version);
        } else if versions.get(&input.library).is_some_and(|skipped| *skipped >= input.version) {
            versions.remove(&input.library);
        }
        let text = serde_json::to_string_pretty(&versions).expect("versions always serialise") + "\n";
        catalogue.project().write(&format!("{CRABSIM_FOLDER}/{SKIPPED_FILE}"), text.as_bytes()).map_err(|error| OperationError::run_error(format!("the choice can't be kept: {error}")))?;
        Ok(SkipLibraryVersionOutput { skipped: versions.get(&input.library).copied(), library: input.library })
    }
}

// ---------- Putting a library in a folder ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PutInLibraryFolderInput {
    pub library: String,
    /// Which of the library folders, if there are several.
    pub folder: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct PutInLibraryFolderOutput {
    pub library: String,
    pub folder: String,
    /// The versions put there: those the folder didn't have.
    pub versions: Vec<u32>,
}

pub struct PutInLibraryFolder;

impl Operation for PutInLibraryFolder {
    const NAME: &'static str = "put_in_library_folder";
    const DESCRIPTION: &'static str = "For the user: puts every version of a library, installed or in the project, in a library folder (ADR 0049), each as one `.crablib` with what it builds on. Everyone with that folder is offered it from then on, and its next versions are published there too. Refused if another library of that name lies there.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::User;
    type Input = PutInLibraryFolderInput;
    type Output = PutInLibraryFolderOutput;

    fn run(catalogue: &Catalogue, input: PutInLibraryFolderInput) -> Result<PutInLibraryFolderOutput, OperationError> {
        let PutInLibraryFolderInput { library, folder } = input;
        check_name(&library)?;
        let (home, places) = (catalogue.home(), places(catalogue));
        let ours = Held::by(&places, &library);
        if !ours.is_here() {
            return Err(OperationError::not_found(format!("there is no library `{library}`, installed or in the project")));
        }
        let folders = kept(home)?;
        let chosen = match (&folder, folders.as_slice()) {
            (Some(folder), _) => folders.iter().find(|kept| kept.folder == folder.trim()).ok_or_else(|| no_such_folder(folder, &folders))?,
            (None, [only]) => only,
            (None, []) => return Err(OperationError::invalid_input("there is no library folder yet: name one with add_library_folder")),
            (None, _) => return Err(OperationError::invalid_input(format!("there are several library folders, so say which in `folder`: {}", names_of(&folders).join(", ")))),
        };
        let (_, shelf) = look_at(home, std::slice::from_ref(chosen), Wanted::Named(vec![library.clone()]), &|| false)?.remove(0);
        let shelf = shelf.map_err(|why| OperationError::run_error(format!("the library folder {} can't be reached: {why}", chosen.folder)))?;
        let mut there = Vec::new();
        if let Some(on_shelf) = shelf.libraries.get(&library) {
            if let Some(Err(why)) = &on_shelf.newest {
                return Err(OperationError::run_error(why.clone()));
            }
            let theirs = on_shelf.held();
            match ours.kin(&theirs) {
                Kin::Same => {}
                Kin::Another => return Err(OperationError::new(ErrorKind::AlreadyExists, format!("another library called `{library}` lies in {}: they share only the name, so publish this one as a library of its own under another name", chosen.folder))),
                Kin::Unknown => return Err(OperationError::new(ErrorKind::AlreadyExists, format!("a library called `{library}` lies in {}, and nobody can tell whether it is this one: import its file here, or put this one there under another name", chosen.folder))),
            }
            if let Some(lock) = &on_shelf.locked {
                return Err(lock.refusal(&library, &chosen.folder));
            }
            let differing: Vec<u32> = ours.hashes.iter().filter(|(version, hash)| theirs.hashes.get(version).is_some_and(|theirs| theirs != *hash)).map(|(version, _)| *version).collect();
            if !differing.is_empty() {
                return Err(OperationError::new(ErrorKind::Conflict, format!("`{library}` in {} has other files in version {} than here: someone published there what isn't here. Import its file, and answer which to keep", chosen.folder, listed(&differing))));
            }
            there.extend(on_shelf.versions.keys().copied());
        }
        let missing: Vec<u32> = installed_versions(&places, &library).into_iter().filter(|version| !there.contains(version)).collect();
        for version in &missing {
            shelf.put(&places, &library, *version)?;
        }
        let _ = change(home, |folders| {
            if let Some(kept) = folders.iter_mut().find(|kept| kept.folder == chosen.folder && !kept.seen.contains(&library)) {
                kept.seen.push(library.clone());
                kept.seen.sort();
            }
            Ok(())
        });
        Ok(PutInLibraryFolderOutput { library, folder: chosen.folder.clone(), versions: missing })
    }
}

// ---------- Locking ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LockLibraryInput {
    pub library: String,
    /// True locks it, false unlocks it.
    pub locked: bool,
    /// The library folder it lies in, crabsim's own too. Left out, the first library folder that has it,
    /// or else crabsim's own; unlocking then unlocks it in both.
    pub folder: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct LockLibraryOutput {
    pub library: String,
    /// Where it is locked, or was.
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<LibraryLock>,
}

pub struct LockLibrary;

impl Operation for LockLibrary {
    const NAME: &'static str = "lock_library";
    const DESCRIPTION: &'static str = "For the user: locks a library, so crabsim publishes nothing to it, or unlocks it (ADR 0049). The lock is a file beside the library naming who locked it and when: it keeps nobody out who can write there, and anyone who can may unlock it.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = LockLibraryInput;
    type Output = LockLibraryOutput;

    fn run(catalogue: &Catalogue, input: LockLibraryInput) -> Result<LockLibraryOutput, OperationError> {
        let LockLibraryInput { library, locked, folder } = input;
        check_name(&library)?;
        let (home, places) = (catalogue.home(), places(catalogue));
        let own = installed_root(home);
        let folders = kept(home)?;
        let ours = Held::by(&places, &library);
        let place = match folder.as_deref().map(str::trim) {
            Some(folder) if folder == plain(&own) => None,
            Some(folder) => {
                let kept = folders.iter().find(|kept| kept.folder == folder).ok_or_else(|| no_such_folder(folder, &folders))?;
                let (_, shelf) = look_at(home, std::slice::from_ref(kept), Wanted::Named(Vec::new()), &|| false)?.remove(0);
                let shelf = shelf.map_err(|why| OperationError::run_error(format!("the library folder {folder} can't be reached: {why}")))?;
                if !shelf.libraries.contains_key(&library) {
                    return Err(OperationError::not_found(format!("there is no library `{library}` in {folder}")));
                }
                Some(PathBuf::from(folder))
            }
            None => {
                let mut lies_in = None;
                for (kept, (folder, shelf)) in folders.iter().zip(look_at(home, &folders, Wanted::Named(vec![library.clone()]), &|| false)?) {
                    match shelf {
                        // Locking it here alone would keep nobody else from publishing.
                        Err(why) if lies_in.is_none() && kept.seen.contains(&library) => return Err(OperationError::run_error(format!("`{library}` lies in the library folder {folder}, which can't be reached: {why}"))),
                        Ok(shelf) if lies_in.is_none() && shelf.libraries.get(&library).is_some_and(|there| !ours.is_here() || ours.kin(&there.held()) == Kin::Same) => lies_in = Some(shelf.folder),
                        _ => {}
                    }
                }
                lies_in
            }
        };
        let place = place.unwrap_or(own);
        if place == installed_root(home) && !place.join(&library).is_dir() {
            return Err(OperationError::not_found(format!("there is no library `{library}` installed, or in a library folder")));
        }
        let (mark, shown) = (mark(&place, &library), plain(&place));
        let failed = |error: std::io::Error| OperationError::run_error(format!("`{library}` in {shown} can't be {}: {error}", if locked { "locked" } else { "unlocked" }));
        if !locked {
            // One locked here before it was put in a folder has its mark here.
            let own = (folder.is_none() && places.another_installed(&library).is_none()).then(|| self::mark(&installed_root(home), &library));
            for mark in std::iter::once(mark).chain(own) {
                match std::fs::remove_file(&mark) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(failed(error)),
                    _ => {}
                }
            }
            return Ok(LockLibraryOutput { library, folder: shown, locked: None });
        }
        let me = Holder::me(home);
        let lock = LibraryLock { user: me.user, computer: me.computer, at: crate::editing::iso(crate::editing::now_ms()) };
        let text = serde_json::to_string_pretty(&lock).expect("a lock always serialises") + "\n";
        // Whoever locked it first stays named.
        match std::fs::File::create_new(&mark) {
            Ok(mut file) => file.write_all(text.as_bytes()).map_err(failed)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(LockLibraryOutput { library, folder: shown, locked: LibraryLock::at(&mark) }),
            Err(error) => return Err(failed(error)),
        }
        Ok(LockLibraryOutput { library, folder: shown, locked: Some(lock) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_versions_own_file_name_counts() {
        assert_eq!(versioned("robots-v3.crablib"), Some(("robots", 3)));
        assert_eq!(versioned("welding_robots-v12.crablib"), Some(("welding_robots", 12)));
        for other in ["robots-v03.crablib", "robots-v0.crablib", "robots.crablib", "robots-v3 (1).crablib", "Robots-v3.crablib", ".robots-v3.1a.partial", "robots-v3.crablib.partial", "robots.locked"] {
            assert_eq!(versioned(other), None, "{other}");
        }
    }
}
