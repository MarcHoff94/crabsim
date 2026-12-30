//! The models folder: the one place crabsim's operations may touch. Model files are named by their
//! path inside it, and nothing an operation is given can reach outside it, through `..`, an
//! absolute path or a link, or into crabsim's own `.crabsim` folder there, or into `exports`,
//! where `export_model` alone writes, and only graph files.
//!
//! It is also the one way to the project's files (ADR 0049, spec issue 478 F3): they are read from
//! its `tree`, by their paths inside, and changed through `saving::Files` or the few functions
//! here, for what is no step of a history. What is crabsim's own for this computer, such as
//! claims and locks, lies in `crabsim_folder`, which is always on the disk.

use crate::contents::Contents;
use crate::crabsim_file::CrabsimFile;
use crate::error::{ErrorKind, OperationError};
use crate::store::StoreAt;
use crabsim_model::TreeFolder;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// crabsim's own folder inside the models folder, holding the results store.
pub const CRABSIM_FOLDER: &str = ".crabsim";

/// Git's own folder, or in a worktree its file.
pub(crate) const GIT_FOLDER: &str = ".git";

/// The folder inside `.crabsim` holding each agent's drafts (spec issue 251): a folder per agent,
/// named as its claims show it, from which `write_model`, the change operations and `run_commands` load a
/// `file`.
pub const DRAFTS_FOLDER: &str = "drafts";

/// The folder inside the models folder where `export_model` writes. Model operations can't reach
/// it, and nothing else is written there.
pub const EXPORTS_FOLDER: &str = "exports";

/// The only kinds of file written in `exports`.
const EXPORT_EXTENSIONS: [&str; 3] = ["cypher", "csv", "graphml"];

/// A models folder that passed the check for source code.
#[derive(Debug, Clone)]
pub struct ModelsFolder {
    /// Canonical, so every path inside it can be compared with it after following links.
    root: PathBuf,
    /// Its files.
    tree: TreeFolder,
    /// The crabsim file they are in (ADR 0049), or none for a folder on the disk.
    file: Option<Arc<CrabsimFile>>,
}

impl ModelsFolder {
    /// Opens `folder` as a models folder. Refused if it isn't a folder, or if it holds a
    /// `Cargo.toml`, a `.git` or any `.rs` file at any depth outside its `code/` folder, so
    /// crabsim's operations can't be pointed at a source tree, such as crabsim's own repository,
    /// by mistake.
    pub fn open(folder: &Path) -> Result<ModelsFolder, OperationError> {
        ModelsFolder::opened(folder, false)
    }

    fn opened(folder: &Path, may_be_a_clone: bool) -> Result<ModelsFolder, OperationError> {
        let root = std::fs::canonicalize(folder)
            .map_err(|error| OperationError::not_found(format!("the models folder {} can't be opened: {error}", folder.display())))?;
        if !root.is_dir() {
            return Err(OperationError::invalid_input(format!("the models folder {} isn't a folder", folder.display())));
        }
        if let Some(found) = source_code_in(&root, may_be_a_clone) {
            return Err(OperationError::invalid_input(format!(
                "{} looks like source code, not a models folder: it holds {}. Choose a folder of models without code",
                folder.display(),
                found.display()
            )));
        }
        Ok(ModelsFolder::at(root))
    }

    /// `open`, for a folder that is only read, to make a crabsim file of it: one may be a clone, with
    /// Git's own folder in it.
    pub(crate) fn to_read(folder: &Path) -> Result<ModelsFolder, OperationError> {
        ModelsFolder::opened(folder, true)
    }

    /// The folder a single model file is in, for a run of it alone: whatever else lies there.
    pub(crate) fn beside(folder: &Path) -> std::io::Result<ModelsFolder> {
        std::fs::canonicalize(folder).map(ModelsFolder::at)
    }

    fn at(root: PathBuf) -> ModelsFolder {
        ModelsFolder { tree: TreeFolder::from(&root), root, file: None }
    }

