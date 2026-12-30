//! The project: a crabsim file (ADR 0049), the one place crabsim's operations may touch. Model files
//! are named by their path inside it, and nothing an operation is given can reach outside it, through
//! `..` or an absolute path, or into crabsim's own `.crabsim` there.
//!
//! It is also the one way to the project's files: they are read from its `tree`, by their paths
//! inside, and changed through `saving::Files` or the few functions here, for what is no step of a
//! history. What is crabsim's own for this computer, such as claims and locks, lies in its
//! `work_folder`, which is on the disk, and CSV files and exports lie beside the file (`beside.rs`).

use crate::beside::{is_exports_folder, Beside};
use crate::contents::Contents;
use crate::crabsim_file::CrabsimFile;
use crate::error::{ErrorKind, OperationError};
use crate::store::StoreAt;
use crabsim_model::TreeFolder;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// crabsim's own folder in a project's tree, and in a folder crabsim once worked on.
pub const CRABSIM_FOLDER: &str = ".crabsim";

/// Git's own folder, or in a worktree its file.
pub(crate) const GIT_FOLDER: &str = ".git";

/// The folder inside a project's work folder holding each agent's drafts (spec issue 251): a folder per agent,
/// named as its claims show it, from which `write_model`, the change operations and `run_commands` load a
/// `file`.
pub const DRAFTS_FOLDER: &str = "drafts";

/// The project in an open crabsim file.
#[derive(Debug, Clone)]
pub struct Project {
    /// Its files.
    tree: TreeFolder,
    /// The folder the crabsim file lies in.
    beside: Beside,
    file: Arc<CrabsimFile>,
}

impl Project {
    pub(crate) fn new(file: Arc<CrabsimFile>) -> Result<Project, OperationError> {
        let folder = file.path().parent().ok_or_else(|| OperationError::not_found("the crabsim file lies in no folder"))?.to_path_buf();
        Ok(Project { tree: TreeFolder::new(file.tree()), beside: Beside::at(folder), file })
    }

    /// The crabsim file's own path, canonical.
    pub fn path(&self) -> &Path {
        self.file.path()
    }

    /// The crabsim file.
    pub(crate) fn file(&self) -> &Arc<CrabsimFile> {
        &self.file
    }

    /// Where the results store is.
    pub(crate) fn store_at(&self) -> StoreAt {
        StoreAt::new(self.file.database().clone(), self.file.when().cloned())
    }

    /// Its files, read by their paths inside.
    pub fn tree(&self) -> &TreeFolder {
        &self.tree
    }

    /// The folder the crabsim file lies in, canonical, where CSV files, exports and libraries sent as
    /// files lie beside it.
    pub fn root(&self) -> &Path {
        self.beside.folder()
    }

    /// That folder, as the operations read and write files there.
    pub(crate) fn beside(&self) -> &Beside {
        &self.beside
    }

    /// crabsim's own folder for the project on this computer, in crabsim's home, with claims, locks,
    /// agents' drafts and what a run's code wrote: what operations and agents' texts call `.crabsim/`.
    pub fn work_folder(&self) -> PathBuf {
        self.file.work().to_path_buf()
    }

    /// The drafts folder of the agent named `agent`, such as `claude-code`, which may not exist
    /// yet: `drafts/<agent>/` in the work folder, the name made safe as a folder's.
    pub fn drafts_folder(&self, agent: &str) -> PathBuf {
        drafts_folder_in(&self.work_folder(), agent)
    }

