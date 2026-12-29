//! Each model's own code (spec issue 156, PR 3b): its modules' Rust sources in
//! `code/models/<model>/<module>/`, written and edited by the agent holding the model's claim, or
//! by the user, with their history, undo and outside changes as a model file has them
//! (`write_code`, `edit_code`, `undo_code`, `adopt_code`). The modules' `Cargo.toml` is crabsim's
//! own: it writes one with a module's first file and nobody else changes it.

use crate::contents::{contents_of, Contents};
use crate::error::{ErrorKind, OperationError};
use crate::history::Kind;
use crate::saving::Files;
use crate::step::{DraftAgain, Opened};
use crate::{entry, rust, Catalogue, Effect, Entry, Operation};
use crabsim_model::{model_code_folder, TreeFolder};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<WriteCode>(), entry::<EditCode>(), entry::<UndoCode>(), entry::<AdoptCode>(), entry::<BuildCode>(), entry::<AllowRust>(), entry::<RemoveLibrary>()]
}

/// The most bytes a source file may hold.
pub const SOURCE_FILE_MOST: usize = 256 * 1024;

/// The longest module name.
const MODULE_NAME_MOST: usize = 64;

/// A new module's `src/lib.rs` when its first file is another one.
fn starting_lib(name: &str, model: &str) -> String {
    format!("//! `{name}`: hooks for `{model}` (crabsim user code, ADR 0029).\n\nuse crabsim_guest::*;\n")
}

/// Refuses a module name that isn't lowercase letters, digits and `_`, starting with a letter.
pub(crate) fn module_name(name: &str) -> Result<(), OperationError> {
    let mut chars = name.chars();
    let sound = chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && name.len() <= MODULE_NAME_MOST;
    if !sound {
        return Err(OperationError::invalid_input(format!(
            "`{name}` isn't a module's name: lowercase letters, digits and `_`, starting with a letter, such as `routing`, at most {MODULE_NAME_MOST} characters"
        )));
    }
    Ok(())
}

/// Refuses a source file that isn't a `.rs` file under `src/`, given with `/` between its parts.
fn source_file(file: &str) -> Result<(), OperationError> {
    let parts: Vec<&str> = file.split('/').collect();
    let sound = parts.len() >= 2
        && parts[0] == "src"
        && parts.iter().all(|part| !part.is_empty() && *part != "." && *part != ".." && !part.contains(['\\', ':']))
        && file.ends_with(".rs");
    if !sound {
        let owned = if file.eq_ignore_ascii_case("Cargo.toml") || file.eq_ignore_ascii_case("Cargo.lock") { " crabsim writes and keeps `Cargo.toml` and `Cargo.lock` itself." } else { "" };
        return Err(OperationError::invalid_input(format!("`{file}` isn't a source file of a module: give a `.rs` file under `src/`, such as `src/lib.rs` or `src/sorting.rs`.{owned}")));
    }
    Ok(())
}

/// One source file of one model's module, or of the module of the model's draft of a library,
/// where it is and how the edit state and history know it.
pub(crate) struct CodeFile {
    /// The model file's path, as its claim names it.
    pub model: String,
    pub module: String,
    pub file: String,
    /// The library whose draft it is in, for a draft's module (ADR 0040).
    pub draft: Option<String>,
    /// The folder holding the module's crate, relative to the models folder: the model's own code
    /// folder, or its draft's folder.
    pub folder: String,
    /// Relative to the models folder, `/` between its parts: the key it is recorded and kept by.
    pub key: String,
}

impl CodeFile {
    /// `module`'s `file` in the model's own code, or with `library` in the model's draft of that
    /// library, whose one module is named like it.
    pub(crate) fn new(catalogue: &Catalogue, model: &str, module: &str, file: &str, draft: Option<&str>) -> Result<CodeFile, OperationError> {
        catalogue.folder().model_file(model)?;
        module_name(module)?;
        source_file(file)?;
        let folder = match draft {
            Some(library) if library != module => {
                return Err(OperationError::invalid_input(format!("a library's code module is named like the library: give `module` `{library}` for the draft of `{library}`")));
            }
            Some(library) => crate::libraries::draft_folder(model, library),
            None => model_code_folder(model),
        };
        let key = format!("{folder}/{module}/{file}");
        catalogue.folder().key(&key)?;
        Ok(CodeFile { model: model.to_string(), module: module.to_string(), file: file.to_string(), draft: draft.map(str::to_owned), folder, key })
    }

    /// The module's own folder, its crate.
    fn crate_folder(&self, catalogue: &Catalogue) -> Result<TreeFolder, OperationError> {
        Ok(catalogue.folder().tree().folder(&catalogue.folder().key(&format!("{}/{}", self.folder, self.module))?))
    }

    /// Whether the caller may change it: the model's claim decides, and for a draft's the grant
    /// too (ADR 0040), the draft being made from the version the model uses if it has none, as part
    /// of a step saving `files`. That draft, if it was made again after one that went.
    pub(crate) fn may_change(&self, catalogue: &Catalogue, editing: &mut crate::editing::Editing, files: &mut Files<'_>) -> Result<Option<DraftAgain>, OperationError> {
        let model_key = crate::editing::key_of(catalogue, &self.model)?;
        match &self.draft {
            Some(library) => {
                editing.may_change_draft(&model_key, library)?;
                let (relative, made) = crate::libraries::make_draft(catalogue, editing, files, &self.model, library)?;
                if made && crate::library_drafts::follows_one_gone(catalogue, &relative) {
                    let file = crate::library_drafts::kept_texts(catalogue, &relative)?.into_iter().next();
                    return Ok(file.map(|file| DraftAgain { model: self.model.clone(), library: library.clone(), file }));
                }
                Ok(None)
            }
            None => editing.may_change(&model_key).map(|()| None),
        }
    }
}

