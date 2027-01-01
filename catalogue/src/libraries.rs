//! Libraries for the catalogue (ADR 0040, spec issue 339, PR A1): where installed versions and
//! the project's copies live, reading models with the libraries they use, copying a
//! version a model comes to use into the project, reading phase 4's code libraries in as
//! libraries once, and `get_library`.
//!
//! Installed versions live in crabsim's home, `<home>/libraries/<name>/v<N>/`; each version a
//! model uses is copied into the project's `libraries/<name>/v<N>/` (#339, question 2), so
//! a folder zipped or kept in git carries what its models and stored runs need. A model, a person
//! and an agent see only the libraries the model uses.

use crate::checks::Purpose;
use crate::step::Opening;
use crate::error::{ErrorKind, OperationError};
use crate::reading::ReadText;
use crate::saving::Files;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crate::contents::{contents_of, within, Contents};
use crate::library_folders::Shelf;
use crabsim_model::{FileTree, Stamp, library_id, version_hash, versions_in, LibraryPlaces, Model, Problem, TreeFolder, LIBRARIES_FOLDER, LIBRARY_FILE};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The default library's name: crabsim's built-in classes, which models name bare.
pub const BUILT_IN_LIBRARY: &str = "crabsim";

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetLibrary>(), entry::<UseLibrary>(), entry::<ListLibraries>()]
}

/// The folder in crabsim's home holding the installed libraries, each `<name>/v<N>/`.
pub fn installed_root(home: &Path) -> PathBuf {
    home.join(LIBRARIES_FOLDER)
}

/// Where the catalogue's models find their libraries: the project's copies first, then
/// those installed in crabsim's home.
pub(crate) fn places(catalogue: &Catalogue) -> LibraryPlaces {
    LibraryPlaces::new(catalogue.project().tree()).and_installed(installed_root(catalogue.home()))
}

/// Where the project's copy of a library's version lies in it.
pub(crate) fn copy_of(name: &str, version: u32) -> String {
    format!("{LIBRARIES_FOLDER}/{name}/v{version}")
}

/// Where the model at `path` finds its libraries: its library drafts first (spec issue 339,
/// PR A2), then as `places`. Without a path, as `places`.
pub(crate) fn places_for(catalogue: &Catalogue, path: Option<&str>) -> LibraryPlaces {
    with_drafts(places(catalogue), path)
}

/// `places` with the drafts the model at `path` has, if any.
fn with_drafts(mut places: LibraryPlaces, path: Option<&str>) -> LibraryPlaces {
    if let Some(path) = path {
        for (library, folder) in drafts_of(&places.project, path) {
            places = places.and_draft(library, folder);
        }
    }
    places
}

/// Reads the model file at `path`, whose text is `text`, with the libraries it uses linked in,
/// its drafts of them in place of the versions they started from, or every problem.
pub(crate) fn load(catalogue: &Catalogue, path: Option<&str>, text: &str) -> Result<Model, Vec<Problem>> {
    let read = read(catalogue, path, text);
    if read.problems.is_empty() { Ok(read.model.clone()) } else { Err(read.problems.clone()) }
}

/// As `load`, keeping on past problems.
pub(crate) fn load_what_can_be_read(catalogue: &Catalogue, path: Option<&str>, text: &str) -> (Model, Vec<Problem>) {
    let read = read(catalogue, path, text);
    (read.model.clone(), read.problems.clone())
}

/// As `load_what_can_be_read`, the texts last read being kept with their models.
pub(crate) fn read(catalogue: &Catalogue, path: Option<&str>, text: &str) -> Arc<ReadText> {
    if let Some(read) = catalogue.last_read.find(text) {
        return read;
    }
    let read = Arc::new(ReadText::new(text, crabsim_model::load_with_libraries_what_can_be_read(text, &places_for(catalogue, path))));
    catalogue.last_read.keep(&read);
    read
}

/// Reads stored run `run`'s model text with its libraries as it ran: the project's copies, which
/// are kept while a stored run names them, and the drafts it ran on as the run kept them, whatever
/// has become of them since. A draft the model has now that the run didn't run on isn't read.
pub(crate) fn load_ran(catalogue: &Catalogue, connection: &rusqlite::Connection, run: &str, text: &str) -> Result<Model, Vec<Problem>> {
    crabsim_model::load_with_libraries(text, &places_ran(catalogue, connection, run)?)
}

/// As `load_ran`, keeping on past problems.
pub(crate) fn load_ran_what_can_be_read(catalogue: &Catalogue, connection: &rusqlite::Connection, run: &str, text: &str) -> (Model, Vec<Problem>) {
    match places_ran(catalogue, connection, run) {
        Ok(places) => crabsim_model::load_with_libraries_what_can_be_read(text, &places),
        Err(problems) => (Model::default(), problems),
    }
}

/// Reads `text`, the model `run` ran if there is one and otherwise the file at `path`, as
/// `load_what_can_be_read`.
pub(crate) fn load_either_what_can_be_read(catalogue: &Catalogue, run: Option<&str>, path: &str, text: &str) -> Result<(Model, Vec<Problem>), OperationError> {
    Ok(match run {
        Some(run) => load_ran_what_can_be_read(catalogue, catalogue.store()?.connection(), run, text),
        None => load_what_can_be_read(catalogue, Some(path), text),
    })
}