    /// The project in a crabsim file: its `root` is the folder the file lies in, where CSV files,
    /// exports and libraries sent as files lie beside it.
    pub(crate) fn in_file(file: Arc<CrabsimFile>) -> Result<ModelsFolder, OperationError> {
        let root = file.path().parent().ok_or_else(|| OperationError::not_found("the crabsim file lies in no folder"))?.to_path_buf();
        Ok(ModelsFolder { tree: TreeFolder::new(file.tree()), root, file: Some(file) })
    }

    /// Whether it is a crabsim file rather than a folder (ADR 0049).
    pub fn is_file(&self) -> bool {
        self.file.is_some()
    }

    /// The crabsim file's own path, if the project is in one.
    pub fn crabsim_file(&self) -> Option<&Path> {
        self.file.as_ref().map(|file| file.path())
    }

    /// The crabsim file the project is in, if it is in one.
    pub(crate) fn file(&self) -> Option<&Arc<CrabsimFile>> {
        self.file.as_ref()
    }

    /// Where the results store is.
    pub(crate) fn store_at(&self) -> StoreAt {
        match &self.file {
            Some(file) => StoreAt::File(file.database().clone(), file.when().cloned()),
            None => StoreAt::Folder(self.crabsim_folder()),
        }
    }

    /// Its files, read by their paths inside.
    pub fn tree(&self) -> &TreeFolder {
        &self.tree
    }

    /// The folder, canonical: of a crabsim file, the one it lies in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// crabsim's own folder inside it: for a crabsim file, its work folder in crabsim's home.
    pub fn crabsim_folder(&self) -> PathBuf {
        match &self.file {
            Some(file) => file.work().to_path_buf(),
            None => self.root.join(CRABSIM_FOLDER),
        }
    }

    /// The drafts folder of the agent named `agent`, such as `claude-code`, which may not exist
    /// yet: `.crabsim/drafts/<agent>/`, the name made safe as a folder's.
    pub fn drafts_folder(&self, agent: &str) -> PathBuf {
        drafts_folder_in(&self.crabsim_folder(), agent)
    }

    /// The draft `file` in the drafts folder of `agent`, which must exist: `file` must be
    /// relative and stay inside that folder after following links.
    pub fn draft_file(&self, agent: &str, file: &str) -> Result<PathBuf, OperationError> {
        let folder = self.drafts_folder(agent);
        let refused = || {
            OperationError::new(
                ErrorKind::OutsideModelsFolder,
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

    /// The model file at `path` inside the folder, which may not exist yet. `path` must be
    /// relative, stay inside the folder after following links, end in `.json` and keep out of
    /// `.crabsim`.
    pub fn model_file(&self, path: &str) -> Result<PathBuf, OperationError> {
        let relative = relative_path(path)?;
        // The macros live beside the models, but aren't one.
        if relative == std::path::Path::new(crate::macros::MACROS_FILE) {
            return Err(OperationError::invalid_input(format!("`{path}` holds the macros, which list_macros, save_macro and remove_macro change: it isn't a model file")));
        }
        if !relative.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json")) {
            return Err(OperationError::invalid_input(format!("`{path}` isn't a model file: model files end in .json")));
        }
        let full = self.in_tree(path, &relative)?;
        // As given and after following links, as `.crabsim` is.
        let first = |path: &Path| path.components().next().is_some_and(|first| is_libraries_folder(first.as_os_str()));
        if first(&relative) || (self.file.is_none() && self.nearest_real(path, &full)?.strip_prefix(&self.root).is_ok_and(first)) {
            return Err(in_libraries(path));
        }
        Ok(full)
    }

    /// `model_file`, as its path in `tree`.
    pub(crate) fn model_key(&self, path: &str) -> Result<String, OperationError> {
        self.model_file(path).map(|file| self.kept_as(&file))
    }

    /// `subfolder`, as its path in `tree`: that of any file or folder an operation names, or of the
    /// whole folder for an empty path.
    pub(crate) fn key(&self, path: &str) -> Result<String, OperationError> {
        self.subfolder(path).map(|file| self.kept_as(&file))
    }

    /// `name_of`, by the capitals a crabsim file keeps it with, where they make no other file.
    fn kept_as(&self, full: &Path) -> String {
        let name = self.name_of(full);
        match &self.file {
            Some(file) => file.kept_as(&name).unwrap_or(name),
            None => name,
        }
    }

    /// The path in `tree` of what lies at `place` (`TreeFolder::place`), if that is in this folder
    /// rather than in crabsim's home.
    pub(crate) fn key_at(&self, place: &Path) -> Option<String> {
        let root = self.tree.place();
        place.strip_prefix(&root).is_ok().then(|| self.name_of(place))
    }

    /// Every file ending in `.json` in the folder called `start`, a path in `tree`, and those in it,
    /// but where no model file may be.
    pub(crate) fn json_files(&self, start: &str) -> Result<Vec<String>, OperationError> {
        if let Some(file) = &self.file {
            let all = file.all_in(start).map_err(|error| OperationError::run_error(format!("a folder can't be listed: {error}")))?;
            return Ok(all.into_iter().filter(|path| self.model_file(path).is_ok()).collect());
        }
        let mut found = Vec::new();
        let mut folders = vec![self.tree.place_of(start)];
        while let Some(folder) = folders.pop() {
            let entries = std::fs::read_dir(&folder).map_err(|error| OperationError::run_error(format!("a folder can't be listed: {error}")))?;
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else { continue };
                // Links aren't followed, so a link can't lead out or round in a circle. Files go
                // through the same check as every other operation, so `.crabsim` and the library
                // versions' files in `libraries/` never show.
                if kind.is_dir() {
                    folders.push(path);
                } else if self.model_file(&self.name_of(&path)).is_ok() && path.is_file() {
                    found.push(self.name_of(&path));
                }
            }
        }
        Ok(found)
    }

    /// Writes the file called `key`, whole or not at all, outside any step: a built module, or a
    /// file of crabsim's own.
    pub(crate) fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        match &self.file {
            Some(file) => file.put(key, bytes, false),
            None => crate::contents::write_file(&self.tree.place_of(key), bytes),
        }
    }

