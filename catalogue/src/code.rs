//! User code in the catalogue (spec issue 156, PR 3a): the code modules in the models folder's
//! `code/`, with their functions and the sources beside them (`get_code`), and how a run's code
//! performed apart from the engine (`get_performance`).

use crate::error::OperationError;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::crabsim_code::Library;
use crabsim_model::CODE_FOLDER;
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetCode>(), entry::<GetPerformance>()]
}

/// The most source files listed for a module.
const SOURCE_FILES_LISTED: usize = 200;

/// The most bytes of a source file given at once.
const SOURCE_BYTES: usize = 64 * 1024;

// --- get_code ---

pub struct GetCode;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetCodeInput {
    /// A model file: its own code in `code/models/<model>/` too, listed first, which only the
    /// user and the agent holding the model's claim read.
    pub path: Option<String>,
    /// A module, by its name in `code/` without `.wasm`. Left out, every module.
    pub module: Option<String>,
    /// A source file of `module`, by its path inside `code/<module>/`, such as `src/lib.rs`: its
    /// text, rather than the module.
    pub file: Option<String>,
    /// With `file`, the first line to give, from 1.
    pub from_line: Option<usize>,
    /// A library's, with `path`: one the model uses.
    pub version: Option<u32>,
}

/// A hook function a module declares.
#[derive(Serialize, JsonSchema)]
pub struct CodeFunction {
    /// `<module>.<function>`, as a hook names it.
    pub function: String,
    /// Its parameters, each `name: type` as declared: `with` gives them, but for a `Change<T>`,
    /// which an observer's call gives.
    pub parameters: Vec<String>,
    /// For a function an observer's row can call: the `Change<T>` it takes, such as
    /// `Change<Bool>`, which fits rows on attributes of that type (`failed` and the other states
    /// for `Change<Bool>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observes: Option<String>,
    /// What it gives back (ADR 0044): `Answer`, which a distribution needs, `Time`, which a process
    /// time needs, or `unknown` for a module built before functions said so, which build_code
    /// builds again. Left out for one that gives nothing, as every other hook needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gives: Option<String>,
}

/// A code module in the models folder.
#[derive(Serialize, JsonSchema)]
pub struct CodeModule {
    pub module: String,
    /// The model's own, in `code/models/<model>/`, rather than shared by every model in `code/`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// A library's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    /// The model's draft of that library, started from `version`: the code operations change it
    /// with `library`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// The SHA-256 of its `.wasm`, as runs record it, unless it can't be loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    pub functions: Vec<CodeFunction>,
    /// Why crabsim can't run it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The files in `code/<module>/`, its sources if the user put them there, `target` left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// More source files than were listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more_sources: bool,
}

/// A source file's text.
#[derive(Serialize, JsonSchema)]
pub struct SourceText {
    pub module: String,
    pub file: String,
    /// The first line given, from 1.
    pub from_line: usize,
    pub text: String,
    /// Lines after these, which `from_line` gives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_line: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetCodeOutput {
    /// The modules, or the one asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<CodeModule>,
    /// With `file`, its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceText>,
}

impl Operation for GetCode {
    const NAME: &'static str = "get_code";
    const DESCRIPTION: &'static str = "Gives the user code in `code/`: each WebAssembly module with its SHA-256, its hook functions with their parameters and what each gives back (`gives`), why crabsim can't run it if so, and its source files. With `module` and `file`, a source file's text, 64 KB at a time from `from_line`. With `path`, a model file, its own code first (`own`), read only by the user and the agent holding its claim, and the code of the libraries it uses last, with their `version`. Writing it: model_file_format topic `code`.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetCodeInput;
    type Output = GetCodeOutput;