/// Where stored run `run`'s model finds its libraries, for reading it and not for running it: of a
/// draft there is only the `library.json`.
fn places_ran(catalogue: &Catalogue, connection: &rusqlite::Connection, run: &str) -> Result<LibraryPlaces, Vec<Problem>> {
    let kept = || -> rusqlite::Result<Vec<(String, u32, String)>> {
        let mut statement = connection.prepare("SELECT library, version, draft_file FROM run_libraries WHERE run = ?1 AND draft_file IS NOT NULL")?;
        statement.query_map([run], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
    };
    let kept = kept().map_err(|error| vec![Problem { pointer: String::new(), name: None, message: format!("the library drafts `{run}` ran on can't be read: {error}") }])?;
    let folder = |name: &str, version: u32| format!("{name}/v{version}");
    let files = kept.iter().map(|(name, version, text)| (format!("{}/{LIBRARY_FILE}", folder(name, *version)), text.clone())).collect();
    let tree = TreeFolder::new(Arc::new(KeptDrafts { run: run.to_string(), files }));
    let places = LibraryPlaces::new(catalogue.project().tree());
    Ok(kept.iter().fold(places, |places, (name, version, _)| places.and_draft(name, tree.folder(&folder(name, *version)))))
}

/// The `library.json` of each draft a stored run ran on, as the results store keeps them, by path.
struct KeptDrafts {
    run: String,
    files: BTreeMap<String, String>,
}

impl KeptDrafts {
    /// The paths from `folder` of the files in it and its folders.
    fn inside<'a>(&'a self, folder: &'a str) -> impl Iterator<Item = &'a str> {
        self.files.keys().filter_map(move |file| if folder.is_empty() { Some(file.as_str()) } else { file.strip_prefix(folder)?.strip_prefix('/') })
    }
}

impl FileTree for KeptDrafts {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.files.get(path).map(|text| text.clone().into_bytes()).ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }

    fn has_file(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    fn has_folder(&self, path: &str) -> bool {
        self.inside(path).next().is_some()
    }

    fn files(&self, folder: &str) -> Vec<String> {
        self.inside(folder).filter(|name| !name.contains('/')).map(str::to_string).collect()
    }

    fn folders(&self, folder: &str) -> Vec<String> {
        let mut folders: Vec<String> = self.inside(folder).filter_map(|name| Some(name.split_once('/')?.0.to_string())).collect();
        folders.dedup();
        folders
    }

    fn stamp(&self, path: &str) -> Option<Stamp> {
        self.files.get(path).map(|text| Stamp { size: text.len() as u64, modified: None })
    }

    fn place(&self, path: &str) -> PathBuf {
        Path::new(&format!("{}'s library drafts", self.run)).join(path)
    }
}

// --- Library drafts (ADR 0040, spec issue 339, PR A2) ---

/// The folder in a library's folder holding its drafts, one per model.
pub const DRAFTS_FOLDER: &str = "drafts";

/// Where the model at `model`'s draft of `library` is, relative to the project:
/// `libraries/<library>/drafts/<model without .json>`, holding a `library.json` of the version it
/// started from, its code module's sources in `<library>/` and its built `<library>.wasm`, as a
/// version's folder does.
pub(crate) fn draft_folder(model: &str, library: &str) -> String {
    let stem = model.strip_suffix(".json").unwrap_or(model);
    format!("{LIBRARIES_FOLDER}/{library}/{DRAFTS_FOLDER}/{stem}")
}

/// The drafts the model at `model` has in the project `root`, by library, each a folder holding a
/// `library.json`.
pub fn drafts_of(root: impl Into<TreeFolder>, model: &str) -> Vec<(String, TreeFolder)> {
    let root = root.into();
    let libraries = root.folder(LIBRARIES_FOLDER).folders().into_iter().filter(|library| crabsim_model::is_library_name(library));
    libraries
        .map(|library| {
            let folder = root.folder(&draft_folder(model, &library));
            (library, folder)
        })
        .filter(|(_, folder)| folder.has_file(LIBRARY_FILE))
        .collect()
}

/// The model at `path`'s draft of `library`, made if it has none (ADR 0040): a copy of the version
/// the model uses, its `library.json`, its code module's sources and its built module. A phase 4 code library
/// is drafted in a version's shape: a `library.json` holding only its module. Made as part of a
/// step saving `files`. Returns the draft's folder, relative to the project, and whether it
/// was made now.
pub(crate) fn make_draft(catalogue: &Catalogue, files: &mut Files<'_>, path: &str, library: &str) -> Result<(String, bool), OperationError> {
    let relative = catalogue.project().key(&draft_folder(path, library))?;
    let target = catalogue.project().tree().folder(&relative);
    if target.has_file(LIBRARY_FILE) {
        return Ok((relative, false));
    }
    let (_, text) = crate::model_files::read_file(catalogue, path)?;
    let (model, _) = crabsim_model::load_with_libraries_what_can_be_read(&text, &places(catalogue));
    let Some(linked) = model.linked.iter().find(|linked| linked.name_in_model == library) else {
        return Err(OperationError::invalid_input(format!("`{path}` uses no library `{library}`, so it has no draft of it: a draft starts from a version the model uses")));
    };
    files.make_draft(&relative, || as_a_version(linked))?;
    Ok((relative, true))
}

/// What the folder of a version holds, also of one of phase 4's, `code/lib/<name>/` with its
/// sources in `v<N>/` and its module `v<N>.wasm`, put as a version's folder is.
fn as_a_version(linked: &crabsim_model::LinkedLibrary) -> std::io::Result<Contents> {
    if linked.files.has_file(LIBRARY_FILE) {
        return contents_of(&linked.files);
    }
    let (library, version) = (&linked.library.name, linked.library.version);
    let mut contents: Contents = within(library, contents_of(&linked.files.folder(&format!("v{version}")))?).collect();
    contents.push((LIBRARY_FILE.to_string(), linked.library.save().into_bytes()));
    let wasm = format!("v{version}.wasm");
    if linked.files.has_file(&wasm) {
        contents.push((format!("{library}.wasm"), linked.files.read(&wasm)?));
    }
    Ok(contents)
}

/// The file in a draft's folder recording the classes its class operations moved or renamed since
/// the version it started from (spec issue 353, PR E6), which its `library.json` can't hold while
/// it keeps that version's number: a JSON list of `{"from": …, "to": …}` by their paths, which
/// publishing makes the new version's `moves`.
pub(crate) const DRAFT_MOVES: &str = "moves.json";

/// The moves the draft in `folder` recorded, none if it recorded none.
pub(crate) fn draft_moves(folder: &TreeFolder) -> Vec<crabsim_model::Move> {
    let text = folder.read_text(DRAFT_MOVES).unwrap_or_default();
    let list: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
    list.iter()
        .filter_map(|moved| Some(crabsim_model::Move { from: moved.get("from")?.as_str()?.to_string(), to: moved.get("to")?.as_str()?.to_string() }))
        .collect()
}

/// The text of a draft's moves file holding `moves`: empty for none, which removes the file.
pub(crate) fn draft_moves_text(moves: &[crabsim_model::Move]) -> String {
    match moves.is_empty() {
        true => String::new(),
        false => {
            let list: Vec<serde_json::Value> = moves.iter().map(|moved| serde_json::json!({ "from": moved.from, "to": moved.to })).collect();
            serde_json::to_string_pretty(&list).expect("a list serialises") + "\n"
        }
    }
}

/// Whether a linked library's `folder` is a draft in the project.
pub(crate) fn is_draft(catalogue: &Catalogue, folder: &TreeFolder) -> bool {
    catalogue.project().key_at(&folder.place()).is_some_and(|key| key.split('/').nth(2) == Some(DRAFTS_FOLDER))
}

/// A hash of every file in the draft `folder` but `target/`: its `library.json`, sources and built
/// module, by path and content, so a run knows whether the draft changed since.
pub(crate) fn draft_hash(folder: &TreeFolder) -> String {
    crabsim_model::hash_of_files(folder, &[])
}

/// The other folders holding `version` of library `name`, among the project's copy and the one
/// installed in crabsim's home, whose sources are those in `folder`.
pub(crate) fn other_copies(catalogue: &Catalogue, name: &str, version: u32, folder: &TreeFolder) -> Vec<TreeFolder> {
    [catalogue.project().tree().folder(&copy_of(name, version)), installed_at(catalogue.home(), name, version)]
        .into_iter()
        .filter(|copy| copy != folder && copy.has_file(LIBRARY_FILE) && same_version(copy, folder, name))
        .collect()
}

/// The folder in crabsim's home a library's version is installed in, there or not.
fn installed_at(home: &Path, name: &str, version: u32) -> TreeFolder {
    LibraryPlaces::version_folder(&installed_root(home), name, version).into()
}

/// Writes `bytes` as the file `name` in `folder`, of the project or of crabsim's home, whole or not
/// at all.
pub(crate) fn write_in(catalogue: &Catalogue, folder: &TreeFolder, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let place = folder.place_of(name);
    match catalogue.project().key_at(&place) {
        Some(key) => catalogue.project().write(&key, bytes),
        None => crate::contents::write_file(&place, bytes),
    }
}

/// Reads stored run `run`'s model text, of the model file at `path`, for running an observation of
/// it again: with its drafts' folders, which hold their code. Refused when it ran on a library draft
/// that changed since, or is gone: that would run another model (ADR 0040). A draft the model has
/// now that the run didn't run on isn't read.
pub(crate) fn load_to_run_again(catalogue: &Catalogue, run: &str, path: &str, text: &str) -> Result<Model, OperationError> {
    let drafts = {
        let store = catalogue.store()?;
        libraries_ran(store.connection(), run)?
    };
    let mut places = places(catalogue);
    for RanLibrary { library, draft_hash, .. } in drafts {
        let Some(hash) = draft_hash else { continue };
        let folder = catalogue.project().tree().folder(&draft_folder(path, &library));
        if !is_as_ran(&folder, &hash) {
            return Err(OperationError::invalid_input(format!(
                "`{run}` ran `{path}`'s draft of library `{library}`, which changed since or is gone, so its observations can't be run again as they ran: start a new run"
            )));
        }
        places = places.and_draft(library, folder);
    }
    crabsim_model::load_with_libraries(text, &places).map_err(|problems| OperationError::invalid_model(&format!("`{run}`'s model"), &problems))
}

/// A library a stored run used: of a draft, the version it started from and the hash of its files.
struct RanLibrary {
    library: String,
    version: u32,
    draft_hash: Option<String>,
}

fn libraries_ran(connection: &rusqlite::Connection, run: &str) -> rusqlite::Result<Vec<RanLibrary>> {
    let mut statement = connection.prepare("SELECT library, version, draft_hash FROM run_libraries WHERE run = ?1")?;
    statement.query_map([run], |row| Ok(RanLibrary { library: row.get(0)?, version: row.get(1)?, draft_hash: row.get(2)? }))?.collect()
}

/// Whether the draft in `folder` is there and as the one with `hash` was.
fn is_as_ran(folder: &TreeFolder, hash: &str) -> bool {
    folder.has_file(LIBRARY_FILE) && draft_hash(folder) == hash
}

/// Whether the model at `path` would run on the library drafts `run` ran on, as they were. A draft
/// made since counts as the version the run used until something in it changes.
pub(crate) fn same_drafts(catalogue: &Catalogue, connection: &rusqlite::Connection, run: &str, path: &str) -> rusqlite::Result<bool> {
    let places = places_for(catalogue, Some(path));
    Ok(libraries_ran(connection, run)?.iter().all(|RanLibrary { library, version, draft_hash }| {
        let now = places.draft(library, *version);
        match (draft_hash, now) {
            (Some(hash), Some(now)) => is_as_ran(now, hash),
            (Some(_), None) => false,
            (None, Some(now)) => places.find(library, *version).is_some_and(|used| same_version(&used, now, library)),
            (None, None) => true,
        }
    }))
}

/// Adds `module` to the code modules the `library.json` of the draft in `folder` (relative to the
/// project) lists, unless it does, as part of a step saving `files`. The file's text before,
/// if it changed, and its text now.
pub(crate) fn note_module(catalogue: &Catalogue, files: &mut Files<'_>, folder: &str, module: &str) -> Result<Option<(String, String)>, OperationError> {
    let text = catalogue.project().tree().read_text(&format!("{folder}/{LIBRARY_FILE}")).map_err(|error| OperationError::run_error(format!("`{folder}/{LIBRARY_FILE}` can't be read: {error}")))?;
    let mut library = crabsim_model::load_library(&text).map_err(|_| OperationError::run_error(format!("`{folder}/{LIBRARY_FILE}` has problems, so its code module can't be added")))?;
    if library.code.iter().any(|name| name == module) {
        return Ok(None);
    }
    library.code.push(module.to_string());
    let now = library.save();
    files.write(&format!("{folder}/{LIBRARY_FILE}"), &now)?;
    Ok(Some((text, now)))
}

/// Copies the model at `from`'s library drafts as the model at `to`'s, each where `to` has none,
/// as part of a step saving `files`: a copy of a model runs on the same
/// drafts. The libraries copied.
pub(crate) fn copy_drafts(catalogue: &Catalogue, files: &mut Files<'_>, from: &str, to: &str) -> Result<Vec<String>, OperationError> {
    let tree = catalogue.project().tree();
    let mut copied = Vec::new();
    for (library, folder) in drafts_of(tree, from) {
        let relative = catalogue.project().key(&draft_folder(to, &library))?;
        let target = tree.folder(&relative);
        if target.has_file(LIBRARY_FILE) {
            continue;
        }
        files.make_draft(&relative, || contents_of(&folder))?;
        copied.push(library);
    }
    Ok(copied)
}

/// What a refusal to use a version adds when a request asked for it.
pub(crate) const STAYS_WAITING: &str = ". The request stays waiting";

/// Makes `model`, the one at `path` with its library drafts, use a library version, as a request accepted or the user asks: copied into the project with
/// what it builds on, then added to the model's `libraries`, or upgraded to from the version in
/// use, its recorded moves rewriting the model. Refused, the model as it was, if the result has
/// problems, the refusal ending with `after`.
pub(crate) fn start_using(catalogue: &Catalogue, path: &str, model: &mut Model, using: &crabsim_model::UseLibrary, after: &str) -> Result<(), OperationError> {
    copy_into_folder(catalogue, &using.library, using.version)?;
    let places = places_for(catalogue, Some(path));
    let mut changed = model.clone();
    let upgrading = changed.library_version(&using.library).is_some();
    let done = if upgrading {
        changed.upgrade(&using.library, using.version, &using.answers(), &places)
    } else {
        changed.use_library(&using.library, using.version, &using.answers(), &places)
    };
    let what = format!("using library `{}` version {}", using.library, using.version);
    match done {
        Ok(()) => {}
        Err(crabsim_model::LibraryRefused::Problem(why)) => return Err(OperationError::invalid_input(format!("{what}: {why}{after}"))),
        Err(crabsim_model::LibraryRefused::Meetings(meetings)) => {
            let how = match after {
                "" => "answer them in `versions`",
                _ => "accept it with your own `versions`, or ask for changes, and the agent proposes it again answering them",
            };
            return Err(OperationError::invalid_input(format!("{what}: {}{after}", meetings_words(&meetings, how))));
        }
    }
    if let Err(problems) = crabsim_model::load_with_libraries(&changed.save(), &places) {
        let mut error = OperationError::invalid_model(&format!("the model {what}"), &problems);
        error.message += after;
        return Err(error);
    }
    *model = changed;
    Ok(())
}

/// Where versions of libraries would meet, in words, with the choices for each as `versions`
/// writes them, and `how` to answer them.
pub(crate) fn meetings_words(meetings: &[crabsim_model::VersionsMeeting], how: &str) -> String {
    let said: Vec<String> = meetings
        .iter()
        .map(|meeting| {
            let library = &meeting.library;
            // The version kept by its own name first, as the model file's message has it.
            let main = meeting.main_version();
            let users: Vec<String> = meeting
                .versions
                .iter()
                .filter(|version| version.version == main)
                .chain(meeting.versions.iter().filter(|version| version.version != main))
                .map(|version| {
                    let who: Vec<String> = version.used_by.iter().map(|(user, _)| user.as_ref().map_or("the model".to_string(), |user| format!("`{user}`"))).collect();
                    format!("{} version {}", who.join(" and "), version.version)
                })
                .collect();
            let versions: Vec<u32> = meeting.versions.iter().map(|version| version.version).collect();
            let kept = crabsim_model::kept_name(library, versions.iter().copied().find(|version| *version != main).unwrap_or(main));
            format!(
                "versions of `{library}` would meet ({}): `\"{library}\": \"{}\"` keeps them all, the others' classes named `{kept}/<path>`, or `\"{library}\": <version>` uses one of {}",
                users.join(", "),
                crabsim_model::KEEP_ALL,
                listed(&versions)
            )
        })
        .collect();
    format!("{}; {how}", said.join("; "))
}

/// Where whole library versions lie: the project's copies, then those installed.
fn roots(places: &LibraryPlaces) -> impl Iterator<Item = TreeFolder> {
    std::iter::once(places.project.folder(LIBRARIES_FOLDER)).chain(places.installed.iter().cloned())
}

/// The versions of `name` in `places`, the project's copies and those installed, each
/// once, in order, but none of another library than the project's that is installed under its name.
pub(crate) fn installed_versions(places: &LibraryPlaces, name: &str) -> Vec<u32> {
    let mut versions = versions_in(&places.copies(name));
    versions.extend(places.installed_as(name).iter().flat_map(versions_in));
    versions.sort_unstable();
    versions.dedup();
    versions
}

/// The id of the library `name` that the project uses, or else the one installed (ADR 0049), as far as
/// anyone can tell.
fn id_of(places: &LibraryPlaces, name: &str) -> Option<String> {
    Held::by(places, name).id
}

/// Whether the folders `one` and `other` hold the same version of library `name`, however each was
/// built. Not while one can't be read.
pub(crate) fn same_version(one: &TreeFolder, other: &TreeFolder, name: &str) -> bool {
    version_hash(one, name).is_some_and(|hash| version_hash(other, name) == Some(hash))
}

/// By what a library is told from another of its name (ADR 0049): its id, and what the versions of it
/// that are known here are.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Held {
    pub id: Option<String>,
    /// The hash of each version (`version_hash`).
    pub hashes: std::collections::BTreeMap<u32, String>,
}