    /// The draft `file` in the drafts folder of `agent`, which must exist: `file` must be
    /// relative and stay inside that folder after following links.
    pub fn draft_file(&self, agent: &str, file: &str) -> Result<PathBuf, OperationError> {
        let folder = self.drafts_folder(agent);
        let refused = || {
            OperationError::new(
                ErrorKind::OutsideProject,
                format!("`{file}` is outside your drafts folder {}: name a file inside it, such as `line.json`, without `..`", folder.display()),
            )
        };
        let given = Path::new(file);
        let mut relative = PathBuf::new();
        for part in given.components() {
            match part {
                Component::Normal(name) if !name.to_string_lossy().contains(':') => relative.push(name),
                Component::CurDir => {}
                _ => return Err(refused()),
            }
        }
        if relative.as_os_str().is_empty() || given.is_absolute() || given.has_root() {
            return Err(refused());
        }
        let full = folder.join(&relative);
        let real = std::fs::canonicalize(&full).map_err(|_| OperationError::not_found(format!("there is no draft `{file}` in your drafts folder {}", folder.display())))?;
        let root = std::fs::canonicalize(&folder).map_err(|_| refused())?;
        if !real.starts_with(&root) || !real.is_file() {
            return Err(refused());
        }
        Ok(real)
    }

    /// The model file at `path` in the project, which may not exist yet: a place in `tree`. `path`
    /// must be relative, stay inside, end in `.json` and keep out of `.crabsim`.
    pub fn model_file(&self, path: &str) -> Result<PathBuf, OperationError> {
        model_path(path).map(|relative| self.tree.place().join(relative))
    }

    /// `model_file`, as its path in `tree`.
    pub(crate) fn model_key(&self, path: &str) -> Result<String, OperationError> {
        self.model_file(path).map(|file| self.kept_as(&file))
    }

    /// `subfolder`, as its path in `tree`: that of any file or folder an operation names, or of the
    /// whole project for an empty path.
    pub(crate) fn key(&self, path: &str) -> Result<String, OperationError> {
        self.subfolder(path).map(|file| self.kept_as(&file))
    }

    /// `name_of`, by the capitals the crabsim file keeps it with, where they make no other file.
    fn kept_as(&self, full: &Path) -> String {
        let name = self.name_of(full);
        self.file.kept_as(&name).unwrap_or(name)
    }

    /// The path in `tree` of what lies at `place` (`TreeFolder::place`), if that is in this project
    /// rather than in crabsim's home.
    pub(crate) fn key_at(&self, place: &Path) -> Option<String> {
        place.strip_prefix(self.tree.place()).is_ok().then(|| self.name_of(place))
    }

    /// Every file ending in `.json` in the folder called `start`, a path in `tree`, and those in it,
    /// but where no model file may be.
    pub(crate) fn json_files(&self, start: &str) -> Result<Vec<String>, OperationError> {
        let all = self.file.all_in(start).map_err(|error| OperationError::run_error(format!("a folder can't be listed: {error}")))?;
        Ok(all.into_iter().filter(|path| model_path(path).is_ok()).collect())
    }

    /// Writes the file called `key`, whole or not at all, outside any step: a built module, or a
    /// file of crabsim's own.
    pub(crate) fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.file.put(key, bytes, false)
    }

    /// Makes the folder called `key`, which isn't there, hold `contents`, whole or not at all.
    pub(crate) fn make_folder(&self, key: &str, contents: &Contents) -> std::io::Result<()> {
        self.file.put_folder(key, contents)
    }

    /// Removes the file or folder called `key` with all in it.
    pub(crate) fn remove(&self, key: &str) -> std::io::Result<()> {
        self.file.remove(key)
    }

    /// Where the crate in `sources`, of the project or of crabsim's home, lies on the disk, for
    /// Rust's compiler, which works on files alone.
    pub(crate) fn crate_on_disk(&self, sources: &TreeFolder) -> std::io::Result<PathBuf> {
        match self.key_at(&sources.place()) {
            Some(key) => self.file.unpack(&key),
            None => Ok(sources.place()),
        }
    }

    /// The subfolder at `path` in the project, or the whole of it for an empty path.
    pub fn subfolder(&self, path: &str) -> Result<PathBuf, OperationError> {
        let relative = relative_path(path)?;
        if relative.components().next().is_some_and(|first| is_exports_folder(first.as_os_str())) {
            return Err(outside(path));
        }
        Ok(self.tree.place().join(relative))
    }

    /// `full`, a place in the project or beside it, as an operation names it: relative, with `/`
    /// between parts. One elsewhere, such as in its work folder, whole.
    pub fn name_of(&self, full: &Path) -> String {
        let Ok(relative) = full.strip_prefix(self.tree.place()).or_else(|_| full.strip_prefix(self.root())) else { return full.display().to_string() };
        relative.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
    }
}

