//! Making a crabsim file of a folder (ADR 0049, spec issue 478 F5): a models folder, as crabsim worked
//! on before it had crabsim files, or one a crabsim file wrote as its readable folder and Git brought here. `models_in_folder` lists its
//! models for the user to pick from, `make_file_from_folder` makes the file.
//!
//! What the project holds goes into the file under the same path and byte for byte, with its results
//! and its undo history, but what belongs to models left out alone: their code, their library drafts,
//! the layouts and library versions only they use, their runs and their history. Library versions that
//! lay in crabsim's home come along. Everything else that lies in the folder stays there, and the
//! answer names it.
//!
//! Nothing in the folder is changed, not even crabsim's own files in it: its two databases may be of
//! an older crabsim, so they are copied first and brought up to date in the copy.

use crate::beside::EXPORTS_FOLDER;
use crate::contents::{contents_of, files_of};
use crate::crabsim_file::{is_plain_path, keep_content, plain, work_folder};
use crate::error::OperationError;
use crate::history::HISTORY_FILE;
use crate::project::{model_path, CRABSIM_FOLDER, GIT_FOLDER};
use crate::run_files::FILES_FOLDER;
use crate::sharing::{add_file, copy_runs, copy_sequence, copy_table, missing_libraries, with_what_they_build_on, NewFile};
use crate::store::{Store, STORE_FILE};
use crabsim_model::layout::DRAWINGS_FOLDER;
use crabsim_model::{LibraryPlaces, Stamp, TreeFolder, CODE_FOLDER, LAYOUTS_FOLDER, LIBRARIES_FOLDER, MODELS_CODE};
use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

/// A folder of models, which is only read.
struct Folder {
    /// Canonical.
    root: PathBuf,
    tree: TreeFolder,
}

impl Folder {
    fn open(folder: &Path) -> Result<Folder, OperationError> {
        let root = std::fs::canonicalize(folder).map_err(|error| OperationError::not_found(format!("the folder {} can't be opened: {error}", folder.display())))?;
        if !root.is_dir() {
            return Err(OperationError::invalid_input(format!("{} isn't a folder", folder.display())));
        }
        if let Some(found) = source_code_in(&root) {
            return Err(OperationError::invalid_input(format!(
                "{} looks like source code, not a folder of models: it holds {}. Choose a folder of models without code",
                folder.display(),
                found.display()
            )));
        }
        Ok(Folder { tree: TreeFolder::from(&root), root })
    }

    /// The folder crabsim kept its own files in as it worked on this one.
    fn own(&self) -> PathBuf {
        self.root.join(CRABSIM_FOLDER)
    }

    /// Whether crabsim worked on it before there were libraries, and never since.
    fn is_older_than_libraries(&self) -> bool {
        self.own().is_dir() && !self.own().join(crate::libraries::READ_IN_MARK).exists()
    }
}

/// The first sign of source code in `folder`: a `Cargo.toml`, a `.git` or a `.rs` file at any depth,
/// but in its `code/`, where code modules' sources belong, and its `libraries/`, where library versions
/// keep theirs (ADR 0040). Links aren't followed, so a link can't make the search loop. A `.git` of its
/// own is none, since one may be a clone of a readable folder.
fn source_code_in(root: &Path) -> Option<PathBuf> {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if folder == root && [GIT_FOLDER, CODE_FOLDER, LIBRARIES_FOLDER].contains(&name.as_str()) {
                continue;
            }
            if name == "cargo.toml" || name == GIT_FOLDER || name.ends_with(".rs") {
                return Some(path);
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && name != CRABSIM_FOLDER {
                folders.push(path);
            }
        }
    }
    None
}

/// What came of making a crabsim file of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromFolder {
    pub file: PathBuf,
    pub bytes: u64,
    /// The models in it.
    pub models: Vec<String>,
    /// How many runs came along.
    pub runs: usize,
    /// The CSV files in the folder, unless the new file lies in it too: code and tables read them
    /// from beside the crabsim file, so the user copies those they need there.
    pub csv_files: Vec<String>,
    /// Files that aren't a project's and stay in the folder alone.
    pub left: Vec<String>,
    /// What else the user should know, in sentences.
    pub notes: Vec<String>,
}

/// The model files in `folder`, by their paths in it. Refused if it holds source code outside
/// `code/` and `libraries/`, so crabsim isn't pointed at a source tree by mistake.
pub fn models_in_folder(folder: &Path) -> Result<Vec<String>, OperationError> {
    let folder = Folder::open(folder)?;
    Ok(models(&folder)?.into_keys().collect())
}