    /// Makes the folder called `key`, which isn't there, hold `contents`, whole or not at all.
    pub(crate) fn make_folder(&self, key: &str, contents: &Contents) -> std::io::Result<()> {
        match &self.file {
            Some(file) => file.put_folder(key, contents),
            None => crate::contents::make_folder(&self.tree.place_of(key), contents),
        }
    }

    /// Moves the file or folder called `from` to `to`, where there is none, in a models folder:
    /// only reading in phase 4's code does, which no crabsim file has.
    pub(crate) fn move_to(&self, from: &str, to: &str) -> std::io::Result<()> {
        let to = self.tree.place_of(to);
        std::fs::create_dir_all(to.parent().unwrap_or(&self.root))?;
        std::fs::rename(self.tree.place_of(from), to)
    }

    /// Removes the file or folder called `key` with all in it, and the folder it was in if nothing
    /// else is there.
    pub(crate) fn remove(&self, key: &str) -> std::io::Result<()> {
        if let Some(file) = &self.file {
            return file.remove(key);
        }
        let place = self.tree.place_of(key);
        if place.is_dir() { std::fs::remove_dir_all(&place)? } else { std::fs::remove_file(&place)? }
        if let Some(parent) = place.parent().filter(|parent| *parent != self.root) {
            let _ = std::fs::remove_dir(parent);
        }
        Ok(())
    }

    /// Where the crate in `sources`, of the project or of crabsim's home, lies on the disk, for
    /// Rust's compiler, which works on files alone.
    pub(crate) fn crate_on_disk(&self, sources: &TreeFolder) -> std::io::Result<PathBuf> {
        match (&self.file, self.key_at(&sources.place())) {
            (Some(file), Some(key)) => file.unpack(&key),
            _ => Ok(sources.place()),
        }
    }

    /// The CSV file at `path` inside the folder, to read a table's rows from or write them to (ADR 0044): relative,
    /// staying inside the folder after following links and out of `.crabsim`.
    pub fn csv_file(&self, path: &str) -> Result<PathBuf, OperationError> {
        let relative = relative_path(path)?;
        self.inside(path, &relative)
    }