    fn run(catalogue: &Catalogue, input: GetCodeInput) -> Result<GetCodeOutput, OperationError> {
        let folder = catalogue.folder().root().join(CODE_FOLDER);
        if let Some(module) = &input.module {
            plain_name(module)?;
        }
        // The model's own code, which only its claim's holder and the user read.
        let mut not_yours: Option<OperationError> = None;
        let own = match &input.path {
            Some(path) => match crate::code_files::may_read(catalogue, path) {
                Ok(()) => {
                    let relative = crabsim_model::model_code_folder(path);
                    Some((catalogue.folder().subfolder(&relative)?, relative))
                }
                Err(error) => {
                    not_yours = Some(error);
                    None
                }
            },
            None => None,
        };
        let own_names = own.as_ref().map_or_else(Vec::new, |(own, _)| module_names(own, false));
        // The libraries the model uses that hold code, and only those (ADR 0040).
        let libraries = match &input.path {
            Some(path) => used_libraries(catalogue, path)?,
            None => Vec::new(),
        };
        // Without the claim, an agent reads only a library the model uses, which is everyone's,
        // and not the model's draft of one, which is the model's own (ADR 0040).
        if let Some(error) = not_yours
            && !input.module.as_ref().is_some_and(|module| libraries.iter().any(|library| library.name == *module && !library.draft))
        {
            return Err(error);
        }
        if let Some(file) = &input.file {
            let Some(module) = &input.module else {
                return Err(OperationError::invalid_input("give the `module` whose source `file` is"));
            };
            if let Some(library) = libraries.iter().find(|library| library.name == *module && input.version.is_none_or(|asked| asked == library.version)) {
                let (place, folder) = library.sources();
                let mut text = source_text(catalogue, &place, &folder, file, input.from_line.unwrap_or(1))?;
                text.module = module.clone();
                return Ok(GetCodeOutput { modules: Vec::new(), source: Some(text) });
            }
            if let Some(version) = input.version {
                return Err(OperationError::not_found(format!("the model uses no library `{module}` version {version}: give the model's `path`, and get_code lists the libraries it uses")));
            }
            let place = match &own {
                Some((_, relative)) if own_names.contains(module) => relative.clone(),
                _ => CODE_FOLDER.to_string(),
            };
            return Ok(GetCodeOutput { modules: Vec::new(), source: Some(source_text(catalogue, &place, module, file, input.from_line.unwrap_or(1))?) });
        }
        let mut names: Vec<(String, bool)> = own_names.iter().map(|name| (name.clone(), true)).collect();
        names.extend(module_names(&folder, true).into_iter().filter(|name| !own_names.contains(name)).map(|name| (name, false)));
        let mut libraries = libraries;
        if let Some(module) = &input.module {
            names.retain(|(name, _)| name == module && input.version.is_none());
            libraries.retain(|library| library.name == *module && input.version.is_none_or(|asked| asked == library.version));
            if names.is_empty() && libraries.is_empty() {
                let all: Vec<String> = own_names.iter().cloned().chain(module_names(&folder, true)).collect();
                return Err(OperationError::not_found(format!(
                    "there is no module `{module}`{}, nor a library of that name the model uses: {}",
                    input.version.map(|version| format!(" version {version}")).unwrap_or_default(),
                    listed(&all)
                )));
            }
        }
        let mut modules: Vec<CodeModule> = names
            .iter()
            .map(|(name, mine)| {
                let at = if *mine { own.as_ref().map_or(&folder, |(own, _)| own) } else { &folder };
                CodeModule { own: *mine, ..describe_module(at, name) }
            })
            .collect();
        let root = catalogue.folder().root();
        modules.extend(libraries.iter().map(|library| describe_library(root, library)));
        Ok(GetCodeOutput { modules, source: None })
    }
}

/// A library version a model uses that holds code, and where it is.
struct UsedLibrary {
    name: String,
    version: u32,
    /// Its version folder, relative to the models folder: `libraries/<name>/v<N>`, or phase 4's
    /// `code/lib/<name>`, which holds `v<N>.wasm` and the sources in `v<N>/`.
    place: String,
    phase_4: bool,
    /// The model's draft of the library, which only those who may read the model's own code read.
    draft: bool,
}

impl UsedLibrary {
    /// The folder its sources are in, as `source_text` takes it: a place and a folder in it.
    fn sources(&self) -> (String, String) {
        if self.phase_4 { (self.place.clone(), format!("v{}", self.version)) } else { (self.place.clone(), self.name.clone()) }
    }
}

/// The libraries holding code that the model at `path` uses, and those they build on.
fn used_libraries(catalogue: &Catalogue, path: &str) -> Result<Vec<UsedLibrary>, OperationError> {
    let (_, text) = crate::model_files::read_file(catalogue, path)?;
    let (model, _) = crate::libraries::load_what_can_be_read(catalogue, Some(path), &text);
    let root = catalogue.folder().root();
    Ok(model
        .linked
        .iter()
        .filter(|linked| !linked.library.code.is_empty())
        .filter_map(|linked| {
            let place = linked.folder.strip_prefix(root).ok()?;
            let place = place.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
            let phase_4 = !linked.folder.join(crabsim_model::LIBRARY_FILE).is_file();
            let draft = place.contains(&format!("/{}/", crate::libraries::DRAFTS_FOLDER));
            Some(UsedLibrary { name: linked.library.name.clone(), version: linked.library.version, place, phase_4, draft })
        })
        .collect())
}