/// The models in `folder`, by their paths, with their texts.
fn models(folder: &Folder) -> Result<BTreeMap<String, String>, OperationError> {
    let mut models = BTreeMap::new();
    for path in everything_in(&folder.root)? {
        if model_path(&path).is_err() {
            continue;
        }
        if let Ok(text) = folder.tree.read_text(&path)
            && crate::model_files::is_model_text(&text)
        {
            models.insert(path, text);
        }
    }
    Ok(models)
}

/// Makes a crabsim file at `to`, refused if anything is there, of the models in `folder` called
/// `chosen`, or of all of them, with what they need, their results and their history. `home` is
/// crabsim's folder for the user, where installed libraries are and the file's work folder will be.
pub fn make_file_from_folder(folder: &Path, chosen: Option<&[String]>, to: &Path, home: &Path) -> Result<FromFolder, OperationError> {
    let folder = Folder::open(folder)?;
    let all = models(&folder)?;
    let chosen: BTreeSet<String> = match chosen {
        Some(chosen) => chosen.iter().map(|path| path.replace('\\', "/")).collect(),
        None => all.keys().cloned().collect(),
    };
    if let Some(unknown) = chosen.iter().find(|path| !all.contains_key(*path)) {
        return Err(OperationError::not_found(format!("there is no model `{unknown}` in {}", plain(&folder.root))));
    }
    let new = NewFile::at(to)?;
    let places = LibraryPlaces::new(&folder.tree).and_installed(crate::libraries::installed_root(home));
    let own = OwnFiles::of(&folder, home)?;
    let leaving = Leaving::of(&folder, &places, &all, &chosen, own.results.as_ref())?;
    let taken = Taken::of(&folder, &all, &leaving)?;

    let kept = |path: &str| !leaving.takes(path);
    let mut runs = Vec::new();
    new.fill(|into| {
        for path in &taken.files {
            let unread = |error: std::io::Error| OperationError::run_error(format!("`{path}` can't be read: {error}"));
            let bytes = folder.tree.read(path).map_err(unread)?;
            add_file(into, path, &bytes, folder.tree.stamp(path).and_then(changed))?;
        }
        if let Some(results) = &own.results {
            let from = results.connection();
            let all = from.prepare("SELECT number, model_path FROM runs ORDER BY number")?.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
            runs = all.into_iter().filter(|(_, model)| kept(model)).map(|(number, _)| number).collect();
            copy_runs(from, into, &runs)?;
        }
        if let Some(history) = &own.history {
            copy_history(history, into, &kept)?;
        }
        Ok(())
    })?;
    let missing = missing_libraries(&places, all.into_iter().filter(|(path, _)| chosen.contains(path)))?;
    new.finish(&missing)?;

    // The files code wrote for each observation lie outside the file, in its work folder.
    let file = std::fs::canonicalize(to).unwrap_or_else(|_| to.to_path_buf());
    let mut notes = Vec::new();
    if let Err(error) = copy_written(&folder, &work_folder(home, &file), &runs) {
        notes.push(format!("The CSV files its runs wrote, in {}, weren't all copied: {error}.", plain(&folder.own().join(FILES_FOLDER))));
    }
    // Not for a readable folder, which holds libraries as they are now.
    if folder.is_older_than_libraries() {
        notes.extend(read_in(&file, home));
    }
    let beside = file.parent() == Some(folder.root.as_path());
    let bytes = std::fs::metadata(&file).map_or(0, |about| about.len());
    Ok(FromFolder { bytes, models: chosen.into_iter().collect(), runs: runs.len(), csv_files: if beside { Vec::new() } else { taken.csv_files }, left: taken.left, notes, file })
}

