//! Each model's own code (spec issue 156, PR 3b): its modules' Rust sources in
//! `code/models/<model>/<module>/`, written and edited by the agent holding the model's claim, or
//! by the user, with their history, undo and outside changes as a model file has them
//! (`write_code`, `edit_code`, `undo_code`, `adopt_code`). The modules' `Cargo.toml` is crabsim's
//! own: it writes one with a module's first file and nobody else changes it.

use crate::error::{ErrorKind, OperationError};
use crate::history::{Before, Change, Kind};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::model_code_folder;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<WriteCode>(), entry::<EditCode>(), entry::<UndoCode>(), entry::<AdoptCode>()]
}

/// The most bytes a source file may hold.
pub const SOURCE_FILE_MOST: usize = 256 * 1024;

/// The longest module name.
const MODULE_NAME_MOST: usize = 64;

/// A module's `Cargo.toml` as crabsim writes it, for the module `name`. crabsim builds it against
/// its own `crabsim-guest`, which a build points this dependency at.
pub fn cargo_toml(name: &str) -> String {
    format!(
        "# Written by crabsim, which keeps it: changes to it are written over (spec issue 156).\n\
         [package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [lib]\ncrate-type = [\"cdylib\"]\n\n\
         [dependencies]\ncrabsim-guest = \"0.1\"\n"
    )
}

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

/// One source file of one model's module, where it is and how the edit state and history know it.
pub(crate) struct CodeFile {
    /// The model file's path, as its claim names it.
    pub model: String,
    pub module: String,
    pub file: String,
    /// Relative to the models folder, `/` between its parts: the key it is recorded and kept by.
    pub key: String,
    pub full: PathBuf,
}

impl CodeFile {
    pub(crate) fn new(catalogue: &Catalogue, model: &str, module: &str, file: &str) -> Result<CodeFile, OperationError> {
        catalogue.folder().model_file(model)?;
        module_name(module)?;
        source_file(file)?;
        let key = format!("{}/{module}/{file}", model_code_folder(model));
        let full = catalogue.folder().subfolder(&key)?;
        Ok(CodeFile { model: model.to_string(), module: module.to_string(), file: file.to_string(), key, full })
    }

    /// The module's own folder, its crate.
    fn crate_folder(&self, catalogue: &Catalogue) -> Result<PathBuf, OperationError> {
        catalogue.folder().subfolder(&format!("{}/{}", model_code_folder(&self.model), self.module))
    }

    fn read(&self) -> Option<String> {
        std::fs::read_to_string(&self.full).ok()
    }

    fn write(&self, text: &str) -> Result<(), OperationError> {
        if let Some(parent) = self.full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| OperationError::run_error(format!("`{}` can't be made: {error}", parent.display())))?;
        }
        std::fs::write(&self.full, text).map_err(|error| OperationError::run_error(format!("`{}` can't be written: {error}", self.key)))
    }
}