/// Refuses a module name that isn't one plain name.
fn plain_name(name: &str) -> Result<(), OperationError> {
    if name.is_empty() || name.contains(['/', '\\', ':']) || name == "." || name == ".." {
        return Err(OperationError::invalid_input(format!("`{name}` isn't a module's name: give its file's name in `{CODE_FOLDER}/` without `.wasm`")));
    }
    Ok(())
}

fn listed(names: &[String]) -> String {
    if names.is_empty() { "it holds none".to_string() } else { format!("it holds {}", names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")) }
}

/// The modules in a code folder, by name, sorted: each `.wasm` file, and each folder of sources
/// without one. In the `shared` folder, `code/` itself, the models' own code and the libraries are
/// no modules.
fn module_names(folder: &Path, shared: bool) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = |path: &Path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string);
        if path.is_file() && path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("wasm")) {
            names.extend(name(&path));
        } else if path.is_dir() {
            let name = path.file_name().and_then(|name| name.to_str()).map(str::to_string);
            if shared && name.as_deref().is_some_and(|name| name == crabsim_model::MODELS_CODE || name == "lib") {
                continue;
            }
            names.extend(name);
        }
    }
    names.sort();
    names.dedup();
    names
}

/// A library's version, as a module named as the library.
fn describe_library(root: &Path, library: &UsedLibrary) -> CodeModule {
    let (place, folder) = library.sources();
    let mut described = describe_module(&root.join(&place), &folder);
    described.module = library.name.clone();
    described.version = Some(library.version);
    described.draft = library.draft;
    for function in &mut described.functions {
        if let Some((_, name)) = function.function.split_once('.') {
            function.function = format!("{}.{name}", library.name);
        }
    }
    if described.hash.is_none() && described.problem.is_some() {
        described.problem = Some(format!("not built yet: building the code of a model using it builds it ({place})"));
    }
    described
}

/// Whose code module it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModuleFrom {
    /// A version of a library, or the model's draft of one.
    Library,
    /// The model's own, in `code/models/<model>/`.
    Own,
    /// Every model's, in `code/`.
    Shared,
}

/// Where a code module of a model is.
pub(crate) struct ModulePlace {
    pub wasm: PathBuf,
    /// Its crate's folder, if its sources are there.
    pub sources: PathBuf,
    pub from: ModuleFrom,
}

/// Where the module `name` of the model file `path` in the models folder `root` is loaded from, as
/// `Model::load_code` finds it. A library's module is named as the model names the library,
/// `conveyors@3` for a kept version (ADR 0040).
pub(crate) fn module_place(root: &Path, path: &str, model: &crabsim_model::Model, name: &str) -> ModulePlace {
    let in_folder = |folder: PathBuf, from| ModulePlace { wasm: folder.join(format!("{name}.wasm")), sources: folder.join(name), from };
    if let Some(linked) = model.linked.iter().find(|linked| linked.name_in_model == name) {
        let phase_4 = !linked.folder.join(crabsim_model::LIBRARY_FILE).is_file();
        let sources = if phase_4 { linked.folder.join(format!("v{}", linked.library.version)) } else { linked.folder.join(&linked.library.name) };
        return ModulePlace { wasm: linked.wasm(), sources, from: ModuleFrom::Library };
    }
    if let Some(version) = model.library_version(name) {
        return ModulePlace { wasm: root.join(crabsim_model::library_wasm(name, version)), sources: root.join(crabsim_model::library_folder(name)).join(format!("v{version}")), from: ModuleFrom::Library };
    }
    let own = in_folder(root.join(crabsim_model::model_code_folder(path)), ModuleFrom::Own);
    if own.wasm.is_file() { own } else { in_folder(root.join(crabsim_model::CODE_FOLDER), ModuleFrom::Shared) }
}

/// The model's own module `name`, whose sources a run would build first, as they are newer than
/// what is built or nothing is: their folder.
pub(crate) fn own_unbuilt(root: &Path, path: &str, name: &str) -> Option<PathBuf> {
    let folder = root.join(crabsim_model::model_code_folder(path));
    let sources = folder.join(name);
    (sources.join("Cargo.toml").is_file() && crate::rust::stale(&sources, &folder.join(format!("{name}.wasm")))).then_some(sources)
}

/// A parameter as `get_code` and `build_code` give it, its type by its name (ADR 0044): `n: Int`,
/// and a change as the function declares it, `change: Change<Bool>`.
pub(crate) fn parameter_written(parameter: &crabsim_model::crabsim_code::Parameter) -> String {
    let ty = if parameter.change { crabsim_model::observe::change_type_written(&parameter.ty) } else { parameter.ty.to_string() };
    format!("{}: {ty}", parameter.name)
}