/// Whether the caller may read the model's own code: the user, or the agent holding the model's
/// claim (spec issue 156: other agents neither read nor write it).
pub(crate) fn may_read(catalogue: &Catalogue, model: &str) -> Result<(), OperationError> {
    if catalogue.source().is_user() {
        return Ok(());
    }
    let editing = catalogue.editing()?;
    may_read_with(catalogue, &editing, model)
}

/// As `may_read`, under an edit state already held.
pub(crate) fn may_read_with(catalogue: &Catalogue, editing: &crate::editing::Editing, model: &str) -> Result<(), OperationError> {
    if catalogue.source().is_user() {
        return Ok(());
    }
    let key = crate::editing::key_of(catalogue, model)?;
    if editing.holds(&key) {
        return Ok(());
    }
    Err(OperationError::new(
        ErrorKind::NotEditor,
        format!("`{}/` is `{model}`'s own code, which only the agent holding its claim reads and changes: claim `{model}` with claim_model first", model_code_folder(model)),
    ))
}

/// Saves `text` as the code file, kept in its history as `wording` when it was there before, and
/// writes the module's `Cargo.toml` (and a `src/lib.rs` to start from) when it is new, all of it or
/// none.
fn save(catalogue: &Catalogue, code: CodeFile, mut opened: Opened<'_>, text: &str, wording: String, kind: Kind) -> Result<CodeWritten, OperationError> {
    if text.len() > SOURCE_FILE_MOST {
        return Err(OperationError::invalid_input(format!("a source file holds at most {} KB: split it into modules of the crate", SOURCE_FILE_MOST / 1024)));
    }
    let folder = code.crate_folder(catalogue)?;
    let new_module = !folder.has_file("Cargo.toml");
    let files = &mut opened.files;
    let mut started = None;
    if new_module {
        let crate_key = format!("{}/{}", code.folder, code.module);
        if !folder.has_folder("") {
            files.made_folder(&crate_key)?;
        }
        files.write(&format!("{crate_key}/Cargo.toml"), &rust::starting_manifest(&code.module))?;
        if code.file != "src/lib.rs" && !folder.has_file("src/lib.rs") {
            let (key, start) = (format!("{crate_key}/src/lib.rs"), starting_lib(&code.module, &code.model));
            files.write(&key, &start)?;
            started = Some((key, start));
        }
    }
    // A draft's library lists its code module (ADR 0040), a step of the model's history as every
    // change to the draft's `library.json` is, or the steps before it couldn't be undone. Undone,
    // it leaves the sources there, so the next write lists the module again.
    let listed = match &code.draft {
        Some(library) => crate::libraries::note_module(catalogue, files, &code.folder, &code.module)?.map(|texts| (library, texts)),
        None => None,
    };
    let mut cant_be_undone = opened.save(text, (kind, wording), &[])?;
    if let Some((key, start)) = started {
        opened.editing.record_at(key, &start);
    }
    if let Some((library, (before, after))) = listed {
        let key = format!("{}/{}", code.folder, crabsim_model::LIBRARY_FILE);
        let kept = crate::library_drafts::keep_library_file(catalogue, &opened.editing, &code.model, key, (&before, &after), format!("add the code module of library {library}"));
        cant_be_undone = cant_be_undone.or(kept);
    }
    Ok(CodeWritten { file: code.key, file_hash: crate::edit::hash(text), new_module, cant_be_undone })
}

// --- write_code ---

pub struct WriteCode;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteCodeInput {
    /// The model file whose code it is, such as `line.json`.
    pub path: String,
    /// Lowercase with `_`, such as `routing`.
    pub module: String,
    /// The source file in the module, such as `src/lib.rs`.
    pub file: String,
    /// A library the model uses: its draft's module, named like it.
    pub library: Option<String>,
    /// The file's whole text.
    pub text: String,
    /// The file's hash as you read it.
    pub expected_hash: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CodeWritten {
    /// Where it is, relative to the models folder.
    pub file: String,
    /// Its hash now, for `expected_hash`.
    pub file_hash: String,
    /// The module was new.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_module: bool,
    /// Why undo can't take this back, if the change history couldn't be written: it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_be_undone: Option<String>,
}

impl Operation for WriteCode {
    const NAME: &'static str = "write_code";
    const DESCRIPTION: &'static str = "Writes a whole Rust source file of a model's own code: module `module` in `code/models/<model>/`, file `file` under `src/`. Needs the model's claim, which keeps other agents out of its code. A module's first file makes it, crabsim keeping its Cargo.toml (crabsim-guest alone). Hooks name its functions `<module>.<function>`; model_file_format's `code` topic shows how. With `library`, the file is in the model's draft of that library, which an agent edits once the user grants it (add_request's `grant`).";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = WriteCodeInput;
    type Output = CodeWritten;

    fn run(catalogue: &Catalogue, input: WriteCodeInput) -> Result<CodeWritten, OperationError> {
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file, input.library.as_deref())?;
        let opened = crate::step::open_code(catalogue, &code, false, input.expected_hash.as_deref())?;
        save(catalogue, code, opened, &input.text, format!("write {}", input.file), Kind::Written)
    }
}

// --- edit_code ---

pub struct EditCode;

/// One replacement in a source file.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    /// Text the file holds exactly once.
    pub old: String,
    /// What takes its place.
    pub new: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditCodeInput {
    pub path: String,
    pub module: String,
    pub file: String,
    /// A library the model uses: its draft's module, named like it.
    pub library: Option<String>,
    /// Applied in order, all or none.
    pub edits: Vec<Replacement>,
    pub expected_hash: Option<String>,
}

impl Operation for EditCode {
    const NAME: &'static str = "edit_code";
    const DESCRIPTION: &'static str = "Changes part of a source file of a model's own code or library draft: each edit replaces `old`, which the file must hold exactly once, by `new`, in order, all or none. Needs the model's claim.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = EditCodeInput;
    type Output = CodeWritten;