/// Whether two libraries of one name are one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kin {
    Same,
    /// They share only the name.
    Another,
    /// Nobody can tell: one is from before libraries had ids, and no version of it is here to compare.
    Unknown,
}

impl Held {
    /// The library `name` that `places` have: the project's copies and those installed that are of it.
    pub fn by(places: &LibraryPlaces, name: &str) -> Held {
        let mut held = Held::in_folder(&places.copies(name), name);
        for versions in places.installed_as(name) {
            let installed = Held::in_folder(&versions, name);
            held.id = held.id.or(installed.id);
            for (version, hash) in installed.hashes {
                held.hashes.entry(version).or_insert(hash);
            }
        }
        held
    }

    /// The one whose versions lie in `versions`, each in its folder `v<N>`.
    pub fn in_folder(versions: &TreeFolder, name: &str) -> Held {
        let hashes = versions_in(versions).into_iter().filter_map(|version| Some((version, version_hash(&versions.folder(&format!("v{version}")), name)?))).collect();
        Held { id: library_id(versions, name), hashes }
    }

    pub fn is_here(&self) -> bool {
        !self.hashes.is_empty()
    }

    pub fn kin(&self, other: &Held) -> Kin {
        if let (Some(ours), Some(theirs)) = (&self.id, &other.id) {
            return if ours == theirs { Kin::Same } else { Kin::Another };
        }
        let mut shared = self.hashes.iter().filter_map(|(version, hash)| Some(other.hashes.get(version)? == hash)).peekable();
        match shared.peek() {
            None => Kin::Unknown,
            Some(_) => if shared.any(|same| same) { Kin::Same } else { Kin::Another },
        }
    }
}

