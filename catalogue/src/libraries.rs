//! Libraries for the catalogue (ADR 0040, spec issue 339, PR A1): where installed versions and
//! the models folder's copies live, reading models with the libraries they use, copying a
//! version a model comes to use into the models folder, reading phase 4's code libraries in as
//! libraries once, and `get_library`.
//!
//! Installed versions live in crabsim's home, `<home>/libraries/<name>/v<N>/`; each version a
//! model uses is copied into the models folder's `libraries/<name>/v<N>/` (#339, question 2), so
//! a folder zipped or kept in git carries what its models and stored runs need. A model, a person
//! and an agent see only the libraries the model uses.

use crate::error::OperationError;
use crate::reading::ReadText;
use crate::saving::Files;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::{LibraryPlaces, Model, Problem, LIBRARIES_FOLDER, LIBRARY_FILE};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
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

/// Where the catalogue's models find their libraries: the models folder's copies first, then
/// those installed in crabsim's home.
pub(crate) fn places(catalogue: &Catalogue) -> LibraryPlaces {
    LibraryPlaces::new(catalogue.folder().root()).and_installed(installed_root(catalogue.home()))
}

/// Where the model at `path` finds its libraries: its library drafts first (spec issue 339,
/// PR A2), then as `places`. Without a path, as `places`.
pub(crate) fn places_for(catalogue: &Catalogue, path: Option<&str>) -> LibraryPlaces {
    with_drafts(places(catalogue), path)
}