/// Makes libraries of the code an older crabsim shared between models, in the new crabsim file at
/// `file`. What the user should know of it.
fn read_in(file: &Path, home: &Path) -> Option<String> {
    let mut settings = crate::Settings::new(file, crate::Source::Cli);
    settings.home = Some(home.to_path_buf());
    let done = match crate::Catalogue::open(settings).and_then(|catalogue| crate::libraries::read_in(&catalogue)) {
        Ok(done) => done,
        Err(error) => return Some(format!("The code its models share couldn't all be made libraries: {}.", error.message)),
    };
    let named: Vec<String> = done.libraries.iter().map(|(name, version)| format!("`{name}` version {version}")).collect();
    let left: Vec<String> = done.left.iter().map(|module| format!("`{module}`")).collect();
    let made = (!named.is_empty()).then(|| format!("The code its models shared is in libraries now: {}.", named.join(", ")));
    let kept = (!left.is_empty()).then(|| format!("Still shared in `code/`, since a model that calls it can't be changed: {}.", left.join(", ")));
    let said: Vec<String> = made.into_iter().chain(kept).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// When a file changed, as a crabsim file keeps it.
fn changed(stamp: Stamp) -> Option<i64> {
    i64::try_from(stamp.modified?.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()
}

/// Copies the history of every file that is `kept`, its texts among the file's contents.
fn copy_history(from: &Connection, into: &Connection, kept: &dyn Fn(&str) -> bool) -> rusqlite::Result<()> {
    let paths: Vec<String> = from.prepare("SELECT DISTINCT path FROM versions UNION SELECT path FROM entries")?.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
    for path in paths.iter().filter(|path| kept(path)) {
        let mut versions = from.prepare("SELECT id, hash, text FROM versions WHERE path = ?1")?;
        let mut rows = versions.query([path])?;
        while let Some(row) = rows.next()? {
            let content = keep_content(into, row.get_ref(2)?.as_bytes()?)?;
            into.execute("INSERT INTO versions (id, path, hash, content) VALUES (?1, ?2, ?3, ?4)", (row.get::<_, i64>(0)?, path, row.get::<_, String>(1)?, content))?;
        }
        copy_table(from, into, "entries", &format!("path = '{}'", path.replace('\'', "''")))?;
    }
    copy_sequence(from, into, "versions")?;
    copy_sequence(from, into, "entries")
}

/// Copies the files the runs numbered `runs` wrote into a crabsim file's `work` folder.
fn copy_written(folder: &Folder, work: &Path, runs: &[i64]) -> std::io::Result<()> {
    for run in runs {
        let written = folder.own().join(FILES_FOLDER).join(format!("run-{run}"));
        let to = work.join(FILES_FOLDER).join(format!("run-{run}"));
        // Left by a file that was here before.
        let _ = std::fs::remove_dir_all(&to);
        if written.is_dir() {
            crate::contents::write_into(&to, &contents_of(&written.as_path().into())?)?;
        }
    }
    Ok(())
}

// ---------- What stays behind with the models left out ----------

/// What only models that are left out use.
struct Leaving {
    /// Each model there is, without `.json`, and whether it is left out, the longest first.
    models: Vec<(String, bool)>,
    /// Layouts' and drawings' files.
    files: BTreeSet<String>,
    libraries: BTreeSet<(String, u32)>,
}

fn stem(model: &str) -> &str {
    model.strip_suffix(".json").unwrap_or(model)
}

impl Leaving {
    fn of(folder: &Folder, places: &LibraryPlaces, all: &BTreeMap<String, String>, chosen: &BTreeSet<String>, results: Option<&Store>) -> Result<Leaving, OperationError> {
        let mut models: Vec<(String, bool)> = all.keys().map(|path| (stem(path).to_string(), !chosen.contains(path))).collect();
        models.sort_by_key(|(stem, _)| std::cmp::Reverse(stem.len()));
        let mut leaving = Leaving { models, files: BTreeSet::new(), libraries: BTreeSet::new() };
        if chosen.len() == all.len() {
            return Ok(leaving);
        }
        let of = |left: bool| all.iter().filter(move |(path, _)| chosen.contains(*path) != left);

        let layouts = |left: bool| -> BTreeSet<String> { of(left).filter_map(|(_, text)| layout_of(text)).collect() };
        let kept = layouts(false);
        let left: BTreeSet<String> = layouts(true).difference(&kept).cloned().collect();
        let names = folder.tree.folder(LAYOUTS_FOLDER).files_ending("json").into_iter().map(|file| stem(&file).to_string());
        // Every layout that stays keeps its drawings, whether a model uses it or not.
        let still_shown: BTreeSet<String> = names.filter(|name| !left.contains(name)).flat_map(|name| drawings_of(&folder.tree, &name)).collect();
        for name in &left {
            leaving.files.extend(drawings_of(&folder.tree, name).into_iter().filter(|drawing| !still_shown.contains(drawing)));
            leaving.files.insert(format!("{LAYOUTS_FOLDER}/{name}.json"));
        }

        let used = |left: bool| -> BTreeSet<(String, u32)> { of(left).flat_map(|(path, text)| crate::libraries::versions_used(places, path, text)).collect() };
        let mut kept = used(false);
        if let Some(results) = results {
            // Their runs can be run again only with the versions they used.
            let mut statement = results.connection().prepare("SELECT DISTINCT r.model_path, l.library, l.version FROM run_libraries l JOIN runs r ON r.id = l.run")?;
            for row in statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?)))? {
                let (model, library, version) = row?;
                if !leaving.takes(&model) {
                    kept.insert((library, version));
                }
            }
        }
        let kept = with_what_they_build_on(places, kept);
        leaving.libraries = with_what_they_build_on(places, used(true)).difference(&kept).cloned().collect();
        Ok(leaving)
    }

    /// Whether the file called `path` stays behind: a model's, or one only such a model uses.
    fn takes(&self, path: &str) -> bool {
        // A model's own code and drafts lie in a folder called as it is, and one may be called as the
        // folder another is in.
        let owned = |rest: &str| self.models.iter().find(|(stem, _)| rest.strip_prefix(stem.as_str()).is_some_and(|rest| rest.starts_with('/'))).is_some_and(|(_, left)| *left);
        let drafts = format!("{CRABSIM_FOLDER}/{}/", crate::library_drafts::DISCARDED_FOLDER);
        let parts: Vec<&str> = path.splitn(4, '/').collect();
        match parts.as_slice() {
            // Set aside as they lay in `libraries/`.
            [CRABSIM_FOLDER, ..] => path.strip_prefix(&drafts).is_some_and(|draft| self.takes(&format!("{LIBRARIES_FOLDER}/{draft}"))),
            [CODE_FOLDER, MODELS_CODE, ..] => owned(&path[CODE_FOLDER.len() + MODELS_CODE.len() + 2..]),
            [LIBRARIES_FOLDER, _, crate::libraries::DRAFTS_FOLDER, rest] => owned(rest),
            [LIBRARIES_FOLDER, library, version, _] => version.strip_prefix('v').and_then(|version| version.parse().ok()).is_some_and(|version| self.libraries.contains(&(library.to_string(), version))),
            _ => self.files.contains(path) || self.models.iter().any(|(stem, left)| *left && path.strip_suffix(".json") == Some(stem)),
        }
    }
}

