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
    vec![entry::<GetLibrary>(), entry::<UseLibrary>()]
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

/// Reads a model file's text with the libraries it uses linked in, or every problem.
pub(crate) fn load(catalogue: &Catalogue, text: &str) -> Result<Model, Vec<Problem>> {
    crabsim_model::load_with_libraries(text, &places(catalogue))
}

/// As `load`, keeping on past problems.
pub(crate) fn load_what_can_be_read(catalogue: &Catalogue, text: &str) -> (Model, Vec<Problem>) {
    crabsim_model::load_with_libraries_what_can_be_read(text, &places(catalogue))
}

/// The places a stored run's model finds its libraries in: the copies in the models folder whose
/// results store `connection` is, which are kept while a stored run names them.
pub(crate) fn places_of_store(connection: &rusqlite::Connection) -> LibraryPlaces {
    let models = connection.path().map(Path::new).and_then(Path::parent).and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
    LibraryPlaces::new(models)
}

/// Reads a stored run's model text with its libraries, from the store's models folder.
pub(crate) fn load_ran(connection: &rusqlite::Connection, text: &str) -> Result<Model, Vec<Problem>> {
    crabsim_model::load_with_libraries(text, &places_of_store(connection))
}

/// What a refusal to use a version adds when a request asked for it.
pub(crate) const STAYS_WAITING: &str = ". The request stays waiting";

/// Makes `model` use a library version, as a request accepted or the user asks: copied into the models folder with
/// what it builds on, then added to the model's `libraries`, or upgraded to from the version in
/// use, its recorded moves rewriting the model. Refused, the model as it was, if the result has
/// problems, the refusal ending with `after`.
pub(crate) fn start_using(catalogue: &Catalogue, model: &mut Model, using: &crabsim_model::UseLibrary, after: &str) -> Result<(), OperationError> {
    copy_into_folder(catalogue, &using.library, using.version)?;
    let places = places(catalogue);
    let mut changed = model.clone();
    let upgrading = changed.library_version(&using.library).is_some();
    let done = if upgrading {
        changed.upgrade(&using.library, using.version, &[], &places)
    } else {
        changed.use_library(&using.library, using.version, &[], &places)
    };
    let what = format!("using library `{}` version {}", using.library, using.version);
    match done {
        Ok(()) => {}
        Err(crabsim_model::LibraryRefused::Problem(why)) => return Err(OperationError::invalid_input(format!("{what}: {why}{after}"))),
        Err(crabsim_model::LibraryRefused::Meetings(meetings)) => {
            let said: Vec<String> = meetings.iter().map(crabsim_model::VersionsMeeting::message).collect();
            // Only an upgrade rewrites what the versions moved, so writing the choice leaves it.
            let moved = if upgrading { ", and rename by hand the classes the new version moved, which only an upgrade does for you" } else { "" };
            return Err(OperationError::invalid_input(format!(
                "{what}, versions of a library would meet: {}. crabsim can't ask which to use yet: write the version and the choice in the model file{moved}{after}",
                said.join("; ")
            )));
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
        let (model, _) = load_what_can_be_read(catalogue, &text);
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
        let (model, _) = load_what_can_be_read(catalogue, &text);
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
            installed: if catalogue.source().is_user() { installed_versions(&places(catalogue), &library.name) } else { Vec::new() },
            needed_by: linked.needed_by.clone(),
            libraries: library.libraries.iter().map(|(library, version)| LibraryVersion { library: library.clone(), version: *version }).collect(),
            folders: library.all_folders().iter().map(|folder| format!("{}{}{folder}", linked.name_in_model, crabsim_model::PATH_SEPARATOR)).collect(),
            classes,
            code: library.code.clone(),
            class,
        })
    }
}

// --- use_library ---

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseLibraryInput {
    /// The model file, in the models folder, such as `line.json`.
    pub path: String,
    /// The library's name.
    pub library: String,
    /// The version to use: later than the one the model uses, if it uses one.
    pub version: u32,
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
}

/// The user's own way to what an agent asks for with a request's `use_library`.
pub struct UseLibrary;

impl Operation for UseLibrary {
    const NAME: &'static str = "use_library";
    const DESCRIPTION: &'static str = "For the user: makes the model use an installed library version (ADR 0040), or upgrades it to a later one, the moves and renames the versions recorded rewriting what the model names. The version, and those it builds on, are copied into the models folder's `libraries/`. One step of the history. Refused, the model unchanged, where versions of a library would meet. An agent asks for it with a request's `use_library`.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    const USER_ONLY: bool = true;
    type Input = UseLibraryInput;
    type Output = UseLibraryOutput;

    fn run(catalogue: &Catalogue, input: UseLibraryInput) -> Result<UseLibraryOutput, OperationError> {
        let mut editing = crate::editing::before_change(catalogue, &input.path, None)?;
        let (file, text) = crate::model_files::read_file(catalogue, &input.path)?;
        let mut model = load(catalogue, &text).map_err(|problems| OperationError::invalid_model(&format!("`{}`", input.path), &problems))?;
        let before = model.library_version(&input.library);
        start_using(catalogue, &mut model, &crabsim_model::UseLibrary { library: input.library.clone(), version: input.version }, "")?;
        let edited = model.save();
        std::fs::write(&file, &edited).map_err(|error| OperationError::run_error(format!("`{}` can't be written: {error}", input.path)))?;
        editing.record(&edited);
        let wording = match before {
            Some(before) => format!("upgrade the library {} from version {before} to {}", input.library, input.version),
            None => format!("use the library {} version {}", input.library, input.version),
        };
        let change = crate::history::Change { before: crate::history::Before::Text(&text), after: &edited, kind: crate::history::Kind::Change, wording };
        crate::history::keep(catalogue, &editing, &input.path, change);
        Ok(UseLibraryOutput { path: input.path, file_hash: crate::edit::hash(&edited), library: input.library, version: input.version, before })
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
        installed: Vec::new(),
        needed_by: None,
        libraries: Vec::new(),
        folders: Vec::new(),
        classes,
        code: Vec::new(),
        class: None,
    })
}
