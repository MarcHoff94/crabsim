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
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::{LibraryPlaces, Model, Problem, LIBRARIES_FOLDER, LIBRARY_FILE};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The default library's name: crabsim's built-in classes, which models name bare.
pub const BUILT_IN_LIBRARY: &str = "crabsim";

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetLibrary>()]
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
        for (library, folder) in drafts_of(&places.models_folder, path) {
            places = places.and_draft(library, folder);
        }
    }
    places
}

/// Reads the model file at `path`, whose text is `text`, with the libraries it uses linked in,
/// its drafts of them in place of the versions they started from, or every problem.
pub(crate) fn load(catalogue: &Catalogue, path: Option<&str>, text: &str) -> Result<Model, Vec<Problem>> {
    crabsim_model::load_with_libraries(text, &places_for(catalogue, path))
}

/// As `load`, keeping on past problems.
pub(crate) fn load_what_can_be_read(catalogue: &Catalogue, path: Option<&str>, text: &str) -> (Model, Vec<Problem>) {
    crabsim_model::load_with_libraries_what_can_be_read(text, &places_for(catalogue, path))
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

/// Whether a linked library's `folder` is a draft in the models folder.
pub(crate) fn is_draft(catalogue: &Catalogue, folder: &Path) -> bool {
    folder.strip_prefix(catalogue.folder().root()).is_ok_and(|place| place.components().nth(2).is_some_and(|part| part.as_os_str() == DRAFTS_FOLDER))
}

/// A hash of every file in the draft `folder` but `target/`: its `library.json`, sources and built
/// module, by path and content, so a run knows whether the draft changed since.
pub(crate) fn draft_hash(folder: &Path) -> String {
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

/// Adds `module` to the code modules of the draft in `folder` (relative to the models folder),
/// when its first file makes it.
pub(crate) fn note_module(catalogue: &Catalogue, folder: &str, module: &str) -> Result<(), OperationError> {
    let file = catalogue.folder().subfolder(&format!("{folder}/{LIBRARY_FILE}"))?;
    let text = std::fs::read_to_string(&file).map_err(|error| OperationError::run_error(format!("`{folder}/{LIBRARY_FILE}` can't be read: {error}")))?;
    let mut library = crabsim_model::load_library(&text).map_err(|_| OperationError::run_error(format!("`{folder}/{LIBRARY_FILE}` has problems, so its code module can't be added")))?;
    if !library.code.iter().any(|name| name == module) {
        library.code.push(module.to_string());
        std::fs::write(&file, library.save()).map_err(|error| OperationError::run_error(format!("`{folder}/{LIBRARY_FILE}` can't be written: {error}")))?;
    }
    Ok(())
}

/// Records each text file under `folder`, but `target/`, as crabsim's own at `key`.
fn record_sources(editing: &mut crate::editing::Editing, folder: &Path, key: &str) {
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

/// Makes `model` use the library version a request accepted: copied into the models folder with
/// what it builds on, then added to the model's `libraries`, or upgraded to from the version in
/// use, its recorded moves rewriting the model. Refused, the model as it was, if the result has
/// problems.
pub(crate) fn start_using(catalogue: &Catalogue, model: &mut Model, using: &crabsim_model::UseLibrary) -> Result<(), OperationError> {
    copy_into_folder(catalogue, &using.library, using.version)?;
    let places = places(catalogue);
    let mut changed = model.clone();
    let done = if changed.library_version(&using.library).is_some() {
        changed.upgrade(&using.library, using.version, &[], &places)
    } else {
        changed.use_library(&using.library, using.version, &[], &places)
    };
    let what = format!("using library `{}` version {}", using.library, using.version);
    match done {
        Ok(()) => {}
        Err(crabsim_model::LibraryRefused::Problem(why)) => return Err(OperationError::invalid_input(format!("{what}: {why}. The request stays waiting"))),
        Err(crabsim_model::LibraryRefused::Meetings(meetings)) => {
            let said: Vec<String> = meetings.iter().map(crabsim_model::VersionsMeeting::message).collect();
            return Err(OperationError::invalid_input(format!(
                "{what}, versions of a library would meet: {}. Choosing between them is the window's for now: the request stays waiting",
                said.join("; ")
            )));
        }
    }
    if let Err(problems) = crabsim_model::load_with_libraries(&changed.save(), &places) {
        let mut error = OperationError::invalid_model(&format!("the model {what}"), &problems);
        error.message += ": the request stays waiting";
        return Err(error);
    }
    *model = changed;
    Ok(())
}

/// The versions of `name` in `places`, the models folder's copies and those installed, each
/// once, in order.
pub(crate) fn installed_versions(places: &LibraryPlaces, name: &str) -> Vec<u32> {
    let mut versions: Vec<u32> = std::iter::once(places.models_folder.join(LIBRARIES_FOLDER))
        .chain(places.installed.iter().cloned())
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
    versions.extend(crate::code_files::library_versions(&places.models_folder, name));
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
}

/// Publishes what a request's publish entry names, accepted: a module of `model`'s own code as
/// the library's next version, or without a module `model`'s draft of the library, which the
/// model then uses in its place, the draft removed. Refused, leaving nothing behind and the model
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
        .and_then(|folder| std::fs::read_to_string(folder.join(LIBRARY_FILE)).ok())
        .and_then(|text| crabsim_model::load_library(&text).ok())
        .unwrap_or_else(|| crabsim_model::Library { name: name.to_string(), ..crabsim_model::Library::default() });
    library.version = version;
    library.moves.clear();
    if !library.code.iter().any(|code| code == name) {
        library.code.push(name.to_string());
    }
    let built = freeze(catalogue, library, Some(&source), None)?;
    Ok(Published { library: name.to_string(), version, built, from_draft: false })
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
    library.version = version;
    library.moves.clear();
    let sources = folder.join(name);
    let wasm = folder.join(format!("{name}.wasm"));
    let built = freeze(catalogue, library, sources.join("Cargo.toml").is_file().then_some(sources.as_path()), wasm.is_file().then_some(wasm.as_path()))?;
    // The model moves to the new version; refused, the version goes again.
    let mut changed = model.clone();
    let moved = match changed.upgrade(name, version, &[], &places) {
        Ok(()) => crabsim_model::load_with_libraries(&changed.save(), &places).map(|_| ()).map_err(|problems| OperationError::invalid_model(&format!("`{path}` on `{name}` version {version}"), &problems)),
        Err(crabsim_model::LibraryRefused::Problem(why)) => Err(OperationError::invalid_input(why)),
        Err(crabsim_model::LibraryRefused::Meetings(meetings)) => {
            let said: Vec<String> = meetings.iter().map(crabsim_model::VersionsMeeting::message).collect();
            Err(OperationError::invalid_input(format!("versions of a library would meet: {}", said.join("; "))))
        }
    };
    if let Err(mut error) = moved {
        let _ = std::fs::remove_dir_all(LibraryPlaces::version_folder(&catalogue.folder().root().join(LIBRARIES_FOLDER), name, version));
        let _ = std::fs::remove_dir_all(LibraryPlaces::version_folder(&installed_root(catalogue.home()), name, version));
        error.message = format!("publishing `{relative}` as `{name}` version {version}: {}. The request stays waiting", error.message);
        return Err(error);
    }
    *model = changed;
    std::fs::remove_dir_all(&folder).map_err(|error| OperationError::run_error(format!("the published draft `{relative}` can't be removed: {error}")))?;
    Ok(Published { library: name.to_string(), version, built, from_draft: true })
}

/// Freezes `library` as its version: its `library.json`, its code module's `sources` and built
/// `wasm`, building the module from the sources when no `.wasm` is given or it is older than them
/// and Rust is installed, into the models folder's `libraries/<name>/v<N>/` and crabsim's home.
/// Returns whether its module is built. Refused, leaving nothing behind, if the version is there
/// already or its code doesn't build.
fn freeze(catalogue: &Catalogue, mut library: crabsim_model::Library, sources: Option<&Path>, wasm: Option<&Path>) -> Result<bool, OperationError> {
    let (name, version) = (library.name.clone(), library.version);
    let places = places(catalogue);
    if known_versions(&places, &name).contains(&version) {
        return Err(OperationError::new(
            crate::error::ErrorKind::Conflict,
            format!("library `{name}` has a version {version} already, published since the request was made: decline it, and the agent proposes the next"),
        ));
    }
    library.crabsim = Some(env!("CARGO_PKG_VERSION").to_string());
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
            if let (Some(wasm), false) = (wasm, stale) {
                std::fs::copy(wasm, partial.join(format!("{name}.wasm"))).map_err(failed)?;
            } else if let Some(toolchain) = crate::rust::Toolchain::installed(catalogue.home()) {
                let key = format!("{LIBRARIES_FOLDER}/{name}/v{version}/{name}.wasm");
                crate::code_files::build_library(&toolchain, &crate_folder, &partial.join(format!("{name}.wasm")), key, &name, version)?;
            } else {
                built = false;
            }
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
    let Some(found) = places.find(name, version) else {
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
    const DESCRIPTION: &'static str = "Gives a library the model at `path` uses (ADR 0040), or `crabsim` for the built-in classes: its version, what it builds on, its folders, its classes and MU classes by path with their parents, and its code modules. With `class`, that class's attributes. A library's classes are read-only in a model: derive a class from one to give its own values. A model uses a library, or another version, only by a request with `use_library` the user accepts.";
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
            needed_by: linked.needed_by.clone(),
            libraries: library.libraries.iter().map(|(library, version)| LibraryVersion { library: library.clone(), version: *version }).collect(),
            folders: library.all_folders().iter().map(|folder| format!("{}{}{folder}", linked.name_in_model, crabsim_model::PATH_SEPARATOR)).collect(),
            classes,
            code: library.code.clone(),
            class,
        })
    }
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
    let classes: Vec<LibraryClass> = crabsim_model::BUILT_IN_CLASSES.iter().map(|name| LibraryClass { name: name.to_string(), parent: String::new() }).collect();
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
        needed_by: None,
        libraries: Vec::new(),
        folders: Vec::new(),
        classes,
        code: Vec::new(),
        class: None,
    })
}