/// The layout the model with this `text` stands in.
fn layout_of(text: &str) -> Option<String> {
    let model: serde_json::Value = serde_json::from_str(text).ok()?;
    let layout = model.get("layout")?;
    layout.get("name").unwrap_or(layout).as_str().map(str::to_string)
}

/// The files of the drawings the layout called `name` shows.
fn drawings_of(tree: &TreeFolder, name: &str) -> Vec<String> {
    let Ok(text) = tree.read_text(&format!("{LAYOUTS_FOLDER}/{name}.json")) else { return Vec::new() };
    let (layout, _) = crabsim_model::load_layout_what_can_be_read(&text);
    layout.drawings.iter().map(|drawing| format!("{LAYOUTS_FOLDER}/{DRAWINGS_FOLDER}/{}", drawing.file)).collect()
}

// ---------- What goes into the file ----------

struct Taken {
    /// The files that go into the crabsim file, by their paths.
    files: Vec<String>,
    csv_files: Vec<String>,
    left: Vec<String>,
}

impl Taken {
    fn of(folder: &Folder, models: &BTreeMap<String, String>, leaving: &Leaving) -> Result<Taken, OperationError> {
        let mut taken = Taken { files: Vec::new(), csv_files: Vec::new(), left: Vec::new() };
        for path in everything_in(&folder.root)? {
            if leaving.takes(&path) {
                continue;
            }
            let (first, rest) = path.split_once('/').unwrap_or(("", &path));
            let is = |extension: &str| path.len() > extension.len() && path.is_char_boundary(path.len() - extension.len()) && path[path.len() - extension.len()..].eq_ignore_ascii_case(extension);
            let takes = match first {
                CODE_FOLDER | LIBRARIES_FOLDER | crate::defaults::AGENT_FOLDER => true,
                // Library drafts thrown away belong to the history, which can bring them back.
                CRABSIM_FOLDER => true,
                LAYOUTS_FOLDER if !rest.contains('/') && is(".json") => true,
                LAYOUTS_FOLDER if rest.strip_prefix(DRAWINGS_FOLDER).is_some_and(|rest| rest.starts_with('/')) && is(".dxf") => true,
                _ => path == crate::macros::MACROS_FILE || models.contains_key(&path),
            };
            if takes {
                taken.files.push(path);
            } else if is(".csv") {
                taken.csv_files.push(path);
            } else {
                taken.left.push(path);
            }
        }
        let mut names: BTreeMap<String, &str> = BTreeMap::new();
        for path in &taken.files {
            if !is_plain_path(path) {
                return Err(OperationError::invalid_input(format!("`{path}` can't be called so in a crabsim file, which any computer opens: rename it, without `:`, `\\` and names of dots")));
            }
            if let Some(other) = names.insert(path.to_ascii_lowercase(), path) {
                return Err(OperationError::invalid_input(format!("`{other}` and `{path}` are one file in a crabsim file, whatever their capitals: rename one")));
            }
        }
        Ok(taken)
    }
}