/// What a function gives back, as `get_code` and `build_code` say it: a type by its name, none for
/// one that gives nothing.
pub(crate) fn gives_written(gives: &crabsim_model::crabsim_code::Gives) -> Option<String> {
    use crabsim_model::crabsim_code::Gives;
    match gives {
        Gives::Nothing => None,
        Gives::Answer => Some("Answer".to_string()),
        Gives::Value(kind) => Some(kind.to_string()),
        Gives::Unknown => Some("unknown".to_string()),
    }
}

fn describe_module(folder: &Path, name: &str) -> CodeModule {
    let mut library = Library::new();
    let (hash, functions, problem) = match crabsim_model::load_module(&mut library, &folder.into(), name) {
        Ok(()) => {
            let module = library.module(name).expect("just loaded");
            let functions = module
                .functions()
                .iter()
                .map(|signature| CodeFunction {
                    function: format!("{name}.{}", signature.name),
                    parameters: signature.parameters.iter().map(parameter_written).collect(),
                    // A module built before observers gave old and new values can't be one's.
                    observes: signature.observes().filter(|_| module.addition() >= crabsim_model::crabsim_code::OBSERVERS_ADDITION).map(crabsim_model::observe::change_type_written),
                    gives: gives_written(&signature.gives),
                })
                .collect();
            (Some(module.hash().to_string()), functions, None)
        }
        Err(problem) => (None, Vec::new(), Some(problem)),
    };
    let mut sources = Vec::new();
    let mut more_sources = false;
    let root = folder.join(name);
    if root.is_dir() {
        let mut stack = vec![root.clone()];
        while let Some(at) = stack.pop() {
            let mut entries: Vec<_> = std::fs::read_dir(&at).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
            entries.sort();
            for path in entries {
                let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                if path.is_dir() {
                    if file_name != "target" && !file_name.starts_with('.') {
                        stack.push(path);
                    }
                } else if sources.len() < SOURCE_FILES_LISTED {
                    let relative = path.strip_prefix(&root).unwrap_or(&path);
                    sources.push(relative.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
                } else {
                    more_sources = true;
                }
            }
        }
        sources.sort();
    }
    CodeModule { module: name.to_string(), own: false, version: None, draft: false, hash, functions, problem, sources, more_sources }
}

/// A source file of `module`, from `from_line`, up to [`SOURCE_BYTES`].
fn source_text(catalogue: &Catalogue, place: &str, module: &str, file: &str, from_line: usize) -> Result<SourceText, OperationError> {
    if from_line == 0 {
        return Err(OperationError::invalid_input("`from_line` counts from 1"));
    }
    // Checked as every path is: inside the models folder after following links.
    let path = catalogue.folder().subfolder(&format!("{place}/{module}/{file}"))?;
    if !path.is_file() {
        return Err(OperationError::not_found(format!("there is no file `{file}` in `{place}/{module}/`: get_code with `module` lists its files")));
    }
    let text = std::fs::read(&path).map_err(|error| OperationError::run_error(format!("`{file}` can't be read: {error}")))?;
    let text = String::from_utf8_lossy(&text);
    let mut given = String::new();
    let mut next_line = None;
    for (number, line) in text.lines().enumerate().skip(from_line - 1) {
        if given.len() + line.len() + 1 > SOURCE_BYTES && !given.is_empty() {
            next_line = Some(number + 1);
            break;
        }
        given.push_str(line);
        given.push('\n');
    }
    Ok(SourceText { module: module.to_string(), file: file.to_string(), from_line, text: given, next_line })
}

// --- get_performance ---

pub struct GetPerformance;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetPerformanceInput {
    /// The run's id, such as `run-3`.
    pub run: String,
}

/// The engine's own part of a run, over its observations.
#[derive(Serialize, JsonSchema)]
pub struct EnginePerformance {
    pub events: u64,
    /// The wall time it took, its code's calls left out.
    pub wall_time_s: f64,
    /// Events per second of the run's whole wall time, code included.
    pub events_per_second: f64,
    /// Simulated seconds per wall second, code included.
    pub simulated_per_wall_second: f64,
}

/// A hook function at one object, over the run's observations.
#[derive(Serialize, JsonSchema)]
pub struct FunctionPerformance {
    /// `<module>.<function>`.
    pub function: String,
    /// The object whose hook it is, left out for the model's own hooks and timers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    pub calls: u64,
    /// WebAssembly instructions, the same on every machine; 0 for code run natively.
    pub fuel: u64,
    /// Wall time, the actions it made included.
    pub wall_time_s: f64,
    /// Microseconds a call.
    pub mean_call_us: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct GetPerformanceOutput {
    pub run: String,
    /// The observations measured: those that ended.
    pub observations: u32,
    pub engine: EnginePerformance,
    /// The code's share of the run's wall time, from 0 to 1.
    pub code_share: f64,
    /// The modules it ran, each with its SHA-256.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<ModuleHash>,
    /// By function and object, the slowest first, up to 50.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<FunctionPerformance>,
    /// How many more there are.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_functions: usize,
    /// Functions called back by their timers more than once per 200 of the model's other events,
    /// likely polling for a change, as run_results' findings give them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timers: Vec<crate::findings::Finding>,
}

#[derive(Serialize, JsonSchema)]
pub struct ModuleHash {
    pub module: String,
    pub hash: String,
}

/// The most functions `get_performance` lists.
const FUNCTIONS_LISTED: usize = 50;

impl Operation for GetPerformance {
    const NAME: &'static str = "get_performance";
    const DESCRIPTION: &'static str = "Tells how fast a stored run ran, apart from its results: the engine's events, wall time, events per second and simulated time per wall second, the share its user code took, the code modules it ran with their SHA-256, and each hook function at each object with its calls, fuel (WebAssembly instructions, the same on every machine) and wall time, slowest first and `timers` likely polling, as run_results' findings. The `performance` table in the results store holds the same per observation.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetPerformanceInput;
    type Output = GetPerformanceOutput;

    fn run(catalogue: &Catalogue, input: GetPerformanceInput) -> Result<GetPerformanceOutput, OperationError> {
        let number = crate::jobs::run_number(&input.run)?;
        let store = catalogue.swept_store()?;
        let connection = store.connection();
        let exists: Option<i64> = connection.query_row("SELECT number FROM runs WHERE number = ?1", [number], |row| row.get(0)).optional()?;
        if exists.is_none() {
            return Err(OperationError::not_found(format!("there is no run `{}` in the results store", input.run)));
        }
        let (observations, events, engine_wall, simulated): (u32, i64, f64, f64) = connection.query_row(
            "SELECT count(*), coalesce(sum(events), 0), coalesce(sum(wall_time_s), 0), coalesce(sum(simulated_s), 0) FROM performance WHERE run = ?1 AND part = 'engine'",
            [&input.run],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        let mut statement = connection.prepare(
            "SELECT function, object, sum(calls), sum(fuel), sum(wall_time_s) FROM performance WHERE run = ?1 AND part = 'code'
             GROUP BY function, object ORDER BY sum(wall_time_s) DESC, function, object",
        )?;
        let mut functions: Vec<FunctionPerformance> = statement
            .query_map(params![input.run], |row| {
                let calls: i64 = row.get(2)?;
                let wall: f64 = row.get(4)?;
                Ok(FunctionPerformance {
                    function: row.get(0)?,
                    object: row.get(1)?,
                    calls: calls as u64,
                    fuel: row.get::<_, i64>(3)? as u64,
                    wall_time_s: wall,
                    mean_call_us: if calls > 0 { wall / calls as f64 * 1e6 } else { 0.0 },
                })
            })?
            .collect::<Result<_, _>>()?;
        let code_wall: f64 = functions.iter().map(|function| function.wall_time_s).sum();
        let more_functions = functions.len().saturating_sub(FUNCTIONS_LISTED);
        functions.truncate(FUNCTIONS_LISTED);
        let modules = connection
            .prepare("SELECT module, hash FROM code_modules WHERE run = ?1 ORDER BY module")?
            .query_map([&input.run], |row| Ok(ModuleHash { module: row.get(0)?, hash: row.get(1)? }))?
            .collect::<Result<_, _>>()?;
        let timers = crate::findings::timers_of_runs(connection, std::slice::from_ref(&input.run))?;
        let wall = engine_wall + code_wall;
        let per = |amount: f64, time: f64| if time > 0.0 { amount / time } else { 0.0 };
        Ok(GetPerformanceOutput {
            run: input.run,
            observations,
            engine: EnginePerformance {
                events: events as u64,
                wall_time_s: engine_wall,
                events_per_second: per(events as f64, wall),
                simulated_per_wall_second: per(simulated, wall),
            },
            code_share: per(code_wall, wall),
            modules,
            functions,
            more_functions,
            timers,
        })
    }
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}