/// An id for a new library, which no other has.
pub(crate) fn new_id(name: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    // The system's own random numbers, by which the standard library keeps its maps safe.
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    crate::edit::hash(&format!("{name} {now} {} {} {}", std::process::id(), random(), random()))[..32].to_string()
}

/// Every version of `name` there is: installed, in the project's copies, or phase 4's in
/// `code/lib/`, each once, in order. A new version takes the next number after them.
pub(crate) fn known_versions(places: &LibraryPlaces, name: &str) -> Vec<u32> {
    let mut versions = installed_versions(places, name);
    versions.extend(crate::code_files::library_versions(&places.project, name));
    versions.sort_unstable();
    versions.dedup();
    versions
}

// --- Publishing (ADR 0040, spec issue 339, PR A2b) ---

/// What publishing a library's version did.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Published {
    pub library: String,
    pub version: u32,
    /// Whether its code module was built: it is built later, before a run naming it, while Rust
    /// isn't installed. True for a version without code.
    pub built: bool,
    /// For a draft: the model now uses the new version, its draft gone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_draft: bool,
    /// For a draft published as a new library of its own: the library it was a draft of, in whose
    /// place the model uses the new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// With `was`: the libraries the model uses that build on that one, and still bring it. What they
    /// make is of its classes, which the model's lines, now naming the new library's, no longer mean.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub still_brought_by: Vec<String>,
    /// The library folder the version was put in too, where other computers find it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// For a draft: its classes that are where a newer version than the one it started from moved
    /// them, the model following.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<Moved>,
}

/// A class at another path in its library.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Moved {
    pub from: String,
    pub to: String,
}

/// Publishes what a request's publish entry names, accepted: a module of `model`'s own code as
/// the library's next version, or without a module `model`'s draft of the library, which the
/// model then uses in its place: whoever saves the model sets the draft aside with it
/// (`library_drafts::save_without_draft`). Refused, leaving nothing behind and the model
/// as it was, if the version is there already, its code doesn't build, it builds on a version
/// that isn't published, or the model can't use it.
pub(crate) fn publish(catalogue: &Catalogue, path: &str, model: &mut Model, publish: &crabsim_model::Publish) -> Result<Published, OperationError> {
    // Where the library lies in a library folder, its newer versions are installed first, so one
    // published there since the request was made is known.
    let shelf = crate::library_folders::before_publishing(catalogue, &publish.library)?;
    let mut published = match (&publish.module, &publish.from) {
        (Some(module), _) => publish_module(catalogue, path, module, &publish.library, publish.version),
        (None, None) => publish_draft(catalogue, path, model, &publish.library, publish.version),
        (None, Some(from)) => publish_as_own(catalogue, path, model, from, &publish.library, publish.version),
    }?;
    if let Some(shelf) = &shelf {
        if let Err(error) = shelf.publish(&places(catalogue), &published.library, published.version) {
            take_back(catalogue, &published);
            return Err(error);
        }
        published.folder = Some(shelf.shown());
    }
    Ok(published)
}

fn publish_module(catalogue: &Catalogue, path: &str, module: &str, name: &str, version: u32) -> Result<Published, OperationError> {
    let source = catalogue.project().tree().folder(&catalogue.project().key(&format!("{}/{module}", crabsim_model::model_code_folder(path)))?);
    if !source.has_folder("src") {
        return Err(OperationError::not_found(format!("`{path}` has no module `{module}` to publish any more")));
    }
    // The library's newest version gives the rest, its classes and what it builds on.
    let places = places(catalogue);
    let mut library = installed_versions(&places, name)
        .last()
        .and_then(|newest| places.find(name, *newest))
        .and_then(|folder| folder.read_text(LIBRARY_FILE).ok())
        .and_then(|text| crabsim_model::load_library(&text).ok())
        .unwrap_or_else(|| crabsim_model::Library { name: name.to_string(), id: Some(new_id(name)), ..crabsim_model::Library::default() });
    library.id = library.id.or_else(|| id_of(&places, name));
    library.version = version;
    library.moves.clear();
    if !library.code.iter().any(|code| code == name) {
        library.code.push(name.to_string());
    }
    let built = freeze(catalogue, library, Some(&source), None)?;
    Ok(Published { library: name.to_string(), version, built, from_draft: false, was: None, still_brought_by: Vec::new(), folder: None, moved: Vec::new() })
}

/// The model at `path`'s draft of library `name`: where it is, its `library.json` and what that says.
/// Refused if there is none, or it isn't of the version the model uses.
fn draft_to_publish(catalogue: &Catalogue, path: &str, model: &Model, name: &str) -> Result<(String, TreeFolder, String, crabsim_model::Library), OperationError> {
    let relative = draft_folder(path, name);
    let folder = catalogue.project().tree().folder(&catalogue.project().key(&relative)?);
    let text = folder.read_text(LIBRARY_FILE).map_err(|_| OperationError::not_found(format!("`{path}` has no draft of library `{name}` to publish any more")))?;
    let library = crabsim_model::load_library(&text).map_err(|problems| OperationError::invalid_model(&format!("the draft `{relative}`"), &problems))?;
    let Some(used) = model.library_version(name) else {
        return Err(OperationError::invalid_input(format!("`{path}` doesn't name library `{name}` in `libraries` any more, so its draft can't take its place")));
    };
    if library.version != used {
        return Err(OperationError::invalid_input(format!("the draft started from `{name}` version {}, but `{path}` uses version {used}: the draft isn't the model's to publish", library.version)));
    }
    // A draft builds only on published versions.
    let places = places(catalogue);
    for (dependency, at) in &library.libraries {
        if !known_versions(&places, dependency).contains(at) {
            return Err(OperationError::invalid_input(format!("the draft builds on `{dependency}` version {at}, which isn't published")));
        }
    }
    Ok((relative, folder, text, library))
}

/// Freezes `library`, made of the draft of library `name` in `folder`, with its code.
fn freeze_draft(catalogue: &Catalogue, library: crabsim_model::Library, folder: &TreeFolder, name: &str) -> Result<bool, OperationError> {
    let sources = folder.folder(name);
    let wasm = BuiltAt { folder, file: format!("{name}.wasm") };
    freeze(catalogue, library, sources.has_file("Cargo.toml").then_some(&sources), wasm.is_there().then_some(&wasm))
}