/// Every file in the folder at `root`, by its path, sorted, but what is crabsim's own or Git's, what
/// was exported and what a build left. Links aren't followed, so none leads out or round in a circle.
fn everything_in(root: &Path) -> Result<Vec<String>, OperationError> {
    let mut found = Vec::new();
    let mut waiting = vec![String::new()];
    while let Some(at) = waiting.pop() {
        let unread = |error: std::io::Error| OperationError::run_error(format!("{} can't be read: {error}", plain(&root.join(&at))));
        for entry in std::fs::read_dir(root.join(&at)).map_err(unread)? {
            let entry = entry.map_err(unread)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry.file_type().map_err(unread)?;
            let skipped = match at.as_str() {
                "" => [CRABSIM_FOLDER, EXPORTS_FOLDER].iter().any(|own| name.eq_ignore_ascii_case(own)),
                _ => kind.is_dir() && name == "target" && (at.starts_with(CODE_FOLDER) || at.starts_with(LIBRARIES_FOLDER)),
            };
            if skipped || name.eq_ignore_ascii_case(GIT_FOLDER) {
                continue;
            }
            let path = if at.is_empty() { name } else { format!("{at}/{name}") };
            if kind.is_dir() {
                waiting.push(path);
            } else if kind.is_file() {
                found.push(path);
            }
        }
    }
    let discarded = format!("{CRABSIM_FOLDER}/{}", crate::library_drafts::DISCARDED_FOLDER);
    found.extend(files_of(&root.join(&discarded).into()).into_iter().map(|file| format!("{discarded}/{file}")));
    found.sort();
    Ok(found)
}

// ---------- The folder's databases ----------

/// The results and the history of a folder, copied and brought up to date.
struct OwnFiles {
    results: Option<Store>,
    history: Option<Connection>,
    /// After what is open in it.
    _copies: Copies,
}

struct Copies(PathBuf);

impl Drop for Copies {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl OwnFiles {
    fn of(folder: &Folder, home: &Path) -> Result<OwnFiles, OperationError> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let copies = Copies(home.join(format!("opening-folder-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))));
        let _ = std::fs::remove_dir_all(&copies.0);
        std::fs::create_dir_all(&copies.0).map_err(|error| OperationError::run_error(format!("{} can't be made: {error}", plain(&copies.0))))?;
        let copied = |name: &str, what: &str| copy_database(&folder.own().join(name), &copies.0.join(name)).map_err(|error| OperationError::run_error(format!("{what} of {} can't be read: {error}", plain(&folder.root))));
        // Closed before the copies go, whatever goes wrong.
        let (mut results, mut history) = (None, None);
        if copied(STORE_FILE, "the results")? {
            let store = Store::open(&copies.0)?;
            // A run still going there isn't going here.
            store.connection().execute("UPDATE runs SET process = NULL", [])?;
            store.sweep(&copies.0, "")?;
            results = Some(store);
        }
        if copied(HISTORY_FILE, "the change history")? {
            history = Some(crate::history::open_old(&copies.0)?);
        }
        Ok(OwnFiles { results, history, _copies: copies })
    }
}

/// Copies the SQLite file at `from` as it is saved to `to`. Whether there was one. One that is in use,
/// or was as crabsim ended, has a log beside it that only SQLite reads right.
fn copy_database(from: &Path, to: &Path) -> Result<bool, Box<dyn std::error::Error>> {
    if !from.is_file() {
        return Ok(false);
    }
    // SQLite takes a short file of anything else for an empty one.
    const HEADER: &[u8] = b"SQLite format 3\0";
    let mut begins = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(from)?, HEADER.len() as u64), &mut begins)?;
    if !begins.is_empty() && begins != HEADER {
        return Err("it is no database".into());
    }
    let log = PathBuf::from(format!("{}-wal", from.display()));
    let in_use = || log.metadata().is_ok_and(|about| about.len() > 0);
    if !in_use() {
        std::fs::copy(from, to)?;
        if !in_use() {
            return Ok(true);
        }
        std::fs::remove_file(to)?;
    }
    let connection = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    connection.busy_timeout(std::time::Duration::from_secs(10))?;
    connection.execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
    Ok(true)
}