    fn run(catalogue: &Catalogue, input: EditCodeInput) -> Result<CodeWritten, OperationError> {
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file, input.library.as_deref())?;
        if input.edits.is_empty() {
            return Err(OperationError::invalid_input("give at least one edit"));
        }
        let opened = crate::step::open_code(catalogue, &code, false, input.expected_hash.as_deref())?;
        let Some(before) = opened.before() else {
            return Err(OperationError::not_found(format!("there is no `{}`: write it with write_code", code.key)));
        };
        let mut text = before.to_string();
        for (place, edit) in input.edits.iter().enumerate() {
            match text.matches(edit.old.as_str()).count() {
                1 => text = text.replacen(edit.old.as_str(), &edit.new, 1),
                0 => return Err(OperationError::invalid_input(format!("edit {}: `old` isn't in `{}` as it is after the edits before it", place + 1, input.file))),
                n => return Err(OperationError::invalid_input(format!("edit {}: `old` is in `{}` {n} times: give more of the text around it", place + 1, input.file))),
            }
        }
        let count = input.edits.len();
        let wording = format!("edit {} ({count} {})", input.file, if count == 1 { "change" } else { "changes" });
        save(catalogue, code, opened, &text, wording, Kind::Change)
    }
}

// --- undo_code ---

pub struct UndoCode;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoCodeInput {
    pub path: String,
    pub module: String,
    pub file: String,
    /// A library the model uses: its draft's module, named like it.
    pub library: Option<String>,
    /// How many changes, 1 by default.
    pub steps: Option<u32>,
    /// Bring back what was undone instead.
    #[serde(default)]
    pub redo: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct CodeStepped {
    pub file: String,
    pub file_hash: String,
    /// The changes taken back or brought back, newest first for an undo.
    pub stepped: Vec<crate::history::EntryView>,
    /// Why it stopped short of `steps`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

impl Operation for UndoCode {
    const NAME: &'static str = "undo_code";
    const DESCRIPTION: &'static str = "Undoes your latest changes to a source file of a model's own code or library draft, or with `redo` brings them back. Needs the model's claim.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = UndoCodeInput;
    type Output = CodeStepped;

    fn run(catalogue: &Catalogue, input: UndoCodeInput) -> Result<CodeStepped, OperationError> {
        let steps = input.steps.unwrap_or(1);
        if steps == 0 {
            return Err(OperationError::invalid_input("`steps` is how many steps to take, 1 or more"));
        }
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file, input.library.as_deref())?;
        let mut opened = crate::step::open_code(catalogue, &code, false, None)?;
        if opened.before().is_none() {
            return Err(OperationError::not_found(format!("there is no `{}`", code.key)));
        }
        let way = if input.redo { crate::history::Way::Redo } else { crate::history::Way::Undo };
        let stepped = opened.step(way, steps as usize)?;
        let (_, agent) = opened.editing.author();
        Ok(CodeStepped { file: code.key, file_hash: crate::edit::hash(&stepped.text), stepped: stepped.entries.iter().map(|row| row.stepped_view(agent.as_deref())).collect(), stopped: stepped.stopped })
    }
}

// --- adopt_code ---

pub struct AdoptCode;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdoptCodeInput {
    pub path: String,
    pub module: String,
    pub file: String,
    /// A library the model uses: its draft's module, named like it.
    pub library: Option<String>,
}

impl Operation for AdoptCode {
    const NAME: &'static str = "adopt_code";
    const DESCRIPTION: &'static str = "Accepts a source file of a model's own code or library draft as changed outside crabsim, so crabsim changes it again; undo_code takes it back. Needs the model's claim.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = AdoptCodeInput;
    type Output = CodeWritten;

    fn run(catalogue: &Catalogue, input: AdoptCodeInput) -> Result<CodeWritten, OperationError> {
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file, input.library.as_deref())?;
        let mut opened = crate::step::open_code(catalogue, &code, true, None)?;
        let Some(file_hash) = opened.before().map(crate::edit::hash) else {
            return Err(OperationError::not_found(format!("there is no `{}`", code.key)));
        };
        let cant_be_undone = opened.adopt("adopted from outside crabsim")?;
        Ok(CodeWritten { file: code.key, file_hash, new_module: false, cant_be_undone })
    }
}

/// Copies the model `from`'s own code folder to the model `to`'s, recording its source files as
/// crabsim's own there, for copy_model, as part of a step saving `files`. Nothing when it has none.
pub(crate) fn copy_folder(catalogue: &Catalogue, editing: &mut crate::editing::Editing, files: &mut Files<'_>, from: &str, to: &str) -> Result<(), OperationError> {
    let tree = catalogue.folder().tree();
    let source = tree.folder(&catalogue.folder().key(&model_code_folder(from))?);
    if !source.has_folder("") {
        return Ok(());
    }
    let target = catalogue.folder().key(&model_code_folder(to))?;
    files.make_folder(&target, || contents_of(&source))?;
    crate::libraries::record_sources(editing, &tree.folder(&target), &target);
    Ok(())
}

// --- build_code ---

/// The modules in a model's own code folder: each folder there with a `Cargo.toml`, by name.
fn own_modules(catalogue: &Catalogue, model: &str) -> Result<(TreeFolder, Vec<String>), OperationError> {
    let folder = catalogue.folder().tree().folder(&catalogue.folder().key(&model_code_folder(model))?);
    let modules = folder.folders().into_iter().filter(|name| folder.has_file(&format!("{name}/Cargo.toml")) && module_name(name).is_ok()).collect();
    Ok((folder, modules))
}