/// `path` as a relative path made only of plain names, or why not.
pub(crate) fn relative_path(path: &str) -> Result<PathBuf, OperationError> {
    let given = Path::new(path);
    let mut relative = PathBuf::new();
    for part in given.components() {
        match part {
            Component::Normal(name) if is_work_folder(name) => return Err(outside(path)),
            // A name with `:` is a drive (`C:model.json`) or a stream (`line.json:x`) on Windows,
            // and can't be made there, so it is refused on every system alike (#203).
            Component::Normal(name) if name.to_string_lossy().contains(':') => return Err(outside(path)),
            Component::Normal(name) => relative.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(outside(path)),
        }
    }
    // A Windows path such as `C:model.json` has a prefix but no root, so check both ways.
    if given.is_absolute() || given.has_root() {
        return Err(outside(path));
    }
    Ok(relative)
}

/// The path of a model file an operation names as `path`, relative, or why there can't be one.
pub(crate) fn model_path(path: &str) -> Result<PathBuf, OperationError> {
    let relative = relative_path(path)?;
    // The macros live beside the models, but aren't one.
    if relative == Path::new(crate::macros::MACROS_FILE) {
        return Err(OperationError::invalid_input(format!("`{path}` holds the macros, which list_macros, save_macro and remove_macro change: it isn't a model file")));
    }
    if !relative.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json")) {
        return Err(OperationError::invalid_input(format!("`{path}` isn't a model file: model files end in .json")));
    }
    let first = relative.components().next().map(|first| first.as_os_str());
    if first.is_some_and(is_exports_folder) {
        return Err(outside(path));
    }
    if first.is_some_and(is_libraries_folder) {
        return Err(in_libraries(path));
    }
    Ok(relative)
}

/// The drafts folder of the agent named `agent` in `work`, a project's `work_folder`, as
/// `Project::drafts_folder` gives it, for a front-end telling the agent where it is.
pub fn drafts_folder_in(work: &Path, agent: &str) -> PathBuf {
    work.join(DRAFTS_FOLDER).join(folder_name(agent))
}

/// An agent's name as a folder's: letters, digits, `.`, `-` and `_` kept, anything else a `-`, so
/// a name can't lead out of the drafts folder.
pub fn folder_name(agent: &str) -> String {
    let name: String = agent.trim().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect();
    let name = name.trim_matches('.');
    if name.is_empty() { "agent".to_string() } else { name.to_string() }
}

pub(crate) fn is_work_folder(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case(CRABSIM_FOLDER)
}

/// Whether a name is the project's copies of library versions (ADR 0040), which only
/// crabsim writes.
pub(crate) fn is_libraries_folder(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case(crabsim_model::LIBRARIES_FOLDER)
}

pub(crate) fn in_libraries(path: &str) -> OperationError {
    OperationError::invalid_input(format!(
        "`{path}` is in `{}/`, which holds the library versions the models use, as crabsim copies them: a model file can't be there. Read a library with get_library",
        crabsim_model::LIBRARIES_FOLDER
    ))
}

pub(crate) fn outside(path: &str) -> OperationError {
    OperationError::new(
        ErrorKind::OutsideProject,
        format!("`{path}` is outside the project: name a path inside it, such as `line.json` or `plant/line.json`, without `..`, and not in `.crabsim` or `exports`, which are for crabsim's own files and exports"),
    )
}