/// `places` with the drafts the model at `path` has, if any.
fn with_drafts(mut places: LibraryPlaces, path: Option<&str>) -> LibraryPlaces {
    if let Some(path) = path {
        for (library, folder) in drafts_of(&places.project.place(), path) {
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

/// The places a stored run's model finds its libraries in: the copies in the models folder whose
/// results store `connection` is, which are kept while a stored run names them, and the drafts
/// the model at `path` has there now.
pub(crate) fn places_of_store(connection: &rusqlite::Connection, path: Option<&str>) -> LibraryPlaces {
    let models = connection.path().map(Path::new).and_then(Path::parent).and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
    with_drafts(LibraryPlaces::new(models), path)
}

/// Reads stored run `run`'s model text with its libraries, from the store's models folder, with
/// the drafts its model file has there now.
pub(crate) fn load_ran(connection: &rusqlite::Connection, run: &str, text: &str) -> Result<Model, Vec<Problem>> {
    let path: Option<String> = connection.query_row("SELECT model_path FROM runs WHERE id = ?1", [run], |row| row.get(0)).ok();
    crabsim_model::load_with_libraries(text, &places_of_store(connection, path.as_deref()))
}

// --- Library drafts (ADR 0040, spec issue 339, PR A2) ---

/// The folder in a library's folder holding its drafts, one per model.
pub const DRAFTS_FOLDER: &str = "drafts";

/// Where the model at `model`'s draft of `library` is, relative to the models folder:
/// `libraries/<library>/drafts/<model without .json>`, holding a `library.json` of the version it
/// started from, its code module's sources in `<library>/` and its built `<library>.wasm`, as a
/// version's folder does.
pub(crate) fn draft_folder(model: &str, library: &str) -> String {
    let stem = model.strip_suffix(".json").unwrap_or(model);
    format!("{LIBRARIES_FOLDER}/{library}/{DRAFTS_FOLDER}/{stem}")
}

/// The drafts the model at `model` has in the models folder `root`, by library, each a folder
/// holding a `library.json`.
pub fn drafts_of(root: &Path, model: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(root.join(LIBRARIES_FOLDER)) else { return Vec::new() };
    let mut drafts: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|library| crabsim_model::is_library_name(library))
        .map(|library| {
            let folder = root.join(draft_folder(model, &library));
            (library, folder)
        })
        .filter(|(_, folder)| folder.join(LIBRARY_FILE).is_file())
        .collect();
    drafts.sort();
    drafts
}

/// The model at `path`'s draft of `library`, made if it has none (ADR 0040): a copy of the version
/// the model uses, its `library.json`, its code module's sources and its built module, the
/// sources recorded as crabsim's own so the code operations change them. A phase 4 code library
/// is drafted in a version's shape: a `library.json` holding only its module. Returns the draft's
/// folder, relative to the models folder, and whether it was made now.
pub(crate) fn make_draft(catalogue: &Catalogue, editing: &mut crate::editing::Editing, path: &str, library: &str) -> Result<(String, bool), OperationError> {
    let relative = draft_folder(path, library);
    let target = catalogue.folder().subfolder(&relative)?;
    if target.join(LIBRARY_FILE).is_file() {
        return Ok((relative, false));
    }
    let (_, text) = crate::model_files::read_file(catalogue, path)?;
    let (model, _) = crabsim_model::load_with_libraries_what_can_be_read(&text, &places(catalogue));
    let Some(linked) = model.linked.iter().find(|linked| linked.name_in_model == library) else {
        return Err(OperationError::invalid_input(format!("`{path}` uses no library `{library}`, so it has no draft of it: a draft starts from a version the model uses")));
    };
    let version = linked.library.version;
    let made = |error: std::io::Error| OperationError::run_error(format!("the draft of `{library}` can't be made in `{relative}`: {error}"));
    if linked.folder.join(LIBRARY_FILE).is_file() {
        copy_folder(&linked.folder, &target).map_err(made)?;
    } else {
        // Phase 4's `code/lib/<name>/`: sources in `v<N>/`, the module `v<N>.wasm`.
        let partial = target.with_file_name(format!(".{}.partial", target.file_name().and_then(|name| name.to_str()).unwrap_or("draft")));
        let _ = std::fs::remove_dir_all(&partial);
        let sources = linked.folder.join(format!("v{version}"));
        if sources.is_dir() {
            copy_tree(&sources, &partial.join(library)).map_err(made)?;
        }
        std::fs::create_dir_all(&partial).map_err(made)?;
        let wasm = linked.wasm();
        if wasm.is_file() {
            std::fs::copy(&wasm, partial.join(format!("{library}.wasm"))).map_err(made)?;
        }
        std::fs::write(partial.join(LIBRARY_FILE), linked.library.save()).map_err(made)?;
        std::fs::rename(&partial, &target).map_err(made)?;
    }
    record_sources(editing, &target.join(library), &format!("{relative}/{library}"));
    Ok((relative, true))
}

/// The file in a draft's folder recording the classes its class operations moved or renamed since
/// the version it started from (spec issue 353, PR E6), which its `library.json` can't hold while
/// it keeps that version's number: a JSON list of `{"from": …, "to": …}` by their paths, which
/// publishing makes the new version's `moves`.
pub(crate) const DRAFT_MOVES: &str = "moves.json";

/// The moves the draft in `folder` recorded, none if it recorded none.
pub(crate) fn draft_moves(folder: &Path) -> Vec<crabsim_model::Move> {
    let text = std::fs::read_to_string(folder.join(DRAFT_MOVES)).unwrap_or_default();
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

/// Whether a linked library's `folder` is a draft in the models folder.
pub(crate) fn is_draft(catalogue: &Catalogue, folder: &Path) -> bool {
    folder.strip_prefix(catalogue.folder().root()).is_ok_and(|place| place.components().nth(2).is_some_and(|part| part.as_os_str() == DRAFTS_FOLDER))
}

/// A hash of every file in the draft `folder` but `target/`: its `library.json`, sources and built
/// module, by path and content, so a run knows whether the draft changed since.
pub(crate) fn draft_hash(folder: &Path) -> String {
    hash_of_files(folder, &[])
}

/// A hash of what the version of library `name` in `folder` is, however it was built: every file
/// but its built module and the `Cargo.toml` and `Cargo.lock` crabsim writes at a build. A module
/// without sources is all there is of its code, so it counts.
pub(crate) fn frozen_hash(folder: &Path, name: &str) -> String {
    let mut but = vec![format!("{name}/Cargo.toml"), format!("{name}/Cargo.lock")];
    if folder.join(name).join("src").is_dir() {
        but.push(format!("{name}.wasm"));
    }
    hash_of_files(folder, &but)
}

/// The other folders holding `version` of library `name`, among the models folder's copy and the
/// one installed in crabsim's home, whose sources are those in `folder`.
pub(crate) fn other_copies(catalogue: &Catalogue, name: &str, version: u32, folder: &Path) -> Vec<PathBuf> {
    [catalogue.folder().root().join(LIBRARIES_FOLDER), installed_root(catalogue.home())]
        .iter()
        .map(|root| LibraryPlaces::version_folder(root, name, version))
        .filter(|copy| copy != folder && copy.join(LIBRARY_FILE).is_file() && frozen_hash(copy, name) == frozen_hash(folder, name))
        .collect()
}

/// Copies the file `from` over `to`, written beside it first, so `to` is never half there.
pub(crate) fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let partial = to.with_extension("partial");
    std::fs::copy(from, &partial)?;
    std::fs::rename(&partial, to)
}

/// A hash of every file in `folder` but `target/` and those in `but`, by path and content.
fn hash_of_files(folder: &Path, but: &[String]) -> String {
    use sha2::{Digest, Sha256};
    fn files(folder: &Path, relative: &str, found: &mut Vec<(String, PathBuf)>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let inner = if relative.is_empty() { name.clone() } else { format!("{relative}/{name}") };
            if path.is_dir() {
                if name != "target" {
                    files(&path, &inner, found);
                }
            } else {
                found.push((inner, path));
            }
        }
    }
    let mut found = Vec::new();
    files(folder, "", &mut found);
    found.retain(|(name, _)| !but.contains(name));
    found.sort();
    let mut hasher = Sha256::new();
    for (name, path) in found {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(std::fs::read(&path).unwrap_or_default());
        hasher.update([0]);
    }
    hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Refused when stored run `run` used a library draft that changed since, or is gone: running
/// one of its observations again would run another model (ADR 0040).
pub(crate) fn same_drafts(catalogue: &Catalogue, connection: &rusqlite::Connection, run: &str, path: &str) -> Result<(), OperationError> {
    let mut statement = connection.prepare("SELECT library, draft_hash FROM run_libraries WHERE run = ?1 AND draft_hash IS NOT NULL")?;
    let drafts = statement.query_map([run], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    for (library, hash) in drafts {
        let folder = catalogue.folder().root().join(draft_folder(path, &library));
        if !folder.join(LIBRARY_FILE).is_file() || draft_hash(&folder) != hash {
            return Err(OperationError::invalid_input(format!(
                "`{run}` ran `{path}`'s draft of library `{library}`, which changed since or is gone, so its observations can't be run again as they ran: start a new run"
            )));
        }
    }
    Ok(())
}

/// Adds `module` to the code modules the `library.json` of the draft in `folder` (relative to the
/// models folder) lists, unless it does, as part of a step saving `files`. The file's text before,
/// if it changed.
pub(crate) fn note_module(catalogue: &Catalogue, files: &mut Files<'_>, folder: &str, module: &str) -> Result<Option<String>, OperationError> {
    let file = catalogue.folder().subfolder(&format!("{folder}/{LIBRARY_FILE}"))?;
    let text = std::fs::read_to_string(&file).map_err(|error| OperationError::run_error(format!("`{folder}/{LIBRARY_FILE}` can't be read: {error}")))?;
    let mut library = crabsim_model::load_library(&text).map_err(|_| OperationError::run_error(format!("`{folder}/{LIBRARY_FILE}` has problems, so its code module can't be added")))?;
    if library.code.iter().any(|name| name == module) {
        return Ok(None);
    }
    library.code.push(module.to_string());
    files.write(&format!("{folder}/{LIBRARY_FILE}"), &library.save())?;
    Ok(Some(text))
}

/// Copies the model at `from`'s library drafts as the model at `to`'s, each where `to` has none,
/// as crabsim's own files, as part of a step saving `files`: a copy of a model runs on the same
/// drafts. The libraries copied.
pub(crate) fn copy_drafts(catalogue: &Catalogue, editing: &mut crate::editing::Editing, files: &mut Files<'_>, from: &str, to: &str) -> Result<Vec<String>, OperationError> {
    let root = catalogue.folder().root();
    let mut copied = Vec::new();
    for (library, folder) in drafts_of(root, from) {
        let relative = draft_folder(to, &library);
        let target = catalogue.folder().subfolder(&relative)?;
        if target.exists() {
            continue;
        }
        copy_folder(&folder, &target).map_err(|error| files.put_back(OperationError::run_error(format!("the draft `{relative}` can't be written: {error}"))))?;
        files.made_folder(&relative, &target);
        record_sources(editing, &target, &relative);
        copied.push(library);
    }
    Ok(copied)
}

/// Records each text file under `folder`, but `target/`, as crabsim's own at `key`.
pub(crate) fn record_sources(editing: &mut crate::editing::Editing, folder: &Path, key: &str) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if path.is_dir() {
            if name != "target" {
                record_sources(editing, &path, &format!("{key}/{name}"));
            }
        } else if let Ok(text) = std::fs::read_to_string(&path) {
            editing.record_at(format!("{key}/{name}"), &text);
        }
    }
}

/// What a refusal to use a version adds when a request asked for it.
pub(crate) const STAYS_WAITING: &str = ". The request stays waiting";

/// Makes `model`, the one at `path` with its library drafts, use a library version, as a request accepted or the user asks: copied into the models folder with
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

/// The versions of `name` in `places`, the models folder's copies and those installed, each
/// once, in order.
pub(crate) fn installed_versions(places: &LibraryPlaces, name: &str) -> Vec<u32> {
    let mut versions: Vec<u32> = std::iter::once(places.project.place_of(LIBRARIES_FOLDER))
        .chain(places.installed.iter().map(crabsim_model::TreeFolder::place))
        .filter_map(|root| std::fs::read_dir(root.join(name)).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|entry| entry.path().join(LIBRARY_FILE).is_file())
        .filter_map(|entry| entry.file_name().to_str()?.strip_prefix('v')?.parse().ok())
        .collect();
    versions.sort_unstable();
    versions.dedup();
    versions
}

/// Every version of `name` there is: installed, in the models folder's copies, or phase 4's in
/// `code/lib/`, each once, in order. A new version takes the next number after them.
pub(crate) fn known_versions(places: &LibraryPlaces, name: &str) -> Vec<u32> {
    let mut versions = installed_versions(places, name);
    versions.extend(crate::code_files::library_versions(&places.project.place(), name));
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
    match &publish.module {
        Some(module) => publish_module(catalogue, path, module, &publish.library, publish.version),
        None => publish_draft(catalogue, path, model, &publish.library, publish.version),
    }
}

fn publish_module(catalogue: &Catalogue, path: &str, module: &str, name: &str, version: u32) -> Result<Published, OperationError> {
    let source = catalogue.folder().subfolder(&format!("{}/{module}", crabsim_model::model_code_folder(path)))?;
    if !source.join("src").is_dir() {
        return Err(OperationError::not_found(format!("`{path}` has no module `{module}` to publish any more")));
    }
    // The library's newest version gives the rest, its classes and what it builds on.
    let places = places(catalogue);
    let mut library = installed_versions(&places, name)
        .last()
        .and_then(|newest| places.find(name, *newest))
        .and_then(|folder| folder.read_text(LIBRARY_FILE).ok())
        .and_then(|text| crabsim_model::load_library(&text).ok())
        .unwrap_or_else(|| crabsim_model::Library { name: name.to_string(), ..crabsim_model::Library::default() });
    library.version = version;
    library.moves.clear();
    if !library.code.iter().any(|code| code == name) {
        library.code.push(name.to_string());
    }
    let built = freeze(catalogue, library, Some(&source), None)?;
    Ok(Published { library: name.to_string(), version, built, from_draft: false, moved: Vec::new() })
}

fn publish_draft(catalogue: &Catalogue, path: &str, model: &mut Model, name: &str, version: u32) -> Result<Published, OperationError> {
    let relative = draft_folder(path, name);
    let folder = catalogue.folder().subfolder(&relative)?;
    let text = std::fs::read_to_string(folder.join(LIBRARY_FILE)).map_err(|_| OperationError::not_found(format!("`{path}` has no draft of library `{name}` to publish any more")))?;
    let mut library = crabsim_model::load_library(&text).map_err(|problems| OperationError::invalid_model(&format!("the draft `{relative}`"), &problems))?;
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
    // The version records the classes the draft moved, so a model upgrading follows them (spec
    // issue 353, PR E6), and has those a newer version moved meanwhile where that one put them
    // (issue 380).
    let own_places = places_for(catalogue, Some(path));
    let settled = crate::library_drafts::settled(&places, name, &library, &draft_moves(&folder))
        .map_err(|why| OperationError::invalid_input(format!("publishing `{relative}` as `{name}` version {version}: {why}{STAYS_WAITING}")))?;
    library = crate::library_drafts::renamed(model, &own_places, path, library, &text, &settled.renames)?;
    library.version = version;
    library.moves = settled.moves;
    let sources = folder.join(name);
    let wasm = folder.join(format!("{name}.wasm"));
    let built = freeze(catalogue, library, sources.join("Cargo.toml").is_file().then_some(sources.as_path()), wasm.is_file().then_some(wasm.as_path()))?;
    // The model runs on the draft, so it names its classes as the draft does, and only those a newer
    // version moved change. Refused, the version goes again.
    let mut changed = model.clone();
    for (from, to) in &settled.renames {
        changed.rename_class(&format!("{name}{}{from}", crabsim_model::PATH_SEPARATOR), &format!("{name}{}{to}", crabsim_model::PATH_SEPARATOR));
    }
    if let Some(entry) = changed.libraries.iter_mut().find(|(library, _)| library == name) {
        entry.1 = version;
    }
    let moved = match changed.answer_meetings(&[], &own_places) {
        Ok(()) => crabsim_model::load_with_libraries(&changed.save(), &own_places).map(|_| ()).map_err(|problems| OperationError::invalid_model(&format!("`{path}` on `{name}` version {version}"), &problems)),
        Err(crabsim_model::LibraryRefused::Problem(why)) => Err(OperationError::invalid_input(why)),
        Err(crabsim_model::LibraryRefused::Meetings(meetings)) => {
            let said: Vec<String> = meetings.iter().map(crabsim_model::VersionsMeeting::message).collect();
            Err(OperationError::invalid_input(format!("versions of a library would meet: {}", said.join("; "))))
        }
    };
    if let Err(mut error) = moved {
        take_back(catalogue, name, version);
        error.message = format!("publishing `{relative}` as `{name}` version {version}: {}. The request stays waiting", error.message);
        return Err(error);
    }
    *model = changed;
    let moved = settled.classes_moved;
    Ok(Published { library: name.to_string(), version, built, from_draft: true, moved })
}

/// Removes the version `publish` just wrote, the model that was to use it not being saved, so it
/// leaves nothing behind.
pub(crate) fn take_back(catalogue: &Catalogue, name: &str, version: u32) {
    let _ = std::fs::remove_dir_all(LibraryPlaces::version_folder(&catalogue.folder().root().join(LIBRARIES_FOLDER), name, version));
    let _ = std::fs::remove_dir_all(LibraryPlaces::version_folder(&installed_root(catalogue.home()), name, version));
}

/// Freezes `library` as its version: its `library.json`, its code module's `sources` and built
/// `wasm`, building the module from the sources when no `.wasm` is given or it is older than them
/// and Rust is installed, into the models folder's `libraries/<name>/v<N>/` and crabsim's home.
/// Returns whether its module is built. Refused, leaving nothing behind, if the version is there
/// already or its code doesn't build.
fn freeze(catalogue: &Catalogue, library: crabsim_model::Library, sources: Option<&Path>, wasm: Option<&Path>) -> Result<bool, OperationError> {
    let (name, version) = (library.name.clone(), library.version);
    if known_versions(&places(catalogue), &name).contains(&version) {
        return Err(OperationError::new(
            crate::error::ErrorKind::Conflict,
            format!("library `{name}` has a version {version} already, published since the request was made: decline it, and the agent proposes the next"),
        ));
    }
    write_version(catalogue, library, sources, wasm, true)
}

/// Writes `library`'s version folder as `freeze` does, whether or not the version is known, and
/// building its module only when `build` asks.
fn write_version(catalogue: &Catalogue, mut library: crabsim_model::Library, sources: Option<&Path>, wasm: Option<&Path>, build: bool) -> Result<bool, OperationError> {
    let (name, version) = (library.name.clone(), library.version);
    library.crabsim = Some(env!("CARGO_PKG_VERSION").to_string());
    // Where a table's CSV file lies is this folder's own.
    library.classes.iter_mut().for_each(|class| class.attributes.csv_file = None);
    let target = LibraryPlaces::version_folder(&catalogue.folder().root().join(LIBRARIES_FOLDER), &name, version);
    let partial = target.with_file_name(format!(".v{version}.partial"));
    let _ = std::fs::remove_dir_all(&partial);
    let failed = |error: std::io::Error| OperationError::run_error(format!("library `{name}` version {version} can't be written: {error}"));
    let result = (|| {
        std::fs::create_dir_all(&partial).map_err(failed)?;
        std::fs::write(partial.join(LIBRARY_FILE), library.save()).map_err(failed)?;
        let mut built = true;
        if let Some(sources) = sources {
            // The module is named like the library, whatever it was called before (ADR 0040).
            let crate_folder = partial.join(&name);
            crate::code_files::copy_sources(sources, &crate_folder)?;
            std::fs::write(crate_folder.join("Cargo.toml"), crate::rust::starting_manifest(&name)).map_err(failed)?;
            let _ = std::fs::remove_file(crate_folder.join("Cargo.lock"));
            let stale = wasm.is_none_or(|wasm| crate::rust::stale(sources, wasm));
            // Without building, a `.wasm` is kept as it is, stale or not.
            if let Some(wasm) = wasm.filter(|_| !build || !stale) {
                std::fs::copy(wasm, partial.join(format!("{name}.wasm"))).map_err(failed)?;
            } else if !build {
                built = false;
            } else if let Some(toolchain) = crate::rust::Toolchain::installed(catalogue.home()) {
                let key = format!("{LIBRARIES_FOLDER}/{name}/v{version}/{name}.wasm");
                crate::code_files::build_library(&toolchain, &crate_folder, &partial.join(format!("{name}.wasm")), key, &name, version)?;
            } else {
                built = false;
            }
        } else if let Some(wasm) = wasm {
            // A module read in from phase 4 may be only its `.wasm`.
            std::fs::copy(wasm, partial.join(format!("{name}.wasm"))).map_err(failed)?;
        }
        std::fs::rename(&partial, &target).map_err(failed)?;
        Ok(built)
    })();
    let built = match result {
        Ok(built) => built,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(error);
        }
    };
    let installed = LibraryPlaces::version_folder(&installed_root(catalogue.home()), &name, version);
    if !installed.exists() {
        copy_folder(&target, &installed).map_err(|error| OperationError::run_error(format!("library `{name}` version {version} can't be installed in crabsim's home: {error}")))?;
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
/// into the models folder's `libraries/`, each unless it is there already. Returns those copied.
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
    let Some(found) = places.find(name, version).map(|folder| folder.place()) else {
        return Err(OperationError::invalid_input(format!("library `{name}` version {version} isn't installed: crabsim looked in the models folder's {LIBRARIES_FOLDER}/ and {}", installed_root(catalogue.home()).display())));
    };
    let target = LibraryPlaces::version_folder(&catalogue.folder().root().join(LIBRARIES_FOLDER), name, version);
    if found != target {
        copy_folder(&found, &target).map_err(|error| OperationError::run_error(format!("library `{name}` version {version} can't be copied into the models folder: {error}")))?;
        copied.push((name.to_string(), version));
    }
    let text = std::fs::read_to_string(target.join(LIBRARY_FILE)).map_err(|error| OperationError::run_error(format!("library `{name}` version {version} can't be read: {error}")))?;
    if let Ok(library) = crabsim_model::load_library(&text) {
        for (dependency, at) in library.libraries {
            copy_with_dependencies(catalogue, &dependency, at, copied, depth + 1)?;
        }
    }
    Ok(())
}

/// Copies into the models folder each library version `model` uses that it found only in
/// crabsim's home.
pub(crate) fn keep_in_folder(catalogue: &Catalogue, model: &Model) -> Result<(), OperationError> {
    let root = catalogue.folder().root();
    for linked in &model.linked {
        if !linked.folder.starts_with(root) {
            copy_into_folder(catalogue, &linked.library.name, linked.library.version)?;
        }
    }
    Ok(())
}

/// Copies a folder and everything in it, written first beside `to` and moved in place, so a
/// version is never half there. Build output (`target/`) stays behind.
pub(crate) fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    let parent = to.parent().expect("a version folder has a parent");
    std::fs::create_dir_all(parent)?;
    let partial = parent.join(format!(".{}.partial", to.file_name().and_then(|name| name.to_str()).unwrap_or("copy")));
    let _ = std::fs::remove_dir_all(&partial);
    copy_tree(from, &partial)?;
    std::fs::rename(&partial, to)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "target" {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &to.join(&name))?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

/// The library versions named by model files in the folder and by stored runs, each once, as
/// `(name, version)`: those the models folder keeps a copy of.
pub(crate) fn named_versions(catalogue: &Catalogue) -> Result<Vec<(String, u32)>, OperationError> {
    let mut named: Vec<(String, u32)> = Vec::new();
    let mut add = |name: &str, version: u32| {
        if !named.iter().any(|(library, at)| library == name && *at == version) {
            named.push((name.to_string(), version));
        }
    };
    for path in crate::model_files::model_paths(catalogue, catalogue.folder().root().to_path_buf())? {
        let Ok(text) = std::fs::read_to_string(catalogue.folder().model_file(&path)?) else { continue };
        // Read through the model crate, so a version kept or used in place of another counts, and
        // a model with problems still names what it names.
        let (model, _) = load_what_can_be_read(catalogue, Some(&path), &text);
        for linked in &model.linked {
            add(&linked.library.name, linked.library.version);
        }
        for (name, version) in model.named_library_versions() {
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
    /// The model file using the library, relative to the models folder.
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
    /// folder, relative to the models folder.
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
            draft: linked.folder.strip_prefix(catalogue.folder().root()).ok().map(|place| place.to_string_lossy().replace('\\', "/")).filter(|place| place.contains(&format!("/{DRAFTS_FOLDER}/"))),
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
    const DESCRIPTION: &'static str = "For the user: makes the model use an installed library version (ADR 0040), or upgrades it to a later one, the moves and renames the versions recorded rewriting what the model names. The version, and those it builds on, are copied into the models folder's `libraries/`. One step of the history. Refused, the model unchanged, where versions of a library would meet that `versions` doesn't answer. An agent asks for it with a request's `use_library`.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    const AUDIENCE: crate::Audience = crate::Audience::User;
    type Input = UseLibraryInput;
    type Output = UseLibraryOutput;

    fn run(catalogue: &Catalogue, input: UseLibraryInput) -> Result<UseLibraryOutput, OperationError> {
        let mut editing = crate::editing::before_change(catalogue, &input.path, None)?;
        let (_, text) = crate::model_files::read_file(catalogue, &input.path)?;
        let mut model = load(catalogue, Some(&input.path), &text).map_err(|problems| OperationError::invalid_model(&format!("`{}`", input.path), &problems))?;
        let before = model.library_version(&input.library);
        let was = model.clone();
        start_using(catalogue, &input.path, &mut model, &crabsim_model::UseLibrary { library: input.library.clone(), version: input.version, versions: input.versions }, "")?;
        // An upgrade renames classes in the lines waiting requests propose too.
        crate::agreeing::note_changes(&was, &mut model, crabsim_model::agree::USER, &crate::editing::iso(editing.now()));
        let edited = model.save();
        let mut files = editing.files(catalogue);
        files.write(&input.path, &edited)?;
        files.keep();
        editing.record(&edited);
        let wording = match before {
            Some(before) => format!("upgrade the library {} from version {before} to {}", input.library, input.version),
            None => format!("use the library {} version {}", input.library, input.version),
        };
        let change = crate::history::Change { before: crate::history::Before::Text(&text), after: &edited, kind: crate::history::Kind::Change, wording };
        let cant_be_undone = crate::history::keep(catalogue, &editing, &input.path, change);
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

/// The libraries installed in crabsim's home or copied into the models folder, by name.
pub(crate) fn installed_libraries(catalogue: &Catalogue) -> Vec<ListedLibrary> {
    let places = places(catalogue);
    let mut names: Vec<String> = std::iter::once(places.project.place_of(LIBRARIES_FOLDER))
        .chain(places.installed.iter().map(crabsim_model::TreeFolder::place))
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| crabsim_model::is_library_name(name))
        .collect();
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
    let text = std::fs::read_to_string(linked.folder.join(LIBRARY_FILE)).map_err(|error| unreadable(error.to_string()))?;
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

/// In crabsim's own folder: marks a models folder whose phase 4 code is read in as libraries.
pub const READ_IN_MARK: &str = "libraries-read-in";
/// In crabsim's own folder: where what was read in is kept as it was, in a folder per time.
pub const READ_IN_FOLDER: &str = "read-in";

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

/// Reads in phase 4's code as libraries on the first open of a models folder made before them,
/// once (ADR 0040): `older` says crabsim's own folder was there before this open, and a new
/// folder is only marked. A failure is logged, and tried again at the next open.
pub(crate) fn read_in(catalogue: &Catalogue, older: bool) {
    let crabsim = catalogue.folder().crabsim_folder();
    if crabsim.join(READ_IN_MARK).exists() {
        return;
    }
    if !older {
        let _ = std::fs::create_dir_all(&crabsim);
        let _ = std::fs::write(crabsim.join(READ_IN_MARK), READ_IN_NOTE);
        return;
    }
    match read_in_now(catalogue) {
        Ok(done) if done.libraries.is_empty() => {}
        Ok(done) => log::info!("read in phase 4's code as libraries: {:?}, naming them in {:?}, leaving {:?} in code/", done.libraries, done.models, done.left),
        Err(error) => log::warn!("phase 4's code wasn't read in as libraries, so it is tried again at the next open: {error}"),
    }
}

const READ_IN_NOTE: &str = "crabsim reads in code/lib/ and the modules shared in code/ as libraries once (ADR 0040); this file says it has.\n";

/// Each `code/lib/<name>/v<N>/` with its `.wasm` becomes library `<name>`'s version N, and each
/// module shared in `code/` library `<module>`'s version 1, each a library holding only its code
/// module, in the models folder's `libraries/` and crabsim's home, unless the version is there
/// already or, for a shared module, the library is. Each model file crabsim saved as it is, and
/// that reads, calling a shared module without naming it then names its library, a change of
/// crabsim's own in its history. What was read in moves into `.crabsim/read-in/<time>/`, but a
/// shared module some other model still calls stays in `code/`, where it is read as before.
pub(crate) fn read_in_now(catalogue: &Catalogue) -> Result<ReadIn, OperationError> {
    // Held, the edit state's lock lets one process read in.
    let mut step = crate::editing::CrabsimStep::open(catalogue)?;
    let crabsim = catalogue.folder().crabsim_folder();
    let mut done = ReadIn::default();
    if crabsim.join(READ_IN_MARK).exists() {
        return Ok(done);
    }
    let root = catalogue.folder().root().to_path_buf();
    let code = root.join(crabsim_model::CODE_FOLDER);
    let kept = crabsim.join(READ_IN_FOLDER).join(step.now.to_string()).join(crabsim_model::CODE_FOLDER);
    let move_away = |from: &Path, name: &std::ffi::OsStr| -> Result<(), OperationError> {
        std::fs::create_dir_all(&kept).and_then(|()| std::fs::rename(from, kept.join(name))).map_err(|error| OperationError::run_error(format!("{} can't be moved into {}: {error}", from.display(), kept.display())))
    };
    let only_code = |name: &str, version: u32| crabsim_model::Library { name: name.to_string(), version, code: vec![name.to_string()], ..crabsim_model::Library::default() };
    let copies = root.join(LIBRARIES_FOLDER);

    // `code/lib/`: every version, then the folder.
    let phase_4 = code.join(crabsim_model::LIBRARIES);
    let mut names: Vec<String> = std::fs::read_dir(&phase_4).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| crabsim_model::is_library_name(name)).collect();
    names.sort();
    for name in &names {
        for version in crate::code_files::library_versions(&root, name) {
            if LibraryPlaces::version_folder(&copies, name, version).join(LIBRARY_FILE).is_file() {
                continue;
            }
            let sources = root.join(crabsim_model::library_folder(name)).join(format!("v{version}"));
            let wasm = root.join(crabsim_model::library_wasm(name, version));
            write_version(catalogue, only_code(name, version), sources.join("src").is_dir().then_some(sources.as_path()), wasm.is_file().then_some(wasm.as_path()), false)?;
            done.libraries.push((name.clone(), version));
        }
    }
    if phase_4.is_dir() {
        move_away(&phase_4, phase_4.file_name().expect("a folder's name"))?;
    }

    // The modules shared in `code/`: a folder of sources or a `.wasm`, named as a library can be.
    let mut shared: Vec<String> = std::fs::read_dir(&code)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let path = entry.path();
            let module = if path.is_dir() { (path.join("src").is_dir() || path.join("Cargo.toml").is_file()).then_some(name)? } else { name.strip_suffix(".wasm")?.to_string() };
            (module != crabsim_model::LIBRARIES && module != crabsim_model::MODELS_CODE && crabsim_model::is_library_name(&module)).then_some(module)
        })
        .collect();
    shared.sort();
    shared.dedup();
    let before = places(catalogue);
    shared.retain(|module| known_versions(&before, module).is_empty());
    for module in &shared {
        let (sources, wasm) = (code.join(module), code.join(format!("{module}.wasm")));
        write_version(catalogue, only_code(module, 1), sources.is_dir().then_some(sources.as_path()), wasm.is_file().then_some(wasm.as_path()), false)?;
        done.libraries.push((module.clone(), 1));
    }

    // Each model calling a shared module names its library.
    let places = places(catalogue);
    let mut still_called: Vec<String> = Vec::new();
    for path in crate::model_files::model_paths(catalogue, root.clone())? {
        let file = catalogue.folder().model_file(&path)?;
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let (model, problems) = load_what_can_be_read(catalogue, Some(&path), &text);
        let own = root.join(crabsim_model::model_code_folder(&path));
        let calls: Vec<String> = model
            .code_modules()
            .into_iter()
            .filter(|module| shared.contains(module) && model.library_version(module).is_none() && !model.linked.iter().any(|linked| &linked.name_in_model == module))
            .filter(|module| !own.join(module).is_dir() && !own.join(format!("{module}.wasm")).is_file())
            .collect();
        if calls.is_empty() {
            continue;
        }
        let key = crate::editing::key_of(catalogue, &path)?;
        let mut changed = model.clone();
        let used = problems.is_empty() && step.recorded(&key, &text) && calls.iter().all(|module| changed.use_library(module, 1, &[], &places).is_ok());
        let saved = changed.save();
        if !used || crabsim_model::load_with_libraries(&saved, &places).is_err() {
            still_called.extend(calls);
            continue;
        }
        let mut files = step.files(catalogue);
        files.write(&path, &saved)?;
        files.keep();
        step.record(&key, &saved);
        let named: Vec<String> = calls.iter().map(|module| format!("`{module}`")).collect();
        let wording = format!("name the shared module {} as a library, read in from code/ (ADR 0040)", named.join(", "));
        crate::history::keep_by_crabsim(catalogue, &key, step.now, crate::history::Change { before: crate::history::Before::Text(&text), after: &saved, kind: crate::history::Kind::Change, wording });
        done.models.push(path);
    }
    for module in &shared {
        if still_called.contains(module) {
            done.left.push(module.clone());
            continue;
        }
        for name in [module.clone(), format!("{module}.wasm")] {
            let path = code.join(&name);
            if path.exists() {
                move_away(&path, std::ffi::OsStr::new(&name))?;
            }
        }
    }
    std::fs::write(crabsim.join(READ_IN_MARK), READ_IN_NOTE).map_err(|error| OperationError::run_error(format!("crabsim's mark of reading in can't be written: {error}")))?;
    step.finish()?;
    Ok(done)
}