/// The installed Rust, or installs it when the user allowed it, waiting up to `INSTALL_WAIT`.
fn toolchain(catalogue: &Catalogue, cancelled: &dyn Fn() -> bool) -> Result<rust::Toolchain, OperationError> {
    let home = catalogue.home();
    if let Some(toolchain) = rust::Toolchain::installed(home) {
        return Ok(toolchain);
    }
    let crabsim = catalogue.folder().crabsim_folder();
    if !rust::allowed(home, &crabsim) {
        return Err(rust::not_allowed(&crabsim, &catalogue.client_name()));
    }
    let pins = rust::host()
        .and_then(rust::pins_for)
        .ok_or_else(|| OperationError::run_error(format!("Rust {} has no compiler crabsim installs for this computer ({} {})", rust::RUST_VERSION, std::env::consts::ARCH, std::env::consts::OS)))?;
    let install = rust::start_install(home, pins, catalogue.fetcher());
    match install.wait(std::time::Instant::now() + rust::INSTALL_WAIT, cancelled) {
        rust::InstallPhase::Done => rust::Toolchain::installed(home).ok_or_else(|| rust::install_failed("it ended without its mark")),
        rust::InstallPhase::Failed(error) => Err(rust::install_failed(&error)),
        rust::InstallPhase::Running(_) if cancelled() => Err(OperationError::new(ErrorKind::Cancelled, "the call was given up on while Rust installs; the install goes on".to_string())),
        rust::InstallPhase::Running(step) => Err(rust::still_installing(&step)),
    }
}

/// What building one module gave.
#[derive(Serialize, JsonSchema)]
pub struct BuiltModule {
    pub module: String,
    pub built: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wasm: Option<String>,
    /// As hooks name them, with their parameters and what they give back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<rust::BuildProblem>,
}

/// Builds `module` of `model`'s own code with `toolchain`, writing its `.wasm` beside its folder
/// when it builds and loads.
fn build_module(catalogue: &Catalogue, toolchain: &rust::Toolchain, model: &str, module: &str) -> Result<BuiltModule, OperationError> {
    let (folder, _) = own_modules(catalogue, model)?;
    if !folder.has_file(&format!("{module}/Cargo.toml")) {
        return Err(OperationError::new(ErrorKind::NotFound, format!("`{model}` has no module `{module}`: write its first file with write_code")));
    }
    build_crate(catalogue, toolchain, &folder.folder(module), module, (&folder, &format!("{module}.wasm")))
}

/// Builds the module of `model`'s draft of `library` with `toolchain`, writing `<library>.wasm`
/// in the draft's folder, as a version holds it, when it builds and loads (ADR 0040).
fn build_draft(catalogue: &Catalogue, toolchain: &rust::Toolchain, model: &str, library: &str) -> Result<BuiltModule, OperationError> {
    let folder = catalogue.folder().tree().folder(&catalogue.folder().key(&crate::libraries::draft_folder(model, library))?);
    if !folder.has_file(&format!("{library}/Cargo.toml")) {
        return Err(OperationError::new(ErrorKind::NotFound, format!("`{model}`'s draft of `{library}` has no code module: write its first file with write_code and `library`")));
    }
    build_crate(catalogue, toolchain, &folder.folder(library), library, (&folder, &format!("{library}.wasm")))
}

/// Builds the crate in `sources` as module `name`, writing it as the file `wasm` in `folder` when it
/// builds and loads.
fn build_crate(catalogue: &Catalogue, toolchain: &rust::Toolchain, sources: &TreeFolder, name: &str, (folder, wasm): (&TreeFolder, &str)) -> Result<BuiltModule, OperationError> {
    let place = folder.place_of(wasm);
    let key = catalogue.folder().key_at(&place).unwrap_or_else(|| place.display().to_string().replace('\\', "/"));
    // A program can only build files on the disk.
    let crate_folder = catalogue.folder().crate_on_disk(sources).map_err(|error| OperationError::run_error(format!("{} can't be read to build it: {error}", sources.place().display())))?;
    let (mut built, wasm_built) = build_on_disk(toolchain, &crate_folder, name)?;
    if let Some(bytes) = wasm_built {
        crate::libraries::write_in(catalogue, folder, wasm, &bytes).map_err(|error| OperationError::run_error(format!("`{key}` can't be written: {error}")))?;
        built.wasm = Some(key);
    }
    Ok(built)
}