fn publish_draft(catalogue: &Catalogue, path: &str, model: &mut Model, name: &str, version: u32) -> Result<Published, OperationError> {
    let (relative, folder, text, mut library) = draft_to_publish(catalogue, path, model, name)?;
    let places = places(catalogue);
    // The version records the classes the draft moved, so a model upgrading follows them (spec
    // issue 353, PR E6), and has those a newer version moved meanwhile where that one put them
    // (issue 380).
    let own_places = places_for(catalogue, Some(path));
    let settled = crate::library_drafts::settled(&places, name, &library, &draft_moves(&folder))
        .map_err(|why| OperationError::invalid_input(format!("publishing `{relative}` as `{name}` version {version}: {why}{STAYS_WAITING}")))?;
    library = crate::library_drafts::renamed(model, &own_places, path, library, &text, &settled.renames)?;
    library.version = version;
    library.id = library.id.or_else(|| id_of(&places, name));
    library.moves = settled.moves;
    let built = freeze_draft(catalogue, library, &folder, name)?;
    let mut published = Published { library: name.to_string(), version, built, from_draft: true, was: None, still_brought_by: Vec::new(), folder: None, moved: Vec::new() };
    // The model runs on the draft, so it names its classes as the draft does, and only those a newer
    // version moved change. Refused, the version goes again.
    let mut changed = model.clone();
    for (from, to) in &settled.renames {
        changed.rename_class(&format!("{name}{}{from}", crabsim_model::PATH_SEPARATOR), &format!("{name}{}{to}", crabsim_model::PATH_SEPARATOR));
    }
    if let Some(entry) = changed.libraries.iter_mut().find(|(library, _)| library == name) {
        entry.1 = version;
    }
    let relinked = changed.answer_meetings(&[], &own_places);
    move_to_published(catalogue, path, model, changed, relinked, &published, &relative)?;
    published.moved = settled.classes_moved;
    Ok(published)
}

/// Publishes the model's draft of `from` as `name`, a new library of its own (ADR 0049): with an id
/// of its own, its code called by the new name, and the model using it in place of `from`.
fn publish_as_own(catalogue: &Catalogue, path: &str, model: &mut Model, from: &str, name: &str, version: u32) -> Result<Published, OperationError> {
    if version != 1 || !known_versions(&places(catalogue), name).is_empty() {
        return Err(OperationError::new(ErrorKind::AlreadyExists, format!("there is a library `{name}` already, so the draft of `{from}` can't become a new one of that name: give it another{STAYS_WAITING}")));
    }
    let (relative, folder, _, mut library) = draft_to_publish(catalogue, path, model, from)?;
    library.name = name.to_string();
    library.version = version;
    library.id = Some(new_id(name));
    library.moves.clear();
    library.classes.iter_mut().for_each(|class| class.attributes.rename_module(from, name));
    library.code.iter_mut().filter(|module| *module == from).for_each(|module| *module = name.to_string());
    let problems = library.check();
    if !problems.is_empty() {
        return Err(OperationError::invalid_model(&format!("the draft of `{from}` as library `{name}`"), &problems));
    }
    let built = freeze_draft(catalogue, library, &folder, from)?;
    let mut published = Published { library: name.to_string(), version, built, from_draft: true, was: Some(from.to_string()), still_brought_by: Vec::new(), folder: None, moved: Vec::new() };
    let mut changed = model.clone();
    let relinked = changed.use_in_place_of(from, name, version, &places_for(catalogue, Some(path)));
    move_to_published(catalogue, path, model, changed, relinked, &published, &relative)?;
    published.still_brought_by = model.builders_on(from).into_iter().map(str::to_string).collect();
    Ok(published)
}

/// Has `model`, the one at `path`, be `changed`, which uses what was `published` of its draft in
/// `relative`, `relinked` being what came of linking it. Refused, the version goes again.
fn move_to_published(catalogue: &Catalogue, path: &str, model: &mut Model, changed: Model, relinked: Result<(), crabsim_model::LibraryRefused>, published: &Published, relative: &str) -> Result<(), OperationError> {
    let (name, version) = (&published.library, published.version);
    let moved = match relinked {
        Ok(()) => crabsim_model::load_with_libraries(&changed.save(), &places_for(catalogue, Some(path))).map(|_| ()).map_err(|problems| OperationError::invalid_model(&format!("`{path}` on `{name}` version {version}"), &problems)),
        Err(crabsim_model::LibraryRefused::Problem(why)) => Err(OperationError::invalid_input(why)),
        Err(crabsim_model::LibraryRefused::Meetings(meetings)) => {
            let said: Vec<String> = meetings.iter().map(crabsim_model::VersionsMeeting::message).collect();
            Err(OperationError::invalid_input(format!("versions of a library would meet: {}", said.join("; "))))
        }
    };
    if let Err(mut error) = moved {
        take_back(catalogue, published);
        error.message = format!("publishing `{relative}` as `{name}` version {version}: {}. The request stays waiting", error.message);
        return Err(error);
    }
    *model = changed;
    Ok(())
}

/// Removes the version `publish` just wrote, the model that was to use it not being saved, so it
/// leaves nothing behind.
pub(crate) fn take_back(catalogue: &Catalogue, published: &Published) {
    let (name, version) = (published.library.as_str(), published.version);
    if let Some(folder) = &published.folder {
        Shelf::take_back(Path::new(folder), name, version);
    }
    let copy = catalogue.project().tree().folder(&copy_of(name, version));
    let installed = installed_at(catalogue.home(), name, version);
    // Another library of that name may be installed, which `publish` left alone.
    if same_version(&installed, &copy, name) {
        let _ = std::fs::remove_dir_all(installed.place());
    }
    let _ = catalogue.project().remove(&copy_of(name, version));
}

/// Freezes `library` as its version: its `library.json`, its code module's `sources` and built
/// `wasm`, building the module from the sources when no `.wasm` is given or it is older than them
/// and Rust is installed, into the project's `libraries/<name>/v<N>/` and crabsim's home.
/// Returns whether its module is built. Refused, leaving nothing behind, if the version is there
/// already or its code doesn't build.
fn freeze(catalogue: &Catalogue, library: crabsim_model::Library, sources: Option<&TreeFolder>, wasm: Option<&BuiltAt<'_>>) -> Result<bool, OperationError> {
    let (name, version) = (library.name.clone(), library.version);
    if known_versions(&places(catalogue), &name).contains(&version) {
        return Err(OperationError::new(
            ErrorKind::Conflict,
            format!("library `{name}` has a version {version} already, published since the request was made: decline it, and the agent proposes the next"),
        ));
    }
    write_version(catalogue, library, sources, wasm, true)
}

/// A built module beside its sources.
struct BuiltAt<'a> {
    folder: &'a TreeFolder,
    file: String,
}

impl BuiltAt<'_> {
    fn is_there(&self) -> bool {
        self.folder.has_file(&self.file)
    }

    fn read(&self) -> std::io::Result<Vec<u8>> {
        self.folder.read(&self.file)
    }
}