    /// The one name of the CSV file that user code calls `name` (ADR 0047), relative and with links
    /// followed, whichever way it is written and whether it is there or not, or why code may not use it.
    pub(crate) fn code_file(&self, name: &str) -> Result<String, String> {
        let is_csv = |path: &Path| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("csv"));
        let not_csv = || format!("`{name}` isn't a CSV file: code reads and writes files ending in .csv, such as `orders.csv`");
        let outside = |_| format!("`{name}` isn't a file code may use: it reads and writes those inside the models folder alone, such as `orders.csv` or `data/orders.csv`, and none of crabsim's own there");
        let relative = relative_path(name).map_err(outside)?;
        if !is_csv(&relative) {
            return Err(not_csv());
        }
        let full = self.inside(name, &relative).map_err(outside)?;
        let (existing, real) = self.nearest(name, &full).map_err(outside)?;
        let real = real.join(full.strip_prefix(&existing).unwrap_or(Path::new("")));
        let inside = real.strip_prefix(&self.root).unwrap_or(&relative);
        // Only crabsim writes among the libraries' versions.
        if inside.components().next().is_some_and(|first| is_libraries_folder(first.as_os_str())) {
            return Err(outside(in_libraries(name)));
        }
        if !is_csv(inside) {
            return Err(not_csv());
        }
        Ok(self.name_of(&real))
    }

    /// The subfolder at `path` inside the folder, or the folder itself for an empty path.
    pub fn subfolder(&self, path: &str) -> Result<PathBuf, OperationError> {
        let relative = relative_path(path)?;
        self.in_tree(path, &relative)
    }

    /// The export file at `path` inside `exports`, which may not exist yet. `path` must be
    /// relative, end in `.cypher`, `.csv` or `.graphml`, and stay inside `exports` after following
    /// links.
    pub fn export_file(&self, path: &str) -> Result<PathBuf, OperationError> {
        let relative = relative_path(path)?;
        if !relative.extension().is_some_and(|extension| EXPORT_EXTENSIONS.iter().any(|allowed| extension.eq_ignore_ascii_case(allowed))) {
            return Err(OperationError::invalid_input(format!("`{path}` isn't an export: exports end in .cypher, .csv or .graphml")));
        }
        let full = self.root.join(EXPORTS_FOLDER).join(&relative);
        let named = format!("{EXPORTS_FOLDER}/{path}");
        let real = self.nearest_real(&named, &full)?;
        // Before the first export there is no `exports` yet, so the nearest real folder is the
        // models folder itself. Otherwise it must be `exports` or inside it, not a folder a link
        // in `exports` leads to.
        let Ok(inside) = real.strip_prefix(&self.root) else { return Err(outside(&named)) };
        let first = inside.components().next();
        if first.is_some_and(|first| !is_exports_folder(first.as_os_str())) {
            return Err(outside(&named));
        }
        Ok(full)
    }

    /// The nearest part of `full` that exists, followed through any links.
    fn nearest_real(&self, path: &str, full: &Path) -> Result<PathBuf, OperationError> {
        self.nearest(path, full).map(|(_, real)| real)
    }

    /// The nearest part of `full` that exists, as given and followed through any links.
    fn nearest(&self, path: &str, full: &Path) -> Result<(PathBuf, PathBuf), OperationError> {
        let mut existing = full;
        loop {
            match std::fs::canonicalize(existing) {
                Ok(real) => return Ok((existing.to_path_buf(), real)),
                // A link to nothing may lead anywhere, and writing to it would make what it names.
                Err(_) if std::fs::symlink_metadata(existing).is_ok() => return Err(outside(path)),
                Err(_) => match existing.parent() {
                    Some(parent) => existing = parent,
                    None => return Err(outside(path)),
                },
            }
        }
    }

    /// `relative` as a place in `tree`. No link leads out of a crabsim file.
    fn in_tree(&self, path: &str, relative: &Path) -> Result<PathBuf, OperationError> {
        match &self.file {
            Some(_) if relative.components().next().is_some_and(|first| is_exports_folder(first.as_os_str())) => Err(outside(path)),
            Some(file) => Ok(file.path().join(relative)),
            None => self.inside(path, relative),
        }
    }

    /// `relative` joined to the folder, checked to stay inside it once links are followed.
    fn inside(&self, path: &str, relative: &Path) -> Result<PathBuf, OperationError> {
        // As given, so a path into `exports` is refused before it exists too, and after
        // following links.
        if relative.components().next().is_some_and(|first| is_exports_folder(first.as_os_str())) {
            return Err(outside(path));
        }
        let full = self.root.join(relative);
        let real = self.nearest_real(path, &full)?;
        let Ok(inside) = real.strip_prefix(&self.root) else { return Err(outside(path)) };
        if inside.components().next().is_some_and(|first| is_crabsim_folder(first.as_os_str()) || is_exports_folder(first.as_os_str())) {
            return Err(outside(path));
        }
        Ok(full)
    }

    /// `full`, a path inside the folder, as an operation names it: relative, with `/` between
    /// parts. One outside it, such as in a crabsim file's work folder, whole.
    pub fn name_of(&self, full: &Path) -> String {
        let Ok(relative) = full.strip_prefix(self.tree.place()).or_else(|_| full.strip_prefix(&self.root)) else { return full.display().to_string() };
        relative.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
    }
}