/// Before a change to a model's code: refused unless the caller may change the model, which its
/// claim decides (spec issue 156: a model's claim covers its code), the file is as crabsim last
/// saved it, and, with `expected_hash`, it is that version.
fn before_code_change(catalogue: &Catalogue, code: &CodeFile, expected_hash: Option<&str>) -> Result<(crate::editing::Editing, Option<String>), OperationError> {
    let model_key = crate::editing::key_of(catalogue, &code.model)?;
    let mut editing = catalogue.editing()?;
    editing.may_change(&model_key)?;
    let current = code.read();
    if let Some(text) = &current
        && !editing.recorded(&code.key, text)
    {
        return Err(OperationError::new(
            ErrorKind::ChangedOutside,
            format!("`{}` was changed outside crabsim since crabsim last saved it, or crabsim never saved it, so crabsim won't change it: read it with get_code, then accept it as it is with adopt_code", code.key),
        ));
    }
    if let Some(expected) = expected_hash {
        let now = current.as_deref().map(crate::edit::hash);
        if now.as_deref() != Some(expected) {
            let what = now.map_or_else(|| "doesn't exist".to_string(), |hash| format!("has the hash {hash} now"));
            return Err(OperationError::new(ErrorKind::Conflict, format!("`{}` isn't the version with the hash {expected} any more: it {what}. Read it again with get_code", code.key)));
        }
    }
    Ok((editing, current))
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
/// writes the module's `Cargo.toml` (and a `src/lib.rs` to start from) when it is new. Returns
/// whether the module was new.
fn save(catalogue: &Catalogue, code: &CodeFile, mut editing: crate::editing::Editing, before: Option<&str>, text: &str, wording: String, kind: Kind) -> Result<bool, OperationError> {
    if text.len() > SOURCE_FILE_MOST {
        return Err(OperationError::invalid_input(format!("a source file holds at most {} KB: split it into modules of the crate", SOURCE_FILE_MOST / 1024)));
    }
    let folder = code.crate_folder(catalogue)?;
    let manifest = folder.join("Cargo.toml");
    let new_module = !manifest.is_file();
    if new_module {
        std::fs::create_dir_all(folder.join("src")).map_err(|error| OperationError::run_error(format!("`{}` can't be made: {error}", folder.display())))?;
        std::fs::write(&manifest, cargo_toml(&code.module)).map_err(|error| OperationError::run_error(format!("the module's Cargo.toml can't be written: {error}")))?;
        let lib = folder.join("src/lib.rs");
        if code.file != "src/lib.rs" && !lib.exists() {
            let start = starting_lib(&code.module, &code.model);
            std::fs::write(&lib, &start).map_err(|error| OperationError::run_error(format!("the module's src/lib.rs can't be written: {error}")))?;
            editing.record_at(format!("{}/{}/src/lib.rs", model_code_folder(&code.model), code.module), &start);
        }
    }
    code.write(text)?;
    editing.record_at(code.key.clone(), text);
    match before {
        Some(before) => crate::history::keep_at(catalogue, &editing, &code.key, Change { before: Before::Text(before), after: text, kind, wording }),
        None => crate::history::forget_at(catalogue, &code.key),
    }
    Ok(new_module)
}

// --- write_code ---

pub struct WriteCode;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteCodeInput {
    /// The model file whose code it is, such as `line.json`.
    pub path: String,
    /// The module, lowercase with `_`, such as `routing`. The first file written makes it.
    pub module: String,
    /// The source file in the module, such as `src/lib.rs`.
    pub file: String,
    /// The file's whole text.
    pub text: String,
    /// With an existing file, its hash as you read it: refused if it reads otherwise now.
    pub expected_hash: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CodeWritten {
    /// Where it is, relative to the models folder.
    pub file: String,
    /// Its hash now, for `expected_hash`.
    pub file_hash: String,
    /// The module was new: crabsim wrote its `Cargo.toml`, and a `src/lib.rs` to start from if
    /// another file came first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_module: bool,
}

impl Operation for WriteCode {
    const NAME: &'static str = "write_code";
    const DESCRIPTION: &'static str = "Writes a whole Rust source file of a model's own code (ADR 0029): module `module` in `code/models/<model>/`, file `file` under `src/`. The model's claim covers its code: claim the model first (claim_model); no other agent reads or changes it. A module's first file makes it, with a Cargo.toml only crabsim changes, using crabsim-guest alone. Hooks name its functions `<module>.<function>`. model_file_format's `code` topic shows how.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = WriteCodeInput;
    type Output = CodeWritten;

    fn run(catalogue: &Catalogue, input: WriteCodeInput) -> Result<CodeWritten, OperationError> {
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file)?;
        let (editing, before) = before_code_change(catalogue, &code, input.expected_hash.as_deref())?;
        let new_module = save(catalogue, &code, editing, before.as_deref(), &input.text, format!("write {}", input.file), Kind::Written)?;
        Ok(CodeWritten { file: code.key, file_hash: crate::edit::hash(&input.text), new_module })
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
    /// Applied in order, all or none.
    pub edits: Vec<Replacement>,
    pub expected_hash: Option<String>,
}

impl Operation for EditCode {
    const NAME: &'static str = "edit_code";
    const DESCRIPTION: &'static str = "Changes part of a source file of a model's own code: each edit replaces `old`, which the file must hold exactly once, by `new`, in order, all or none. Needs the model's claim.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = EditCodeInput;
    type Output = CodeWritten;

    fn run(catalogue: &Catalogue, input: EditCodeInput) -> Result<CodeWritten, OperationError> {
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file)?;
        if input.edits.is_empty() {
            return Err(OperationError::invalid_input("give at least one edit"));
        }
        let (editing, before) = before_code_change(catalogue, &code, input.expected_hash.as_deref())?;
        let Some(before) = before else {
            return Err(OperationError::not_found(format!("there is no `{}`: write it with write_code", code.key)));
        };
        let mut text = before.clone();
        for (place, edit) in input.edits.iter().enumerate() {
            match text.matches(edit.old.as_str()).count() {
                1 => text = text.replacen(edit.old.as_str(), &edit.new, 1),
                0 => return Err(OperationError::invalid_input(format!("edit {}: `old` isn't in `{}` as it is after the edits before it", place + 1, input.file))),
                n => return Err(OperationError::invalid_input(format!("edit {}: `old` is in `{}` {n} times: give more of the text around it", place + 1, input.file))),
            }
        }
        let count = input.edits.len();
        let wording = format!("edit {} ({count} {})", input.file, if count == 1 { "change" } else { "changes" });
        save(catalogue, &code, editing, Some(&before), &text, wording, Kind::Change)?;
        Ok(CodeWritten { file: code.key, file_hash: crate::edit::hash(&text), new_module: false })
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
    /// Why it stopped short of `steps`, such as someone else's change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

impl Operation for UndoCode {
    const NAME: &'static str = "undo_code";
    const DESCRIPTION: &'static str = "Undoes your latest changes to a source file of a model's own code, or with `redo` brings them back, as undo_model does. Needs the model's claim.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = UndoCodeInput;
    type Output = CodeStepped;

    fn run(catalogue: &Catalogue, input: UndoCodeInput) -> Result<CodeStepped, OperationError> {
        let steps = input.steps.unwrap_or(1);
        if steps == 0 {
            return Err(OperationError::invalid_input("`steps` is how many steps to take, 1 or more"));
        }
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file)?;
        let (mut editing, current) = before_code_change(catalogue, &code, None)?;
        let Some(current) = current else {
            return Err(OperationError::not_found(format!("there is no `{}`", code.key)));
        };
        let (_, agent) = editing.author();
        let way = if input.redo { crate::history::Way::Redo } else { crate::history::Way::Undo };
        let write = |text: &str| code.write(text);
        let stepped = catalogue.with_history(|history| history.step(way, &code.key, steps as usize, agent.as_deref(), &crate::edit::hash(&current), write))?;
        editing.record_at(code.key.clone(), &stepped.text);
        Ok(CodeStepped { file: code.key, file_hash: crate::edit::hash(&stepped.text), stepped: stepped.entries.iter().map(|row| row.view(agent.as_deref())).collect(), stopped: stepped.stopped })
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
}

impl Operation for AdoptCode {
    const NAME: &'static str = "adopt_code";
    const DESCRIPTION: &'static str = "Accepts a source file of a model's own code as changed outside crabsim, such as in an editor, so crabsim changes it again; undo_code can take the outside change back. Needs the model's claim.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = AdoptCodeInput;
    type Output = CodeWritten;

    fn run(catalogue: &Catalogue, input: AdoptCodeInput) -> Result<CodeWritten, OperationError> {
        let code = CodeFile::new(catalogue, &input.path, &input.module, &input.file)?;
        let model_key = crate::editing::key_of(catalogue, &code.model)?;
        let mut editing = catalogue.editing()?;
        editing.may_change(&model_key)?;
        let Some(text) = code.read() else {
            return Err(OperationError::not_found(format!("there is no `{}`", code.key)));
        };
        if !editing.recorded(&code.key, &text) {
            if let Some(hash) = editing.recorded_hash(&code.key) {
                let change = Change { before: Before::Head(&hash), after: &text, kind: Kind::Adopted, wording: "adopted from outside crabsim".to_string() };
                crate::history::keep_at(catalogue, &editing, &code.key, change);
            }
            editing.record_at(code.key.clone(), &text);
        }
        Ok(CodeWritten { file: code.key, file_hash: crate::edit::hash(&text), new_module: false })
    }
}

/// Copies the model `from`'s own code folder to the model `to`'s, recording its source files as
/// crabsim's own there, for copy_model. Nothing when it has none.
pub(crate) fn copy_folder(catalogue: &Catalogue, editing: &mut crate::editing::Editing, from: &str, to: &str) -> Result<(), OperationError> {
    let source = catalogue.folder().subfolder(&model_code_folder(from))?;
    if !source.is_dir() {
        return Ok(());
    }
    let target_key = model_code_folder(to);
    let target = catalogue.folder().subfolder(&target_key)?;
    let mut stack = vec![PathBuf::new()];
    while let Some(relative) = stack.pop() {
        let at = source.join(&relative);
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let inner = relative.join(&name);
            let path = entry.path();
            if path.is_dir() {
                if name != "target" {
                    stack.push(inner);
                }
                continue;
            }
            let into = target.join(&inner);
            if let Some(parent) = into.parent() {
                std::fs::create_dir_all(parent).map_err(|error| OperationError::run_error(format!("`{}` can't be made: {error}", parent.display())))?;
            }
            std::fs::copy(&path, &into).map_err(|error| OperationError::run_error(format!("`{}` can't be copied: {error}", path.display())))?;
            let key = format!("{target_key}/{}", inner.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
            if let Ok(text) = std::fs::read_to_string(&into) {
                editing.record_at(key, &text);
            }
        }
    }
    Ok(())
}