/// Writes `library`'s version folder as `freeze` does, whether or not the version is known, and
/// building its module only when `build` asks.
fn write_version(catalogue: &Catalogue, mut library: crabsim_model::Library, sources: Option<&TreeFolder>, wasm: Option<&BuiltAt<'_>>, build: bool) -> Result<bool, OperationError> {
    let (name, version) = (library.name.clone(), library.version);
    library.crabsim = Some(env!("CARGO_PKG_VERSION").to_string());
    // Where a table's CSV file lies is this project's own.
    library.classes.iter_mut().for_each(|class| class.attributes.csv_file = None);
    let failed = |error: std::io::Error| OperationError::run_error(format!("library `{name}` version {version} can't be written: {error}"));
    let mut contents: Contents = vec![(LIBRARY_FILE.to_string(), library.save().into_bytes())];
    let module = format!("{name}.wasm");
    let mut built = true;
    if let Some(sources) = sources {
        // The module is named like the library, whatever it was called before (ADR 0040).
        let mut crate_contents = crate::code_files::sources_in(sources).map_err(failed)?;
        crate_contents.retain(|(file, _)| file != "Cargo.toml");
        crate_contents.push(("Cargo.toml".to_string(), crate::rust::starting_manifest(&name).into_bytes()));
        let stale = wasm.is_none_or(|wasm| crate::rust::stale(sources, wasm.folder, &wasm.file));
        // Without building, a `.wasm` is kept as it is, stale or not.
        if let Some(wasm) = wasm.filter(|_| !build || !stale) {
            contents.push((module, wasm.read().map_err(failed)?));
        } else if !build {
            built = false;
        } else if let Some(toolchain) = crate::rust::Toolchain::installed(catalogue.home()) {
            contents.push((module, crate::code_files::build_aside(catalogue, &toolchain, &crate_contents, &name, version)?));
        } else {
            built = false;
        }
        contents.extend(within(&name, crate_contents));
    } else if let Some(wasm) = wasm {
        // A module read in from phase 4 may be only its `.wasm`.
        contents.push((module, wasm.read().map_err(failed)?));
    }
    catalogue.project().make_folder(&copy_of(&name, version), &contents).map_err(failed)?;
    let installed = LibraryPlaces::version_folder(&installed_root(catalogue.home()), &name, version);
    // Another library may be installed under this one's name: they are never mixed.
    if !installed.exists() && places(catalogue).another_installed(&name).is_none() {
        crate::contents::make_folder(&installed, &contents).map_err(|error| OperationError::run_error(format!("library `{name}` version {version} can't be installed in crabsim's home: {error}")))?;
    }
    Ok(built)
}