/// `path` as a relative path made only of plain names, or why not.
fn relative_path(path: &str) -> Result<PathBuf, OperationError> {
    let given = Path::new(path);
    let mut relative = PathBuf::new();
    for part in given.components() {
        match part {
            Component::Normal(name) if is_crabsim_folder(name) => return Err(outside(path)),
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

/// The drafts folder of the agent named `agent` in `crabsim`, a project's `crabsim_folder`, as
/// `ModelsFolder::drafts_folder` gives it, for a front-end telling the agent where it is.
pub fn drafts_folder_in(crabsim: &Path, agent: &str) -> PathBuf {
    crabsim.join(DRAFTS_FOLDER).join(folder_name(agent))
}

/// An agent's name as a folder's: letters, digits, `.`, `-` and `_` kept, anything else a `-`, so
/// a name can't lead out of the drafts folder.
pub fn folder_name(agent: &str) -> String {
    let name: String = agent.trim().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect();
    let name = name.trim_matches('.');
    if name.is_empty() { "agent".to_string() } else { name.to_string() }
}

fn is_crabsim_folder(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case(CRABSIM_FOLDER)
}

fn is_exports_folder(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case(EXPORTS_FOLDER)
}

/// Whether a name is the models folder's copies of library versions (ADR 0040), which only
/// crabsim writes.
fn is_libraries_folder(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case(crabsim_model::LIBRARIES_FOLDER)
}

fn in_libraries(path: &str) -> OperationError {
    OperationError::invalid_input(format!(
        "`{path}` is in `{}/`, which holds the library versions the models use, as crabsim copies them: a model file can't be there. Read a library with get_library",
        crabsim_model::LIBRARIES_FOLDER
    ))
}

fn outside(path: &str) -> OperationError {
    OperationError::new(
        ErrorKind::OutsideModelsFolder,
        format!("`{path}` is outside the models folder: name a path inside it, such as `line.json` or `plant/line.json`, without `..`, and not in `.crabsim` or `exports`, which hold crabsim's own files and exports"),
    )
}

/// The first sign of source code in `folder`: a `Cargo.toml`, a `.git` or a `.rs` file at any
/// depth, but in its `code/` folder, where code modules' sources belong, and its `libraries/`,
/// where library versions keep theirs (ADR 0040). Links aren't followed, so
/// a link can't make the search loop. The `.git` of one that `may_be_a_clone` is none.
fn source_code_in(folder: &Path, may_be_a_clone: bool) -> Option<PathBuf> {
    let root = folder.to_path_buf();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if may_be_a_clone && folder == root && name == GIT_FOLDER {
                continue;
            }
            if name == "cargo.toml" || name == GIT_FOLDER || name.ends_with(".rs") {
                return Some(path);
            }
            // A code module's sources may sit beside it in `code/` (spec issue 156), which
            // crabsim reads only for its `.wasm` files.
            if folder == root && (name == crabsim_model::CODE_FOLDER || name == crabsim_model::LIBRARIES_FOLDER) {
                continue;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && name != CRABSIM_FOLDER {
                folders.push(path);
            }
        }
    }
    None
}