/// Builds the crate in `crate_folder` on the disk as module `module`: what that gave, and its
/// `.wasm` when it builds and loads.
fn build_on_disk(toolchain: &rust::Toolchain, crate_folder: &std::path::Path, module: &str) -> Result<(BuiltModule, Option<Vec<u8>>), OperationError> {
    let built = rust::build(toolchain, crate_folder, module).map_err(OperationError::run_error)?;
    let mut problems = built.problems;
    let failed = |problems| BuiltModule { module: module.to_string(), built: false, wasm: None, functions: Vec::new(), problems };
    let Some(wasm) = built.wasm else { return Ok((failed(problems), None)) };
    let mut library = crabsim_code::Library::new();
    if let Err(error) = library.load_wasm(module, &wasm) {
        problems.push(rust::BuildProblem { level: "error".to_string(), file: None, line: None, column: None, message: format!("it built, but crabsim can't load it: {error}"), rendered: String::new() });
        return Ok((failed(problems), None));
    }
    let functions = library
        .module(module)
        .map(|loaded| {
            loaded
                .functions()
                .iter()
                .map(|signature| {
                    let parameters: Vec<String> = signature.parameters.iter().map(crate::code::parameter_written).collect();
                    let gives = crate::code::gives_written(&signature.gives).map(|gives| format!(" -> {gives}")).unwrap_or_default();
                    format!("{module}.{}({}){gives}", signature.name, parameters.join(", "))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok((BuiltModule { module: module.to_string(), built: true, wasm: None, functions, problems }, Some(wasm)))
}

// --- libraries (PR 3b-3) ---

/// The versions of `library` there are in the project `root`, in order: each `v<N>/` folder of
/// sources or `v<N>.wasm` in `code/lib/<library>/`.
pub(crate) fn library_versions(root: &TreeFolder, library: &str) -> Vec<u32> {
    let folder = root.folder(&crabsim_model::library_folder(library));
    let numbered = |name: String| {
        let number = name.strip_prefix('v')?;
        number.strip_suffix(".wasm").unwrap_or(number).parse().ok()
    };
    let mut versions: Vec<u32> = folder.folders().into_iter().chain(folder.files()).filter_map(numbered).filter(|version| *version >= 1).collect();
    versions.sort_unstable();
    versions.dedup();
    versions
}

/// What the crate in `folder` holds, all but what a build left.
pub(crate) fn sources_in(folder: &TreeFolder) -> std::io::Result<Contents> {
    let mut contents = contents_of(folder)?;
    contents.retain(|(file, _)| file != "Cargo.lock");
    Ok(contents)
}

/// The folder a crate is built in that lies nowhere yet, gone when this is dropped.
struct Aside(PathBuf);

impl Drop for Aside {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Builds library `library`'s `version` from its `sources`, which lie nowhere yet: its `.wasm`.
/// Refused, saying where, if it doesn't build.
pub(crate) fn build_aside(catalogue: &Catalogue, toolchain: &rust::Toolchain, sources: &Contents, library: &str, version: u32) -> Result<Vec<u8>, OperationError> {
    let aside = Aside(catalogue.folder().crabsim_folder().join(format!("building-{}-{library}-v{version}", std::process::id())));
    let _ = std::fs::remove_dir_all(&aside.0);
    crate::contents::write_into(&aside.0, sources).map_err(|error| OperationError::run_error(format!("library `{library}` version {version} can't be built in {}: {error}", aside.0.display())))?;
    let (built, wasm) = build_on_disk(toolchain, &aside.0, library)?;
    wasm.ok_or_else(|| doesnt_build(&built, library, version))
}

/// Builds library `library`'s `version` from its `sources` into the file `wasm` in a folder: refused,
/// saying where, if it doesn't build.
fn build_library(catalogue: &Catalogue, toolchain: &rust::Toolchain, sources: &TreeFolder, wasm: (&TreeFolder, &str), library: &str, version: u32) -> Result<(), OperationError> {
    let built = build_crate(catalogue, toolchain, sources, library, wasm)?;
    if built.built { Ok(()) } else { Err(doesnt_build(&built, library, version)) }
}

fn doesnt_build(built: &BuiltModule, library: &str, version: u32) -> OperationError {
    let lines: Vec<String> = built
        .problems
        .iter()
        .filter(|problem| problem.level == "error")
        .take(5)
        .map(|problem| match (&problem.file, problem.line) {
            (Some(file), Some(line)) => format!("{file}:{line}: {}", problem.message),
            _ => problem.message.clone(),
        })
        .collect();
    OperationError::new(ErrorKind::InvalidModel, format!("library `{library}` version {version} doesn't build: {}", lines.join("; ")))
}

pub struct BuildCode;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildCodeInput {
    pub path: String,
    /// Every module if left out.
    pub module: Option<String>,
    /// A library the model uses: builds the module of the model's draft of it instead.
    pub library: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CodeBuilt {
    pub modules: Vec<BuiltModule>,
}

impl Operation for BuildCode {
    const NAME: &'static str = "build_code";
    const DESCRIPTION: &'static str = "Builds a model's own code modules, or with `library` its draft of that library's, to WebAssembly with crabsim's pinned Rust: each one's functions, or its compiler errors at file and line. Needs the model's claim. Refused with not_allowed until the user allows installing Rust (ask them), with installing while it downloads (call again). start_run builds changed modules itself.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = BuildCodeInput;
    type Output = CodeBuilt;

    fn run(catalogue: &Catalogue, input: BuildCodeInput) -> Result<CodeBuilt, OperationError> {
        Self::run_cancellable(catalogue, input, &|| false)
    }

    fn run_cancellable(catalogue: &Catalogue, input: BuildCodeInput, cancelled: &dyn Fn() -> bool) -> Result<CodeBuilt, OperationError> {
        catalogue.folder().model_file(&input.path)?;
        let model_key = crate::editing::key_of(catalogue, &input.path)?;
        if let Some(library) = &input.library {
            if input.module.as_ref().is_some_and(|module| module != library) {
                return Err(OperationError::invalid_input(format!("a library's code module is named like the library: give `module` `{library}` or leave it out")));
            }
            catalogue.editing()?.may_change_draft(&model_key, library)?;
            let toolchain = toolchain(catalogue, cancelled)?;
            return Ok(CodeBuilt { modules: vec![build_draft(catalogue, &toolchain, &input.path, library)?] });
        }
        catalogue.editing()?.may_change(&model_key)?;
        let modules = match &input.module {
            Some(module) => {
                module_name(module)?;
                vec![module.clone()]
            }
            None => own_modules(catalogue, &input.path)?.1,
        };
        let names_libraries = catalogue.folder().tree().read_text(&catalogue.folder().model_key(&input.path)?).ok().and_then(|text| crate::libraries::load(catalogue, Some(&input.path), &text).ok()).is_some_and(|model| !model.libraries.is_empty());
        if modules.is_empty() && !names_libraries {
            return Err(OperationError::new(ErrorKind::NotFound, format!("`{}` has no code of its own to build: write a module with write_code first", input.path)));
        }
        let toolchain = toolchain(catalogue, cancelled)?;
        build_libraries(catalogue, &input.path)?;
        let built = modules.iter().map(|module| build_module(catalogue, &toolchain, &input.path, module)).collect::<Result<Vec<_>, _>>()?;
        Ok(CodeBuilt { modules: built })
    }
}

/// Before a run of `model`: builds each of its own modules whose sources are newer than its
/// `.wasm`, refusing the run if one doesn't build. A caller that may not read the model's code
/// is told which module, not what its compiler said.
pub(crate) fn build_stale(catalogue: &Catalogue, model: &str) -> Result<(), OperationError> {
    build_libraries(catalogue, model)?;
    build_stale_drafts(catalogue, model)?;
    let (folder, modules) = own_modules(catalogue, model)?;
    let stale: Vec<&String> = modules.iter().filter(|module| rust::stale(&folder.folder(module), &folder, &format!("{module}.wasm"))).collect();
    if stale.is_empty() {
        return Ok(());
    }
    let Some(toolchain) = rust::Toolchain::installed(catalogue.home()) else {
        let names: Vec<String> = stale.iter().map(|module| format!("`{module}`")).collect();
        return Err(OperationError::new(
            ErrorKind::NotAllowed,
            format!("`{model}`'s code module {} changed since it was built, and Rust isn't installed to build it: call build_code, which asks the user to allow Rust", names.join(", ")),
        ));
    };
    let readable = may_read(catalogue, model).is_ok();
    for module in stale {
        let built = build_module(catalogue, &toolchain, model, module)?;
        if !built.built {
            let detail = if readable {
                let lines: Vec<String> = built
                    .problems
                    .iter()
                    .filter(|problem| problem.level == "error")
                    .take(5)
                    .map(|problem| match (&problem.file, problem.line) {
                        (Some(file), Some(line)) => format!("{file}:{line}: {}", problem.message),
                        _ => problem.message.clone(),
                    })
                    .collect();
                format!(": {}. build_code gives every problem", lines.join("; "))
            } else {
                ": the agent holding it or the user must fix it".to_string()
            };
            return Err(OperationError::new(ErrorKind::InvalidModel, format!("`{model}`'s code module `{module}` doesn't build{detail}")));
        }
    }
    Ok(())
}

/// Before a run of `model`: builds the module of each of its library drafts whose sources are
/// newer than its `.wasm`, refusing the run if one doesn't build (ADR 0040).
fn build_stale_drafts(catalogue: &Catalogue, model: &str) -> Result<(), OperationError> {
    let stale: Vec<String> = crate::libraries::drafts_of(catalogue.folder().tree(), model)
        .into_iter()
        .filter(|(library, folder)| folder.has_file(&format!("{library}/Cargo.toml")) && rust::stale(&folder.folder(library), folder, &format!("{library}.wasm")))
        .map(|(library, _)| library)
        .collect();
    if stale.is_empty() {
        return Ok(());
    }
    let Some(toolchain) = rust::Toolchain::installed(catalogue.home()) else {
        let names: Vec<String> = stale.iter().map(|library| format!("`{library}`")).collect();
        return Err(OperationError::new(
            ErrorKind::NotAllowed,
            format!("`{model}`'s draft of {} changed since it was built, and Rust isn't installed to build it: call build_code, which asks the user to allow Rust", names.join(", ")),
        ));
    };
    for library in stale {
        let built = build_draft(catalogue, &toolchain, model, &library)?;
        if !built.built {
            let lines: Vec<String> = built.problems.iter().filter(|problem| problem.level == "error").take(5).map(|problem| match (&problem.file, problem.line) {
                (Some(file), Some(line)) => format!("{file}:{line}: {}", problem.message),
                _ => problem.message.clone(),
            }).collect();
            return Err(OperationError::new(ErrorKind::InvalidModel, format!("`{model}`'s draft of `{library}` doesn't build: {}. build_code with `library` gives every problem", lines.join("; "))));
        }
    }
    Ok(())
}

/// Builds each version of a library `model` names, kept versions and those used in place of
/// others too, whose sources are there but not its `.wasm`, such as one published while Rust
/// wasn't installed. Then builds again those built too long ago for what the model calls of them.
fn build_libraries(catalogue: &Catalogue, model: &str) -> Result<(), OperationError> {
    let Ok(text) = catalogue.folder().tree().read_text(&catalogue.folder().model_key(model)?) else { return Ok(()) };
    let (read, _) = crate::libraries::load_what_can_be_read(catalogue, Some(model), &text);
    build_libraries_of(catalogue, model, &read)
}

/// A library version whose sources are there but not its module.
struct Unbuilt {
    library: String,
    version: u32,
    sources: TreeFolder,
    /// Where its module goes, and what that is called there.
    folder: TreeFolder,
    wasm: String,
}

/// The library versions `read`, the model file `path`'s, names whose sources are there but not
/// their `.wasm`, a version folder's own module (ADR 0040) or phase 4's in `code/lib/`. A draft in
/// a version's place is built with the model's own code.
fn unbuilt(catalogue: &Catalogue, path: &str, read: &crabsim_model::Model) -> Vec<Unbuilt> {
    let places = crate::libraries::places_for(catalogue, Some(path));
    read.named_library_versions()
        .into_iter()
        .filter(|(library, version)| places.draft(library, *version).is_none())
        .filter_map(|(library, version)| {
            let (sources, folder, wasm) = match places.find(&library, version) {
                Some(folder) => (folder.folder(&library), folder.clone(), format!("{library}.wasm")),
                None => {
                    let folder = catalogue.folder().tree().folder(&crabsim_model::library_folder(&library));
                    (folder.folder(&format!("v{version}")), folder, format!("v{version}.wasm"))
                }
            };
            let there = if folder.has_file(crabsim_model::LIBRARY_FILE) { sources.has_folder("src") } else { sources.has_folder("") };
            (there && !folder.has_file(&wasm)).then_some(Unbuilt { library, version, sources, folder, wasm })
        })
        .collect()
}

/// `build_libraries` for `read`, the model file `path`'s.
fn build_libraries_of(catalogue: &Catalogue, path: &str, read: &crabsim_model::Model) -> Result<(), OperationError> {
    let unbuilt = unbuilt(catalogue, path, read);
    if unbuilt.is_empty() {
        return build_older(catalogue, path, read);
    }
    let Some(toolchain) = rust::Toolchain::installed(catalogue.home()) else {
        let names: Vec<String> = unbuilt.iter().map(|unbuilt| format!("`{}` version {}", unbuilt.library, unbuilt.version)).collect();
        return Err(OperationError::new(ErrorKind::NotAllowed, format!("library {} isn't built yet, and Rust isn't installed to build it: call build_code, which asks the user to allow Rust", names.join(", "))));
    };
    for Unbuilt { library, version, sources, folder, wasm } in unbuilt {
        build_library(catalogue, &toolchain, &sources, (&folder, &wasm), &library, version)?;
    }
    build_older(catalogue, path, read)
}

/// The additions to the code interface the module `wasm` in `folder` was built with, if it is there
/// and one this crabsim reads.
fn built_with(folder: &TreeFolder, wasm: &str) -> Option<u32> {
    folder.read(wasm).ok().and_then(|bytes| crabsim_code::Library::addition_of(&bytes))
}

/// The library versions and drafts `model` calls where only a module built later than theirs
/// serves, each with the addition to the code interface it needs. One that isn't built yet, or
/// isn't a module this crabsim reads, isn't an older one.
fn older(model: &crabsim_model::Model) -> Vec<(&crabsim_model::LinkedLibrary, u32)> {
    let linked = |name: &str| model.linked.iter().find(|linked| linked.name_in_model == name);
    let needed = model.additions_needed().into_iter().filter_map(|(name, addition)| Some((linked(&name)?, addition)));
    needed.filter(|(linked, addition)| built_with(&linked.files, &linked.wasm_file()).is_some_and(|built| built < *addition)).collect()
}

/// Builds again, from its sources and keeping its number, the module of each library version (or
/// draft) `model`, the model file `path`'s or a variant of it, names a function of where only a
/// module built with a later addition to the code interface serves, such as an observer's (spec
/// issue 339, question 3). Any other module stays as it was built, since it runs as it did: a
/// module built again can read what an older one didn't, so what ran the older one is outdated.
///
/// A version's copies in the models folder and in crabsim's home are kept alike: one built later
/// already serves the other, and what is built is written to both, where their sources are the
/// same. Another models folder's copy is left alone, and takes the home's once it needs it.
pub(crate) fn build_older(catalogue: &Catalogue, path: &str, model: &crabsim_model::Model) -> Result<(), OperationError> {
    for (linked, addition) in older(model) {
        let (library, version) = (linked.library.name.as_str(), linked.library.version);
        let phase_4 = !linked.files.has_file(crabsim_model::LIBRARY_FILE);
        let sources = if phase_4 { linked.files.folder(&format!("v{version}")) } else { linked.files.folder(library) };
        let draft = crate::libraries::is_draft(catalogue, &linked.files);
        let copies = if phase_4 || draft { Vec::new() } else { crate::libraries::other_copies(catalogue, library, version, &linked.files) };
        let (ours, in_copy) = (linked.wasm_file(), format!("{library}.wasm"));
        let what = if draft { format!("`{path}`'s draft of `{library}`") } else { format!("library `{library}` version {version}") };
        let write = |(from, file): (&TreeFolder, &str), (to, name): (&TreeFolder, &str)| {
            let written = from.read(file).and_then(|bytes| crate::libraries::write_in(catalogue, to, name, &bytes));
            written.map_err(|error| OperationError::run_error(format!("{what}'s code module can't be written: {error}")))
        };
        // One built by a later crabsim than this doesn't load here: it is neither taken nor lost.
        let loads = addition..=crabsim_code::INTERFACE_ADDITION;
        if let Some(newer) = copies.iter().find(|copy| built_with(copy, &in_copy).is_some_and(|built| loads.contains(&built))) {
            write((newer, &in_copy), (&linked.files, &ours))?;
        } else {
            let why = format!("{what} was built by an older crabsim, and `{path}` calls its code where only a newer build serves, such as an observer's");
            if !sources.has_folder("src") {
                return Err(OperationError::new(ErrorKind::InvalidModel, format!("{why}: it holds no sources to build it again from, so use another version of it, or don't call it there")));
            }
            let Some(toolchain) = rust::Toolchain::installed(catalogue.home()) else {
                return Err(OperationError::new(ErrorKind::NotAllowed, format!("{why}. Rust isn't installed to build it again: call build_code, which asks the user to allow Rust")));
            };
            build_library(catalogue, &toolchain, &sources, (&linked.files, &ours), library, version)?;
        }
        for copy in copies.iter().filter(|copy| built_with(copy, &in_copy).is_none_or(|built| built < addition)) {
            write((&linked.files, &ours), (copy, &in_copy))?;
        }
    }
    Ok(())
}

// --- remove_library ---

pub struct RemoveLibrary;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveLibraryInput {
    pub library: String,
    pub version: u32,
}

#[derive(Serialize, JsonSchema)]
pub struct LibraryRemoved {
    pub library: String,
    pub version: u32,
    /// Whether it was taken out of crabsim's home, where it was installed.
    pub uninstalled: bool,
    /// Whether the models folder's copy was taken away too: it stays while a model or a stored
    /// run uses it.
    pub removed_from_folder: bool,
    /// Why the models folder's copy stays, if it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept: Option<String>,
    /// The library's versions still there, installed or in the models folder.
    pub left: Vec<u32>,
}

impl Operation for RemoveLibrary {
    const NAME: &'static str = "remove_library";
    const DESCRIPTION: &'static str = "For the user: removes a version of a library (ADR 0040) from crabsim's home, where it is installed, and the models folder's copy of it unless a model file or a stored run uses that version, which keeps it: a model there with no copy yet gets one first.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    const AUDIENCE: crate::Audience = crate::Audience::User;
    type Input = RemoveLibraryInput;
    type Output = LibraryRemoved;

    fn run(catalogue: &Catalogue, input: RemoveLibraryInput) -> Result<LibraryRemoved, OperationError> {
        if !catalogue.source().is_user() {
            return Err(OperationError::invalid_input(format!("`{}` is only for the user, through the UI or the CLI", Self::NAME)));
        }
        let RemoveLibraryInput { library, version } = input;
        if !crabsim_model::is_library_name(&library) {
            return Err(OperationError::invalid_input(format!("`{library}` isn't a library's name")));
        }
        let folder = catalogue.folder();
        let installed_root = crate::libraries::installed_root(catalogue.home());
        let installed = crabsim_model::LibraryPlaces::version_folder(&installed_root, &library, version);
        let copy = crate::libraries::copy_of(&library, version);
        let in_folder = || folder.tree().has_folder(&copy);
        let phase_4 = crabsim_model::library_folder(&library);
        let in_phase_4 = library_versions(folder.tree(), &library).contains(&version);
        if !installed.is_dir() && !in_folder() && !in_phase_4 {
            return Err(OperationError::not_found(format!("there is no library `{library}` version {version}, installed or in the models folder")));
        }
        // A model naming the version may have it only in the home, as one written by hand does
        // until it runs: the folder keeps a copy for it.
        let used = crate::libraries::named_versions(catalogue)?.contains(&(library.clone(), version));
        if used && installed.is_dir() && !in_folder() {
            crate::libraries::copy_into_folder(catalogue, &library, version)?;
        }
        let uninstalled = installed.is_dir();
        if uninstalled {
            std::fs::remove_dir_all(&installed).map_err(|error| OperationError::run_error(format!("`{}` can't be removed: {error}", installed.display())))?;
            let _ = std::fs::remove_dir(installed_root.join(&library));
        }
        let mut removed_from_folder = false;
        let mut kept = None;
        if in_folder() || in_phase_4 {
            if used {
                kept = Some(format!("a model file or a stored run uses `{library}` version {version}, so the models folder keeps its copy: forget those runs and move those models to another version first"));
            } else {
                let sources = format!("{phase_4}/v{version}");
                let wasm = format!("{sources}.wasm");
                for key in [&copy, &sources, &wasm] {
                    if folder.tree().has_folder(key) || folder.tree().has_file(key) {
                        folder.remove(key).map_err(|error| OperationError::run_error(format!("`{key}` can't be removed: {error}")))?;
                    }
                }
                removed_from_folder = true;
            }
        }
        let places = crate::libraries::places(catalogue);
        let mut left = crate::libraries::installed_versions(&places, &library);
        left.extend(library_versions(folder.tree(), &library));
        left.sort_unstable();
        left.dedup();
        Ok(LibraryRemoved { library, version, uninstalled, removed_from_folder, kept, left })
    }
}

// --- allow_rust ---

pub struct AllowRust;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AllowRustInput {
    /// For every models folder, rather than this one alone.
    #[serde(default)]
    pub for_good: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct RustAllowed {
    /// Rust is installed already.
    pub installed: bool,
    /// The version crabsim installs.
    pub version: String,
    /// About how many megabytes it downloads.
    pub download_mb: u64,
}

impl Operation for AllowRust {
    const NAME: &'static str = "allow_rust";
    const DESCRIPTION: &'static str = "The user's own: allows crabsim to install its pinned Rust, which builds code modules, for this models folder or for good. Installing starts with the next build_code.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: crate::Audience = crate::Audience::User;
    type Input = AllowRustInput;
    type Output = RustAllowed;

    fn run(catalogue: &Catalogue, input: AllowRustInput) -> Result<RustAllowed, OperationError> {
        rust::allow(catalogue.home(), &catalogue.folder().crabsim_folder(), input.for_good).map_err(OperationError::run_error)?;
        Ok(RustAllowed { installed: rust::Toolchain::installed(catalogue.home()).is_some(), version: rust::RUST_VERSION.to_string(), download_mb: rust::download_megabytes() })
    }
}

impl Catalogue {
    /// The library versions whose code a run of `model`, the model file `path`'s, builds first:
    /// those not built yet and those built too long ago for what it calls of them, in words. For the window, whose canvas runs a model without `start_run`.
    pub fn libraries_to_build(&self, path: &str, model: &crabsim_model::Model) -> Vec<String> {
        let unbuilt = unbuilt(self, path, model).into_iter().map(|unbuilt| (unbuilt.library, unbuilt.version, false));
        let older = older(model).into_iter().map(|(linked, _)| (linked.library.name.clone(), linked.library.version, crate::libraries::is_draft(self, &linked.files)));
        let words = |(library, version, draft)| if draft { format!("the draft of library {library}") } else { format!("library {library} version {version}") };
        unbuilt.chain(older).map(words).collect()
    }

    /// Builds them as `start_run` does before a run, and unlike it installs Rust first where that is
    /// needed and the user allowed it, waiting until it is there. The model's own modules and
    /// drafts changed since they were built aren't built. Takes from seconds to minutes; an install
    /// goes on without this call once `cancelled`. Refused with `NotAllowed` while Rust is needed
    /// and not allowed.
    pub fn build_libraries_to_run(&self, path: &str, model: &crabsim_model::Model, cancelled: &dyn Fn() -> bool) -> Result<(), OperationError> {
        match build_libraries_of(self, path, model) {
            Err(error) if error.kind == ErrorKind::NotAllowed && rust::allowed(self.home(), &self.folder().crabsim_folder()) => {
                while let Err(error) = toolchain(self, cancelled) {
                    if error.kind != ErrorKind::Installing {
                        return Err(error);
                    }
                }
                build_libraries_of(self, path, model)
            }
            built => built,
        }
    }

    /// Whether a build would install Rust first, which takes minutes: the user allowed it, and it
    /// isn't there.
    pub fn build_installs_rust(&self) -> bool {
        rust::Toolchain::installed(self.home()).is_none() && rust::allowed(self.home(), &self.folder().crabsim_folder())
    }

    /// The agent that asked for Rust, while it isn't installed and the user hasn't allowed it,
    /// for the window's card.
    pub fn rust_wanted(&self) -> Option<String> {
        let crabsim = self.folder().crabsim_folder();
        if rust::Toolchain::installed(self.home()).is_some() || rust::allowed(self.home(), &crabsim) {
            return None;
        }
        rust::wanted_by(&crabsim)
    }
}