/// Versions written for an answer: `1, 2 and 3`, or `none`.
pub(crate) fn listed(versions: &[u32]) -> String {
    match versions {
        [] => "none".to_string(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")),
    }
}

/// Copies `name` at `version`, and the versions it builds on, from wherever they are installed
/// into the project's `libraries/`, each unless it is there already. Returns those copied.
pub(crate) fn copy_into_folder(catalogue: &Catalogue, name: &str, version: u32) -> Result<Vec<(String, u32)>, OperationError> {
    let mut copied = Vec::new();
    copy_with_dependencies(catalogue, name, version, &mut copied, 0)?;
    Ok(copied)
}

fn copy_with_dependencies(catalogue: &Catalogue, name: &str, version: u32, copied: &mut Vec<(String, u32)>, depth: usize) -> Result<(), OperationError> {
    if depth > 64 || copied.iter().any(|(library, at)| library == name && *at == version) {
        return Ok(());
    }
    let places = places(catalogue);
    let Some(found) = places.find(name, version) else {
        return Err(OperationError::invalid_input(format!("library `{name}` version {version} isn't installed: crabsim looked in the project's {LIBRARIES_FOLDER}/ and {}", installed_root(catalogue.home()).display())));
    };
    if found != places.project.folder(&copy_of(name, version)) {
        contents_of(&found)
            .and_then(|contents| catalogue.project().make_folder(&copy_of(name, version), &contents))
            .map_err(|error| OperationError::run_error(format!("library `{name}` version {version} can't be copied into the project: {error}")))?;
        copied.push((name.to_string(), version));
    }
    let text = found.read_text(LIBRARY_FILE).map_err(|error| OperationError::run_error(format!("library `{name}` version {version} can't be read: {error}")))?;
    if let Ok(library) = crabsim_model::load_library(&text) {
        for (dependency, at) in library.libraries {
            copy_with_dependencies(catalogue, &dependency, at, copied, depth + 1)?;
        }
    }
    Ok(())
}

/// Copies into the project each library version `model` uses that it found only in
/// crabsim's home.
pub(crate) fn keep_in_folder(catalogue: &Catalogue, model: &Model) -> Result<(), OperationError> {
    for linked in &model.linked {
        if catalogue.project().key_at(&linked.files.place()).is_none() {
            copy_into_folder(catalogue, &linked.library.name, linked.library.version)?;
        }
    }
    Ok(())
}

/// The library versions the model at `path` with this `text` uses, whether or not it has problems,
/// found in `places`. Read through the model crate, so a version kept or used in place of another
/// counts.
pub(crate) fn versions_used(places: &LibraryPlaces, path: &str, text: &str) -> Vec<(String, u32)> {
    versions_of(&crabsim_model::load_with_libraries_what_can_be_read(text, &with_drafts(places.clone(), Some(path))).0)
}

fn versions_of(model: &Model) -> Vec<(String, u32)> {
    let linked = model.linked.iter().map(|linked| (linked.library.name.clone(), linked.library.version));
    linked.chain(model.named_library_versions()).collect()
}

/// The library versions named by model files in the folder and by stored runs, each once, as
/// `(name, version)`: those the project keeps a copy of.
pub(crate) fn named_versions(catalogue: &Catalogue) -> Result<Vec<(String, u32)>, OperationError> {
    let mut named: Vec<(String, u32)> = Vec::new();
    let mut add = |name: &str, version: u32| {
        if !named.iter().any(|(library, at)| library == name && *at == version) {
            named.push((name.to_string(), version));
        }
    };
    for path in crate::model_files::model_paths(catalogue, "")? {
        let Ok(text) = catalogue.project().tree().read_text(&path) else { continue };
        for (name, version) in versions_of(&load_what_can_be_read(catalogue, Some(&path), &text).0) {
            add(&name, version);
        }
    }
    for (name, version) in catalogue.store()?.run_libraries()? {
        add(&name, version);
    }
    Ok(named)
}

// --- get_library ---

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetLibraryInput {
    /// The model file using the library, relative to the project.
    pub path: String,
    /// The library's name, one the model uses or one those build on, or `crabsim` for the
    /// built-in classes.
    pub library: String,
    /// One of its classes or MU classes, by its path in the model (`robots/Welding/Robot cell`),
    /// to get its attributes as its file writes them.
    pub class: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetLibraryOutput {
    pub library: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The model's draft of it, started from `version`, which the model uses in its place: its
    /// folder, relative to the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// For the user alone: its versions installed, in order, so the window says when a newer one
    /// is. An agent sees only what the model uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installed: Vec<u32>,
    /// Who brings it: none when the model names it in `libraries`, else the library building on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needed_by: Option<String>,
    /// The libraries it builds on, each at its version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<LibraryVersion>,
    /// Its folders, by their paths in the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Its classes and MU classes, each with its path in the model and its parent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<LibraryClass>,
    /// The enums it defines, by their names in the model (`robots/Colour`), each with its words.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub enums: std::collections::BTreeMap<String, Vec<String>>,
    /// Its code modules: get_code gives their functions and sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code: Vec<String>,
    /// With `class`: that class as its library's `library.json` writes it, naming the library's own
    /// classes by their paths in the library, without its name in front.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<serde_json::Value>,
}

#[derive(Serialize, JsonSchema)]
pub struct LibraryVersion {
    pub library: String,
    pub version: u32,
}

#[derive(Serialize, JsonSchema)]
pub struct LibraryClass {
    pub name: String,
    pub parent: String,
}

pub struct GetLibrary;

impl Operation for GetLibrary {
    const NAME: &'static str = "get_library";
    const DESCRIPTION: &'static str = "Gives a library the model at `path` uses (ADR 0040), or `crabsim` for the built-in classes: its version, what it builds on, its folders, its classes and MU classes by path with their parents, its enums and its code modules. With `class`, that class's attributes. A library's classes are read-only in a model: derive a class from one to give its own values. A model uses a library, or another version, only by a request with `use_library` the user accepts.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetLibraryInput;
    type Output = GetLibraryOutput;

    fn run(catalogue: &Catalogue, input: GetLibraryInput) -> Result<GetLibraryOutput, OperationError> {
        let (_, text) = crate::model_files::read_file(catalogue, &input.path)?;
        if input.library == BUILT_IN_LIBRARY {
            return built_in(input.class.as_deref());
        }
        let (model, _) = load_what_can_be_read(catalogue, Some(&input.path), &text);
        let linked = model.linked.iter().find(|linked| linked.name_in_model == input.library).or_else(|| model.linked.iter().find(|linked| linked.library.name == input.library));
        let Some(linked) = linked else {
            let used: Vec<String> = model.linked.iter().map(|linked| format!("`{}`", linked.name_in_model)).collect();
            let used = if used.is_empty() { "none".to_string() } else { used.join(", ") };
            return Err(OperationError::invalid_input(format!(
                "`{}` uses no library `{}` that crabsim could read: it uses {used}, besides `{}`, the built-in classes. Propose using another with a request's `use_library`",
                input.path,
                input.library,
                BUILT_IN_LIBRARY
            )));
        };
        let library = &linked.library;
        let classes: Vec<LibraryClass> = model
            .classes
            .iter()
            .filter(|class| class.library.as_deref() == Some(linked.name_in_model.as_str()))
            .map(|class| LibraryClass { name: class.name.clone(), parent: class.parent.clone() })
            .collect();
        let class = match &input.class {
            None => None,
            Some(name) => {
                let found = model.classes.iter().find(|class| class.name == *name && class.library.as_deref() == Some(linked.name_in_model.as_str()));
                let Some(found) = found else {
                    return Err(OperationError::invalid_input(format!("library `{}` has no class `{name}`: its classes are {}", linked.name_in_model, names(&classes))));
                };
                Some(class_in_file(linked, found.name.strip_prefix(&format!("{}{}", linked.name_in_model, crabsim_model::PATH_SEPARATOR)).unwrap_or(&found.name))?)
            }
        };
        Ok(GetLibraryOutput {
            library: linked.name_in_model.clone(),
            version: library.version.to_string(),
            description: library.description.clone(),
            draft: catalogue.project().key_at(&linked.files.place()).filter(|place| place.contains(&format!("/{DRAFTS_FOLDER}/"))),
            installed: if catalogue.source().is_user() { installed_versions(&places(catalogue), &library.name) } else { Vec::new() },
            needed_by: linked.needed_by.clone(),
            libraries: library.libraries.iter().map(|(library, version)| LibraryVersion { library: library.clone(), version: *version }).collect(),
            folders: library.all_folders().iter().map(|folder| format!("{}{}{folder}", linked.name_in_model, crabsim_model::PATH_SEPARATOR)).collect(),
            classes,
            enums: model.enums.iter().filter(|own| own.library.as_deref() == Some(linked.name_in_model.as_str())).map(|own| (own.name.clone(), own.words.clone())).collect(),
            code: library.code.clone(),
            class,
        })
    }
}

// --- use_library ---

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseLibraryInput {
    /// Such as `line.json`.
    pub path: String,
    /// The library's name.
    pub library: String,
    /// The version to use: later than the one the model uses, if it uses one.
    pub version: u32,
    /// Where versions of a library would then meet, which to use, by library: a version, or
    /// `"keep"` for every one, the others' classes named `<library>@<version>/<path>`.
    #[serde(default)]
    pub versions: std::collections::BTreeMap<String, crabsim_model::MeetingChoice>,
}

#[derive(Serialize, JsonSchema)]
pub struct UseLibraryOutput {
    pub path: String,
    /// SHA-256 of the file as saved.
    pub file_hash: String,
    pub library: String,
    pub version: u32,
    /// The version the model used before, for an upgrade.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<u32>,
    /// Why undo can't take this back, if the change history couldn't be written: it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_be_undone: Option<String>,
}

/// The user's own way to what an agent asks for with a request's `use_library`.
pub struct UseLibrary;

impl Operation for UseLibrary {
    const NAME: &'static str = "use_library";
    const DESCRIPTION: &'static str = "For the user: makes the model use an installed library version (ADR 0040), or upgrades it to a later one, the moves and renames the versions recorded rewriting what the model names. The version, and those it builds on, are copied into the project's `libraries/`. One step of the history. Refused, the model unchanged, where versions of a library would meet that `versions` doesn't answer. An agent asks for it with a request's `use_library`.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    const AUDIENCE: crate::Audience = crate::Audience::User;
    type Input = UseLibraryInput;
    type Output = UseLibraryOutput;

    fn run(catalogue: &Catalogue, input: UseLibraryInput) -> Result<UseLibraryOutput, OperationError> {
        let mut opened = crate::step::open(catalogue, &input.path, Purpose::Answer, Opening::default())?;
        let mut model = load(catalogue, Some(&input.path), opened.text()?).map_err(|problems| OperationError::invalid_model(&format!("`{}`", input.path), &problems))?;
        let before = model.library_version(&input.library);
        let was = model.clone();
        start_using(catalogue, &input.path, &mut model, &crabsim_model::UseLibrary { library: input.library.clone(), version: input.version, versions: input.versions }, "")?;
        // An upgrade renames classes in the lines waiting requests propose too.
        crate::agreeing::note_changes(&was, &mut model, crabsim_model::agree::USER, &crate::editing::iso(opened.editing.now()));
        let edited = model.save();
        let wording = match before {
            Some(before) => format!("upgrade the library {} from version {before} to {}", input.library, input.version),
            None => format!("use the library {} version {}", input.library, input.version),
        };
        let cant_be_undone = opened.save(&edited, (crate::history::Kind::Change, wording), &[])?;
        Ok(UseLibraryOutput { path: input.path, file_hash: crate::edit::hash(&edited), library: input.library, version: input.version, before, cant_be_undone })
    }
}

// --- list_libraries ---

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListLibrariesInput {}

#[derive(Serialize, JsonSchema)]
pub struct ListLibrariesOutput {
    pub libraries: Vec<ListedLibrary>,
}

#[derive(Serialize, JsonSchema)]
pub struct ListedLibrary {
    pub library: String,
    pub versions: Vec<u32>,
    /// The first line of the latest version's description.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// Every installed library, by name, for an agent only while the user lets it (ADR 0040).
pub struct ListLibraries;

impl Operation for ListLibraries {
    const NAME: &'static str = "list_libraries";
    const DESCRIPTION: &'static str = "Lists the installed libraries: each one's versions and what it is for. Propose using one with a request's `use_library`.";
    const EFFECT: Effect = Effect::ReadOnly;
    const AUDIENCE: crate::Audience = crate::Audience::Switched;
    type Input = ListLibrariesInput;
    type Output = ListLibrariesOutput;

    fn run(catalogue: &Catalogue, _: ListLibrariesInput) -> Result<ListLibrariesOutput, OperationError> {
        Ok(ListLibrariesOutput { libraries: installed_libraries(catalogue) })
    }
}

/// The libraries installed in crabsim's home or copied into the project, by name.
pub(crate) fn installed_libraries(catalogue: &Catalogue) -> Vec<ListedLibrary> {
    let places = places(catalogue);
    let mut names: Vec<String> = roots(&places).flat_map(|root| root.folders()).filter(|name| crabsim_model::is_library_name(name)).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .filter_map(|library| {
            let versions = installed_versions(&places, &library);
            let latest = *versions.last()?;
            let description = places
                .find(&library, latest)
                .and_then(|folder| folder.read_text(LIBRARY_FILE).ok())
                .and_then(|text| crabsim_model::load_library(&text).ok())
                .and_then(|read| read.description)
                .and_then(|description| description.lines().next().map(str::to_string))
                .unwrap_or_default();
            Some(ListedLibrary { library, versions, description })
        })
        .collect()
}

/// The class at `path` in a linked library's file, as the file holds it.
fn class_in_file(linked: &crabsim_model::LinkedLibrary, path: &str) -> Result<serde_json::Value, OperationError> {
    let unreadable = |why: String| OperationError::run_error(format!("library `{}` version {}'s {LIBRARY_FILE} can't be read: {why}", linked.library.name, linked.library.version));
    let text = linked.files.read_text(LIBRARY_FILE).map_err(|error| unreadable(error.to_string()))?;
    let file: serde_json::Value = serde_json::from_str(&text).map_err(|error| unreadable(error.to_string()))?;
    file["classes"].as_array().into_iter().flatten().find(|class| class["name"] == path).cloned().ok_or_else(|| unreadable(format!("it has no class `{path}`")))
}

fn names(classes: &[LibraryClass]) -> String {
    let mut listed: Vec<String> = classes.iter().take(20).map(|class| format!("`{}`", class.name)).collect();
    if classes.len() > 20 {
        listed.push(format!("and {} more", classes.len() - 20));
    }
    if listed.is_empty() { "none".to_string() } else { listed.join(", ") }
}

/// The default library, `crabsim`: the built-in classes, read-only, versioned with crabsim.
fn built_in(class: Option<&str>) -> Result<GetLibraryOutput, OperationError> {
    let classes: Vec<LibraryClass> = crabsim_model::BUILT_IN_CLASSES.iter().map(|name| LibraryClass { name: name.to_string(), parent: crabsim_model::built_in_parent(name).unwrap_or_default().to_string() }).collect();
    if let Some(class) = class {
        if !crabsim_model::BUILT_IN_CLASSES.contains(&class) {
            return Err(OperationError::invalid_input(format!("`{class}` isn't a built-in class: they are {}", names(&classes))));
        }
        return Err(OperationError::invalid_input(format!(
            "a built-in class's attributes are in model_file_format's topics and list_figures, not in a library file: `{class}` is one of crabsim's own"
        )));
    }
    Ok(GetLibraryOutput {
        library: BUILT_IN_LIBRARY.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        description: Some("crabsim's built-in classes, which every model may use and refine by their bare names".to_string()),
        draft: None,
        installed: Vec::new(),
        needed_by: None,
        libraries: Vec::new(),
        folders: Vec::new(),
        classes,
        enums: Default::default(),
        code: Vec::new(),
        class: None,
    })
}

// --- Reading in phase 4's code (ADR 0040, spec issue 339, PR A2c) ---

/// In `.crabsim` of a folder crabsim worked on: marks that its phase 4 code was read in as libraries.
pub(crate) const READ_IN_MARK: &str = "libraries-read-in";

/// What reading in did.
#[derive(Debug, Default)]
pub(crate) struct ReadIn {
    /// Each library version written, `code/lib/`'s and the shared modules'.
    pub libraries: Vec<(String, u32)>,
    /// Each model file that now names a shared module's library.
    pub models: Vec<String>,
    /// Each shared module left in `code/`, since a model calls it that crabsim can't change.
    pub left: Vec<String>,
}

/// Each `code/lib/<name>/v<N>/` with its `.wasm` becomes library `<name>`'s version N, and each
/// module shared in `code/` library `<module>`'s version 1, each a library holding only its code
/// module, in the project's `libraries/` and crabsim's home, unless the version is there already or, for
/// a shared module, the library is. Each model that reads, calling a shared module without naming it
/// then names its library, a change of crabsim's own in its history. What was read in goes from
/// `code/`, but a shared module some other model still calls stays there, where it is read as before.
///
/// For a crabsim file just made of a folder from before libraries (`open_folder.rs`), which keeps all
/// of it as it was.
pub(crate) fn read_in(catalogue: &Catalogue) -> Result<ReadIn, OperationError> {
    let now = crate::editing::now_ms();
    let mut done = ReadIn::default();
    let tree = catalogue.project().tree();
    let code = tree.folder(crabsim_model::CODE_FOLDER);
    // What is called `name` in `code/`.
    let take_out = |name: &str| -> Result<(), OperationError> {
        let key = format!("{}/{name}", crabsim_model::CODE_FOLDER);
        catalogue.project().remove(&key).map_err(|error| OperationError::run_error(format!("{key} can't be taken out: {error}")))
    };
    let only_code = |name: &str, version: u32| crabsim_model::Library { name: name.to_string(), version, code: vec![name.to_string()], ..crabsim_model::Library::default() };

    // `code/lib/`: every version, then the folder.
    let phase_4 = code.folder(crabsim_model::LIBRARIES);
    for name in phase_4.folders().into_iter().filter(|name| crabsim_model::is_library_name(name)) {
        for version in crate::code_files::library_versions(tree, &name) {
            if tree.has_file(&format!("{}/{LIBRARY_FILE}", copy_of(&name, version))) {
                continue;
            }
            let versions = phase_4.folder(&name);
            let sources = versions.folder(&format!("v{version}"));
            let wasm = BuiltAt { folder: &versions, file: format!("v{version}.wasm") };
            write_version(catalogue, only_code(&name, version), sources.has_folder("src").then_some(&sources), wasm.is_there().then_some(&wasm), false)?;
            done.libraries.push((name.clone(), version));
        }
    }
    if code.has_folder(crabsim_model::LIBRARIES) {
        take_out(crabsim_model::LIBRARIES)?;
    }

    // The modules shared in `code/`: a folder of sources or a `.wasm`, named as a library can be.
    let sources = code.folders().into_iter().filter(|name| code.has_folder(&format!("{name}/src")) || code.has_file(&format!("{name}/Cargo.toml")));
    let built = code.files().into_iter().filter_map(|file| file.strip_suffix(".wasm").map(str::to_string));
    let is_shared = |module: &String| module != crabsim_model::LIBRARIES && module != crabsim_model::MODELS_CODE && crabsim_model::is_library_name(module);
    let mut shared: Vec<String> = sources.chain(built).filter(is_shared).collect();
    shared.sort();
    shared.dedup();
    let before = places(catalogue);
    shared.retain(|module| known_versions(&before, module).is_empty());
    for module in &shared {
        let (sources, wasm) = (code.folder(module), BuiltAt { folder: &code, file: format!("{module}.wasm") });
        write_version(catalogue, only_code(module, 1), code.has_folder(module).then_some(&sources), wasm.is_there().then_some(&wasm), false)?;
        done.libraries.push((module.clone(), 1));
    }

    // Each model calling a shared module names its library.
    let places = places(catalogue);
    let mut still_called: Vec<String> = Vec::new();
    for path in crate::model_files::model_paths(catalogue, "")? {
        let Ok(text) = tree.read_text(&path) else { continue };
        let (model, problems) = load_what_can_be_read(catalogue, Some(&path), &text);
        let own = tree.folder(&crabsim_model::model_code_folder(&path));
        let calls: Vec<String> = model
            .code_modules()
            .into_iter()
            .filter(|module| shared.contains(module) && model.library_version(module).is_none() && !model.linked.iter().any(|linked| &linked.name_in_model == module))
            .filter(|module| !own.has_folder(module) && !own.has_file(&format!("{module}.wasm")))
            .collect();
        if calls.is_empty() {
            continue;
        }
        let key = crate::editing::key_of(catalogue, &path)?;
        let mut changed = model.clone();
        let used = problems.is_empty() && calls.iter().all(|module| changed.use_library(module, 1, &[], &places).is_ok());
        let saved = changed.save();
        if !used || crabsim_model::load_with_libraries(&saved, &places).is_err() {
            still_called.extend(calls);
            continue;
        }
        let mut files = Files::open(catalogue);
        files.write(&path, &saved)?;
        files.keep();
        let named: Vec<String> = calls.iter().map(|module| format!("`{module}`")).collect();
        let wording = format!("name the shared module {} as a library, read in from code/ (ADR 0040)", named.join(", "));
        crate::history::keep_by_crabsim(catalogue, &key, now, crate::history::Change { before: &text, after: &saved, kind: crate::history::Kind::Change, wording });
        files.finish()?;
        done.models.push(path);
    }
    for module in &shared {
        if still_called.contains(module) {
            done.left.push(module.clone());
            continue;
        }
        for name in [module.clone(), format!("{module}.wasm")] {
            if code.has_folder(&name) || code.has_file(&name) {
                take_out(&name)?;
            }
        }
    }
    Ok(done)
}
