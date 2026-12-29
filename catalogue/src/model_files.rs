//! Operations on the model files in the models folder: validate, list, read, write, copy and
//! delete, and the format they're written in. They touch only `.json` files inside the folder,
//! never `.crabsim`.

use crate::error::{ErrorKind, ModelProblem, OperationError};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use crate::folder::ModelsFolder;
use std::path::{Path, PathBuf};

pub(crate) fn entries() -> Vec<Entry> {
    let mut entries = vec![
        entry::<ValidateModel>(),
        entry::<ListModels>(),
        entry::<ReadModel>(),
        entry::<WriteModel>(),
        entry::<CopyModel>(),
        entry::<DeleteModel>(),
        entry::<ModelFileFormat>(),
    ];
    entries.extend(crate::edit::entries());
    entries.extend(crate::edits::entries());
    entries.extend(crate::layouts::entries());
    entries.extend(crate::commands::entries());
    entries.extend(crate::macros::entries());
    entries.extend(crate::syntax::entries());
    entries.extend(crate::editing::entries());
    entries.extend(crate::history::entries());
    entries.extend(crate::jobs::entries());
    entries.extend(crate::code::entries());
    entries.extend(crate::code_files::entries());
    entries.extend(crate::libraries::entries());
    entries.extend(crate::library_drafts::entries());
    entries.extend(crate::switches::entries());
    entries.extend(crate::mcp_servers::entries());
    entries.extend(crate::crablib::entries());
    entries.extend(crate::bottleneck::entries());
    entries.extend(crate::results::entries());
    entries.extend(crate::decisions::entries());
    entries.extend(crate::debug::entries());
    entries.extend(crate::expectations::entries());
    entries.extend(crate::scenarios::entries());
    entries.extend(crate::agreeing::entries());
    entries.extend(crate::answers::entries());
    entries.extend(crate::compare::entries());
    entries.extend(crate::experiments::entries());
    entries.extend(crate::graph::entries());
    entries.extend(crate::export::entries());
    entries.extend(crate::draw::entries());
    entries.extend(crate::drawings::entries());
    entries.extend(crate::store::entries());
    entries
}

/// A model file's text. Its schema is about 7 KB, which a harness would carry in every session
/// for every operation a model passes through, so it comes from `model_file_format` alone, and a
/// harness never refuses a draft that doesn't fit it yet.
pub(crate) fn model_text_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "string",
        "description": "A crabsim model file's text: JSON with `format_version` 5, `instances`, and optional `classes` and `connections`. model_file_format gives its schema and an example.",
        "contentMediaType": "application/json",
    })
}

/// Reads the model file at `path` in the models folder.
pub(crate) fn read_file(catalogue: &Catalogue, path: &str) -> Result<(std::path::PathBuf, String), OperationError> {
    let file = catalogue.folder().model_file(path)?;
    if !file.is_file() {
        return Err(OperationError::not_found(format!("there is no model file `{path}` in the models folder")));
    }
    let text = std::fs::read_to_string(&file).map_err(|error| OperationError::run_error(format!("`{path}` can't be read: {error}")))?;
    Ok((file, text))
}

/// What validate_model finds in a model: its problems, and its warnings and its scenarios'
/// problems when it has none.
#[derive(Default)]
struct Found {
    problems: Vec<ModelProblem>,
    warnings: Vec<ModelProblem>,
    scenario_problems: Vec<ModelProblem>,
}

fn look_through(catalogue: &Catalogue, path: Option<&str>, text: &str) -> Found {
    match crate::libraries::load(catalogue, path, text) {
        Ok(model) => {
            // Its code too (spec issue 156): modules in `code/` that can't be loaded, functions
            // they don't have and parameters that don't fit, as a run would refuse them.
            let code = code_problems(catalogue, path, &model);
            if !code.is_empty() {
                return Found { problems: code, ..Found::default() };
            }
            let given = |problems: Vec<crabsim_model::Problem>| problems.iter().map(ModelProblem::from).collect::<Vec<_>>();
            // The layout it stands in comes before the objects in a file.
            let mut warnings = crate::layouts::warnings_of(catalogue, &model);
            warnings.extend(given(model.warnings()));
            Found { problems: Vec::new(), warnings, scenario_problems: given(model.scenario_problems()) }
        }
        Err(_) if crate::layouts::is_layout_text(text) => {
            let (problems, warnings) = crate::layouts::look_through(catalogue, text);
            Found { problems, warnings, ..Found::default() }
        }
        Err(problems) => Found { problems: problems.iter().map(ModelProblem::from).collect(), ..Found::default() },
    }
}

/// The problems of the model file at `path` holding `text`, its code's included, as validate_model
/// gives them, without working out warnings: list_models counts them so (spec issue 353).
pub(crate) fn problems_of(catalogue: &Catalogue, path: &str, text: &str) -> Vec<ModelProblem> {
    match crate::libraries::load(catalogue, Some(path), text) {
        Ok(model) => code_problems(catalogue, Some(path), &model),
        Err(problems) => problems.iter().map(ModelProblem::from).collect(),
    }
}

/// The problems of a valid model's code: modules that can't be loaded, functions they don't have
/// and parameters that don't fit.
fn code_problems(catalogue: &Catalogue, path: Option<&str>, model: &crabsim_model::Model) -> Vec<ModelProblem> {
    if !model.has_code() && model.libraries.is_empty() {
        return Vec::new();
    }
    let (library, mut found) = model.load_code(catalogue.folder().root(), path);
    let more: Vec<_> = model.code_problems(&library).into_iter().filter(|problem| !found.iter().any(|known| known.pointer == problem.pointer)).collect();
    found.extend(more);
    found.iter().map(ModelProblem::from).collect()
}

// --- validate_model ---

pub struct ValidateModel;

/// The model to check: either `path` or `text`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidateModelInput {
    /// Such as `line.json`.
    pub path: Option<String>,
    /// A draft's text instead, as model_file_format gives it.
    // `schema_with` hides the `Option` from schemars, so `default` is what keeps `text` optional
    // in the schema.
    #[serde(default)]
    #[schemars(schema_with = "model_text_schema")]
    pub text: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ValidateModelOutput {
    /// No problems: the model can be run.
    pub valid: bool,
    /// Every problem, in file order, each with a JSON Pointer to where it is.
    pub problems: Vec<ModelProblem>,
    /// For a model without problems: what can run but is probably a mistake, in file order,
    /// each with a JSON Pointer: an instance no Source reaches, one with no route to a Drain, a
    /// Drain list naming something that isn't a Drain, and a weighted object whose weight is
    /// nothing on every route onward. Warnings never stop a run.
    pub warnings: Vec<ModelProblem>,
    /// What keeps the model's scenarios from running (ADR 0043), and those waiting requests
    /// propose, though the model itself can: a changed value naming what isn't there, reaching no
    /// object or making the model invalid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenario_problems: Vec<ModelProblem>,
    /// For a file: it was changed outside crabsim, or crabsim never saved it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_outside: Option<bool>,
}

impl Operation for ValidateModel {
    const NAME: &'static str = "validate_model";
    const DESCRIPTION: &'static str = "Checks a crabsim model, or a layout, and returns every problem in it at once, its hooks' code in `code/` included, each with a JSON Pointer to where it is, the instance or class it's about, and a message. A model with no problems can be run. For one without problems it also gives warnings, which never stop a run: what is probably a mistake, such as an instance no Source reaches or with no route to a Drain, a Buffer with no limit that can get MUs faster than it passes them on, or a layout that isn't there; and of its expectations (ADR 0030), in each scenario they count in (ADR 0043), those that can't be met or contradict another, and a reference figure without a tolerance or a source. `scenario_problems` are what keeps its scenarios, and those waiting requests propose, from running, such as a changed value naming what isn't there: the model itself can still run.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = ValidateModelInput;
    type Output = ValidateModelOutput;

    fn run(catalogue: &Catalogue, input: ValidateModelInput) -> Result<ValidateModelOutput, OperationError> {
        let checked_path = input.path.clone();
        let (text, changed_outside) = match (input.path, input.text) {
            (Some(path), None) => {
                let text = read_file(catalogue, &path)?.1;
                let changed = crate::editing::changed_outside(catalogue, &path, &text)?;
                (text, Some(changed))
            }
            (None, Some(text)) => (text, None),
            _ => return Err(OperationError::invalid_input("give either `path` or `text`, not both and not neither")),
        };
        // A file's own code modules and library drafts changed since they were built are built
        // first, as start_run builds them, so the mark holds for the run (spec issue 353, PR E5);
        // one that doesn't build is one of its problems. Not for the window, whose Validate
        // window follows the open file after every change: it would build on the window's thread
        // and mark models the user merely looked at, and the user is never refused for a mark.
        let marks = checked_path.is_some() && catalogue.source() != crate::Source::Ui;
        let built = match &checked_path {
            Some(path) if marks => crate::code_files::build_stale(catalogue, path).err(),
            _ => None,
        };
        let Found { mut problems, mut warnings, mut scenario_problems } = look_through(catalogue, checked_path.as_deref(), &text);
        if let Some(error) = built {
            problems.push(ModelProblem { pointer: String::new(), name: None, message: error.message, change: None, count: None, names: Vec::new() });
            warnings.clear();
            scenario_problems.clear();
        }
        // Only validate_model with a path marks a model, and only a valid one: listing doesn't.
        if let Some(path) = checked_path.as_deref().filter(|_| marks && problems.is_empty()) {
            crate::validated::mark(catalogue, path, &text)?;
        }
        Ok(ValidateModelOutput { valid: problems.is_empty(), problems, warnings, scenario_problems, changed_outside })
    }
}

// --- list_models ---

pub struct ListModels;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListModelsInput {
    /// A subfolder of the models folder to list, such as `plant`. Left out, the whole folder.
    pub folder: Option<String>,
    /// Also count each one's problems.
    #[serde(default)]
    pub with_problems: bool,
}

// How many problems a model file has.
#[derive(Serialize, JsonSchema)]
pub struct ProblemCount {
    pub path: String,
    pub problems: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct ListModelsOutput {
    /// The paths of the model files, relative to the models folder, sorted, including those in
    /// subfolders.
    pub models: Vec<String>,
    /// With `with_problems`: each model's count, in the same order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problems: Option<Vec<ProblemCount>>,
}

impl Operation for ListModels {
    const NAME: &'static str = "list_models";
    const DESCRIPTION: &'static str = "Lists the model files in the models folder, or in one of its subfolders, including those further down: the .json files with `format_version` at their top level, also those with problems. Their paths are what the other operations take.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = ListModelsInput;
    type Output = ListModelsOutput;

    fn run(catalogue: &Catalogue, input: ListModelsInput) -> Result<ListModelsOutput, OperationError> {
        let start = match &input.folder {
            Some(folder) => catalogue.folder().subfolder(folder)?,
            None => catalogue.folder().root().to_path_buf(),
        };
        if !start.is_dir() {
            return Err(OperationError::not_found(format!("there is no folder `{}` in the models folder", input.folder.unwrap_or_default())));
        }
        let models = model_paths(catalogue, start)?;
        let problems = input.with_problems.then(|| {
            models
                .iter()
                .map(|path| {
                    let text = catalogue.folder().model_file(path).ok().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
                    ProblemCount { path: path.clone(), problems: problems_of(catalogue, path, &text).len() }
                })
                .collect()
        });
        Ok(ListModelsOutput { models, problems })
    }
}

/// The model files in `start`, a folder inside the models folder, and further down, by their
/// paths, sorted.
pub(crate) fn model_paths(catalogue: &Catalogue, start: std::path::PathBuf) -> Result<Vec<String>, OperationError> {
    let mut models = Vec::new();
    each_json_file(catalogue, start, |name, text| {
        if is_model_text(text) {
            models.push(name);
        }
    })?;
    models.sort();
    Ok(models)
}

/// Every `.json` file in `start` and further down where a model file may be, by its path and with
/// its text, in no order.
pub(crate) fn each_json_file(catalogue: &Catalogue, start: std::path::PathBuf, mut each: impl FnMut(String, &str)) -> Result<(), OperationError> {
    let mut folders = vec![start];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder).map_err(|error| OperationError::run_error(format!("a folder can't be listed: {error}")))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let name = catalogue.folder().name_of(&path);
            let Ok(kind) = entry.file_type() else { continue };
            // Links aren't followed, so a link can't lead out or round in a circle. Files go
            // through the same check as every other operation, so `.crabsim` and the library
            // versions' files in `libraries/` never show.
            if kind.is_dir() {
                folders.push(path);
            } else if catalogue.folder().model_file(&name).is_ok()
                && path.is_file()
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                each(name, &text);
            }
        }
    }
    Ok(())
}

/// Whether a `.json` file is meant as a model file: its top level has `format_version`. A file
/// that isn't JSON any more, such as one part way through being written by hand, counts when it
/// names `format_version` at all, so it is listed with its problems rather than vanishing. Other
/// JSON, such as a JSON Schema or settings, isn't listed.
fn is_model_text(text: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(json) => json.get("format_version").is_some(),
        Err(_) => text.contains("\"format_version\""),
    }
}

// --- read_model ---

pub struct ReadModel;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PathInput {
    /// Such as `line.json` or `plant/line.json`.
    pub path: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ReadModelOutput {
    pub path: String,
    /// The file's text, exactly as it is: JSON whose schema model_file_format gives.
    #[schemars(schema_with = "model_text_schema")]
    pub text: String,
    /// SHA-256 of the file's bytes, for `expected_hash` when changing it.
    pub file_hash: String,
    /// SHA-256 of the model in canonical form, as runs record it in `model_hash`, so it tells
    /// whether a run ran this model. Only for a valid model. For a file crabsim saved, it equals
    /// `file_hash`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_hash: Option<String>,
    /// The file was changed outside crabsim, or crabsim never saved it: adopt_model before
    /// changing it.
    pub changed_outside: bool,
}

impl Operation for ReadModel {
    const NAME: &'static str = "read_model";
    const DESCRIPTION: &'static str = "Gives a model file's text exactly as it is, its `file_hash` for the change operations' or write_model's `expected_hash`, its `model_hash`, which runs record, to tell whether a run ran this model, and `changed_outside`: true when it was written outside crabsim since, or crabsim never saved it, so it needs adopt_model before crabsim changes it.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = PathInput;
    type Output = ReadModelOutput;

    fn run(catalogue: &Catalogue, input: PathInput) -> Result<ReadModelOutput, OperationError> {
        let (_, text) = read_file(catalogue, &input.path)?;
        let changed_outside = crate::editing::changed_outside(catalogue, &input.path, &text)?;
        crate::editing::note_read(catalogue, &input.path, &text);
        let model_hash = crate::edit::model_hash(catalogue, Some(&input.path), &text);
        Ok(ReadModelOutput { file_hash: crate::edit::hash(&text), model_hash, changed_outside, path: input.path, text })
    }
}

// --- write_model ---

pub struct WriteModel;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteModelInput {
    /// Where to save it in the models folder, such as `line.json`. Missing subfolders are made.
    pub path: String,
    // Without `expectations`, `requests` and `scenarios`, the file's own are kept (spec issue 251).
    #[serde(default)]
    #[schemars(schema_with = "model_text_schema")]
    pub text: Option<String>,
    /// Instead of `text`, a file in your drafts folder (`.crabsim/drafts/<your name>/`) holding
    /// it, such as one your script generated, so the text needn't pass through you. Removed once
    /// the model is written, kept if the write is refused.
    pub file: Option<String>,
    /// Replace a file already at `path`, refused without it.
    #[serde(default)]
    pub overwrite: bool,
    /// With `overwrite`, the hash of the file as you read it: refused as a conflict if it has
    /// changed since, other than by the user's answers to your requests and changes to your
    /// drafts.
    pub expected_hash: Option<String>,
    /// Every problem, rather than alike ones grouped.
    #[serde(default)]
    pub full: bool,
}

/// How a model was saved.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Saved {
    /// Valid, so saved in crabsim's one canonical form.
    Canonical,
    /// Has problems, so saved exactly as given.
    AsGiven,
}

#[derive(Serialize, JsonSchema)]
pub struct WriteModelOutput {
    pub path: String,
    pub saved: Saved,
    /// Every problem in the model, empty if it's valid.
    pub problems: Vec<ModelProblem>,
    /// Alike problems were grouped: how to get every one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grouped: Option<&'static str>,
    /// The agreed layout rules the model doesn't meet, each with what was found and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layout_rules: Vec<String>,
    /// For an agent, while nothing is agreed about the model and no request waits: what to do
    /// next, which is to read get_status and propose a request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

impl Operation for WriteModel {
    const NAME: &'static str = "write_model";
    const DESCRIPTION: &'static str = "Saves a whole model file in the models folder, such as a new model, given as `text` or as `file`. To change a model, run_commands or a change operation is usually better. A text without `expectations`, `requests` and `scenarios` keeps the file's own, and an instance it gives without a `stream` keeps that of the file's instance of the same name, so a regenerated model keeps what the user agreed. A new model that gives no `scenarios` gets the two every model starts with, `Without breakdowns` and `With breakdowns`. A model with problems is saved exactly as given, and its problems come back to fix, but a value of the wrong type is refused. An agent needs its claim on the path first (claim_model), also for a new file. A file changed outside crabsim isn't replaced until adopt_model, and with `expected_hash` only the version you read is.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = WriteModelInput;
    type Output = WriteModelOutput;

    fn run(catalogue: &Catalogue, input: WriteModelInput) -> Result<WriteModelOutput, OperationError> {
        let file = catalogue.folder().model_file(&input.path)?;
        let mut editing = crate::editing::before_change(catalogue, &input.path, input.expected_hash.as_deref())?;
        if file.is_dir() {
            return Err(OperationError::invalid_input(format!("`{}` is a folder", input.path)));
        }
        if file.is_file() && !input.overwrite {
            return Err(OperationError::new(
                ErrorKind::AlreadyExists,
                format!("`{}` already exists: change it with the change operations or run_commands, or give `overwrite: true` to replace it", input.path),
            ));
        }
        let given = crate::drafts::one_of(catalogue, "text", input.text, input.file.as_deref(), Ok)?;
        let before = std::fs::read_to_string(&file).ok();
        if crate::layouts::is_layout_text(&given.value) || before.as_deref().is_some_and(crate::layouts::is_layout_text) {
            return Err(OperationError::invalid_input(format!("`{}` is a layout's, which set_layout makes and changes: write_model saves models", input.path)));
        }
        let text = match &before {
            Some(before) => keep_agreed(catalogue, &input.path, before, &given.value).unwrap_or_else(|| given.value.clone()),
            None => with_starting_scenarios(&given.value).unwrap_or_else(|| given.value.clone()),
        };
        let (text, saved, problems) = match crate::libraries::load(catalogue, Some(&input.path), &text) {
            Ok(model) => {
                let had = || before.as_deref().map(|text| crate::libraries::load_what_can_be_read(catalogue, Some(&input.path), text).0);
                crate::wrong_types::refuse_in_scenarios(had, &model, "this text")?;
                (model.save(), Saved::Canonical, Vec::new())
            }
            Err(problems) => {
                // Saved as given, but never with a new connection that can never be right
                // (Marcus, 2026-12-22), nor a new value of the wrong type (ADR 0044).
                let read = |text: &str| crate::libraries::load_what_can_be_read(catalogue, Some(&input.path), text).0;
                let (read_before, now) = (before.as_deref().map(read), read(&text));
                crate::edit::refuse_never_right(read_before.as_ref(), &now, "this text")?;
                let wrong = |text: &str, read: &crabsim_model::Model| serde_json::from_str(text).map(|json| crate::wrong_types::wrong_values(&json, read)).unwrap_or_default();
                let had = before.as_deref().zip(read_before.as_ref()).map(|(text, read)| wrong(text, read)).unwrap_or_default();
                crate::wrong_types::refuse(&had, wrong(&text, &now), "this text")?;
                crate::wrong_types::refuse_in_scenarios(|| read_before, &now, "this text")?;
                (text, Saved::AsGiven, problems.iter().map(ModelProblem::from).collect())
            }
        };
        let (problems, grouped) = if catalogue.source().is_user() || input.full { (problems, false) } else { crate::error::group_problems(problems) };
        crate::agreeing::guard(catalogue, &input.path, before.as_deref(), Some(&text))?;
        let read = |text: &str| crate::libraries::load_what_can_be_read(catalogue, Some(&input.path), text).0;
        let model = read(&text);
        if let Some(before) = before.as_deref().filter(|_| !catalogue.source().is_user()) {
            crate::layout_rules::guard(catalogue, &input.path, &read(before), &model, |_| None)?;
        }
        write(&file, &text).map_err(|error| OperationError::run_error(format!("`{}` can't be written: {error}", input.path)))?;
        given.written();
        editing.record(&text);
        match &before {
            Some(before) => {
                let change = crate::history::Change { before: crate::history::Before::Text(before), after: &text, kind: crate::history::Kind::Written, wording: "written whole".to_string() };
                crate::history::keep(catalogue, &editing, &input.path, change);
            }
            // A new file starts with no history, whatever was at its path before.
            None => crate::history::forget(catalogue, &input.path),
        }
        let next = crate::agreeing::next_step(catalogue, &model);
        let layout_rules = if problems.is_empty() { crate::layout_rules::not_met(catalogue, &model, &crate::edit::hash(&text)) } else { Vec::new() };
        Ok(WriteModelOutput { path: input.path, saved, problems, grouped: grouped.then_some(crate::error::GROUPED), layout_rules, next })
    }
}

/// The parts of a model that hold what the user agreed and how it is checked (ADR 0030).
const AGREED_PARTS: [&str; 3] = ["expectations", "requests", "scenarios"];

/// `text`, a whole new model for a file now holding `before`, with what it leaves out of the
/// file's kept (spec issue 251): the file's `expectations`, `requests` and `scenarios` when it gives
/// none of them, and the stream of the file's instance of the same name for each instance it
/// gives none, so a regenerated model keeps what the user agreed and its instances' random
/// numbers. Either may be of an older format version, whose stages became scenarios. `None` when there is nothing to keep, or either isn't a JSON object, which is then
/// written or refused as given.
fn keep_agreed(catalogue: &Catalogue, path: &str, before: &str, text: &str) -> Option<String> {
    let old = crate::edit::in_current_form(catalogue, path, before)?;
    let given = serde_json::from_str::<serde_json::Value>(text).ok()?;
    let gives_none = AGREED_PARTS.iter().chain(&["stages"]).all(|part| given.get(part).is_none());
    let mut new = crate::edit::in_current_form(catalogue, path, text)?;
    // Nor is a stream it gave an instance as it was read.
    let without_stream: std::collections::HashSet<&str> = given
        .get("instances")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|instance| instance.get("stream").is_none())
        .filter_map(|instance| instance.get("name")?.as_str())
        .collect();
    for instance in new.get_mut("instances").and_then(serde_json::Value::as_array_mut).into_iter().flatten() {
        if instance.get("name").and_then(serde_json::Value::as_str).is_some_and(|name| without_stream.contains(name)) && let Some(fields) = instance.as_object_mut() {
            fields.remove("stream");
        }
    }
    let mut kept = false;
    if gives_none {
        // The scenarios an older one gets as it is converted aren't its own.
        for part in AGREED_PARTS {
            new.remove(part);
        }
        for part in AGREED_PARTS {
            if let Some(value) = old.get(part) {
                new.insert(part.to_string(), value.clone());
                kept = true;
            }
        }
    }
    let streams: std::collections::HashMap<&str, &serde_json::Value> = old
        .get("instances")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|instance| Some((instance.get("name")?.as_str()?, instance.get("stream")?)))
        .collect();
    if let Some(serde_json::Value::Array(instances)) = new.get_mut("instances") {
        // A stream the new text gives to another instance isn't handed out twice.
        let taken: std::collections::HashSet<u64> = instances.iter().filter_map(|instance| instance.get("stream")?.as_u64()).collect();
        for instance in instances.iter_mut() {
            let Some(fields) = instance.as_object_mut() else { continue };
            if fields.contains_key("stream") {
                continue;
            }
            let Some(stream) = fields.get("name").and_then(serde_json::Value::as_str).and_then(|name| streams.get(name)) else { continue };
            if stream.as_u64().is_some_and(|stream| !taken.contains(&stream)) {
                fields.insert("stream".to_string(), (*stream).clone());
                kept = true;
            }
        }
    }
    kept.then(|| serde_json::Value::Object(new).to_string())
}

/// `text`, a new model, with the scenarios a new model starts with (ADR 0043) when it says nothing
/// about scenarios. `None` when it does, or is of a version before 4, which is then written as
/// given: such a one gets its scenarios as it is converted.
fn with_starting_scenarios(text: &str) -> Option<String> {
    let serde_json::Value::Object(mut model) = serde_json::from_str::<serde_json::Value>(text).ok()? else { return None };
    if model.contains_key("scenarios") || !matches!(model.get("format_version")?.as_u64(), Some(4 | crabsim_model::FORMAT_VERSION)) {
        return None;
    }
    let starting = crabsim_model::Model { scenarios: crabsim_model::Scenario::starting(), ..Default::default() }.save();
    let mut starting: serde_json::Value = serde_json::from_str(&starting).ok()?;
    model.insert("scenarios".to_string(), starting["scenarios"].take());
    serde_json::to_string_pretty(&serde_json::Value::Object(model)).ok()
}

pub(crate) fn write(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(file, text)
}

/// The name of the document's overview as a topic.
const OVERVIEW: &str = "overview";

// --- copy_model ---

pub struct CopyModel;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyModelInput {
    /// The model file to copy.
    pub from: String,
    /// Where the copy goes.
    pub to: String,
}

#[derive(Serialize, JsonSchema)]
pub struct CopyModelOutput {
    /// The copy's path.
    pub path: String,
    /// The copy, like its source, was changed outside crabsim, or crabsim never saved it: adopt it
    /// with adopt_model before changing it.
    pub changed_outside: bool,
    /// The model's own code in `code/models/` was copied with it (spec issue 156). Only the user
    /// and the agent holding the source's claim copy it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code_copied: bool,
    /// The libraries whose drafts were copied with it, so the copy runs on them too (ADR 0040).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drafts_copied: Vec<String>,
}

impl Operation for CopyModel {
    const NAME: &'static str = "copy_model";
    const DESCRIPTION: &'static str = "Copies a model file in the models folder to a new path there, such as to start a variant, with its own code in `code/models/` and its library drafts if you hold its claim. Never overwrites: refused if the target already exists. A copy of a file changed outside crabsim is too, as `changed_outside` says, and needs adopt_model before crabsim changes it.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = CopyModelInput;
    type Output = CopyModelOutput;

    fn run(catalogue: &Catalogue, input: CopyModelInput) -> Result<CopyModelOutput, OperationError> {
        let target = catalogue.folder().model_file(&input.to)?;
        let copy = crate::editing::key_of(catalogue, &input.to)?;
        // Held until the copy is recorded, so nobody claims its path meanwhile.
        let mut editing = catalogue.editing()?;
        editing.may_make(&copy)?;
        let (_, text) = read_file(catalogue, &input.from)?;
        if crate::layouts::is_layout_text(&text) {
            crate::layouts::before_copy(catalogue, &input.to)?;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| OperationError::run_error(format!("`{}` can't be written: {error}", input.to)))?;
        }
        // `create_new` refuses an existing file, also one that appeared since checking.
        let created = std::fs::OpenOptions::new().write(true).create_new(true).open(&target);
        let mut file = match created {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(OperationError::new(ErrorKind::AlreadyExists, format!("`{}` already exists: choose another path, or delete it first", input.to)));
            }
            Err(error) => return Err(OperationError::run_error(format!("`{}` can't be written: {error}", input.to))),
        };
        std::io::Write::write_all(&mut file, text.as_bytes()).map_err(|error| {
            let _ = std::fs::remove_file(&target);
            OperationError::run_error(format!("`{}` can't be written: {error}", input.to))
        })?;
        // A copy of a file crabsim saved is crabsim's own too. A copy of one changed outside isn't,
        // so the outside change can't slip in through it.
        let recorded = editing.recorded(&crate::editing::key_of(catalogue, &input.from)?, &text);
        if recorded {
            editing.record_made(&copy, &text);
        }
        crate::answers::keep_as_given(&mut editing, &copy, &crate::libraries::load_what_can_be_read(catalogue, None, &text).0);
        crate::history::forget(catalogue, &input.to);
        // Its own code goes with it, for whoever may read it, into a folder not yet there.
        let code_folder = catalogue.folder().subfolder(&crabsim_model::model_code_folder(&input.from))?;
        let target_folder = catalogue.folder().subfolder(&crabsim_model::model_code_folder(&input.to))?;
        let readable = crate::code_files::may_read_with(catalogue, &editing, &input.from).is_ok();
        let code_copied = code_folder.is_dir() && !target_folder.exists() && readable;
        if code_copied {
            crate::code_files::copy_folder(catalogue, &mut editing, &input.from, &input.to)?;
        }
        // So are its library drafts, which the same people read.
        let drafts_copied = if readable { crate::libraries::copy_drafts(catalogue, &mut editing, &input.from, &input.to)? } else { Vec::new() };
        Ok(CopyModelOutput { path: input.to, changed_outside: !recorded, code_copied, drafts_copied })
    }
}

// --- delete_model ---

pub struct DeleteModel;

#[derive(Serialize, JsonSchema)]
pub struct DeleteModelOutput {
    /// The deleted file's path.
    pub deleted: String,
    /// The libraries it had drafts of, which went with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drafts: Vec<String>,
}

impl Operation for DeleteModel {
    const NAME: &'static str = "delete_model";
    const DESCRIPTION: &'static str = "Deletes a model file in the models folder, with its library drafts. Results of its runs stay in the results store. An agent needs its claim first (claim_model), and no file changed outside crabsim is deleted until adopt_model.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = PathInput;
    type Output = DeleteModelOutput;

    fn run(catalogue: &Catalogue, input: PathInput) -> Result<DeleteModelOutput, OperationError> {
        let (file, text) = read_file(catalogue, &input.path)?;
        let mut editing = crate::editing::before_change(catalogue, &input.path, None)?;
        crate::agreeing::guard(catalogue, &input.path, Some(&text), None)?;
        if crate::layouts::is_layout_text(&text) {
            crate::layouts::before_delete(catalogue, &input.path)?;
        }
        std::fs::remove_file(&file).map_err(|error| OperationError::run_error(format!("`{}` can't be deleted: {error}", input.path)))?;
        let drafts = crate::library_drafts::set_all_aside(catalogue, &input.path)?;
        editing.forget();
        crate::history::forget(catalogue, &input.path);
        Ok(DeleteModelOutput { deleted: input.path, drafts })
    }
}

// --- model_file_format ---

pub struct ModelFileFormat;

/// A small model that uses every part of the format an agent starts with: a derived class with
/// failures, instances that inherit from it or set their own values, positions and connections.
const EXAMPLE: &str = r#"{
  "format_version": 5,
  "scenarios": [
    { "name": "Without breakdowns", "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] },
    { "name": "With breakdowns" }
  ],
  "description": "A Source, two mills of one class in parallel, an inspection and a Drain",
  "classes": [
    {
      "name": "CNC mill",
      "parent": "Station",
      "attributes": {
        "process_time": "00:00:45",
        "failures": { "availability": "95%", "repair_time": { "erlang": { "mean": "00:05:00", "k": 2 } } },
        "description": "5-axis mill"
      }
    }
  ],
  "instances": [
    { "name": "Arrivals", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "00:00:30" } },
    { "name": "Mill 1", "class": "CNC mill", "position": { "x": 4, "y": 2 } },
    { "name": "Mill 2", "class": "CNC mill", "position": { "x": 4, "y": -2 }, "attributes": { "process_time": "00:00:50" } },
    { "name": "Inspection", "class": "Station", "position": { "x": 8, "y": 0 }, "attributes": { "process_time": "00:00:20" } },
    { "name": "Shipping", "class": "Drain", "position": { "x": 12, "y": 0 } }
  ],
  "connections": [
    { "from": "Arrivals", "to": "Mill 1", "exit": 1, "entrance": 1 },
    { "from": "Arrivals", "to": "Mill 2", "exit": 2, "entrance": 1 },
    { "from": "Mill 1", "to": "Inspection", "exit": 1, "entrance": 1 },
    { "from": "Mill 2", "to": "Inspection", "exit": 1, "entrance": 2, "description": "the long way round" },
    { "from": "Inspection", "to": "Shipping", "exit": 1, "entrance": 1 }
  ]
}"#;

/// The model file format for agents (issue 58), one document of an overview and topics, which an
/// agent reads a topic at a time through `model_file_format`, or searches as a file in `.crabsim`.
const DOCUMENT: &str = include_str!("model-file-format.md");

/// The folder in the models folder's `.crabsim` holding the document as files (spec issue 258):
/// `index.md`, the overview, and a file per topic, `<topic>.md`. The JSON Schema is beside it.
pub const FORMAT_FOLDER: &str = "format";
pub const FORMAT_INDEX_FILE: &str = "index.md";
pub const FORMAT_SCHEMA_FILE: &str = "model-file.schema.json";

/// The one file the document was before it was split, removed where an older crabsim wrote it.
const OLD_DOCUMENT_FILE: &str = "model-file-format.md";

/// The example module the `code` topic shows whole, crabsim's own, which its tests build.
const CODE_EXAMPLE: &str = include_str!("../../code-examples/routing/src/lib.rs");

/// The commit the `code` topic's links and dependency point at: the one this crabsim was built
/// from, or `master` for a build outside git.
pub(crate) fn pinned_commit() -> &'static str {
    match crate::BUILD.trim_end_matches("-dirty") {
        "unknown" => "master",
        commit => commit,
    }
}

/// The document's topics: the name `model_file_format` takes, the section's heading, and what it
/// covers, in the document's order.
pub const FORMAT_TOPICS: [(&str, &str, &str); 10] = [
    ("objects", "Objects and flow", "how MUs move along connections; Source, Station, Buffer and Drain; failures; random numbers; distribution round robin and weighted; positions, dimensions and state notes"),
    ("classes", "Classes and instances", "instances, classes and the model's own values for a built-in class; where values come from; attributes and defaults by class; renaming; tables and orders"),
    ("mu_classes", "MU classes and work plans", "footprint and booking point; a Source's mu_class and mu_values; work plans, destinations and detours; routing by destination"),
    ("carriers", "Carriers, joining and MU attributes", "an MU class's capacity as a carrier; Assembly and Disassembly stations, their main MU, parts and unload entries; carrier loops and a Source's limit; MU attributes, their types and values"),
    ("conveyors", "Conveyors and cross conveyors", "a Conveyor's path, speed, gap and accumulating, how MUs ride; a cross conveyor's sides, exits, switch and release times"),
    ("layouts", "Layouts and the hall", "where models stand: walls, pillars and areas kept clear; what doesn't fit; looking with draw_model"),
    ("rules", "Rules", "distribution by when/then lines, their conditions, figures and actions; a Station's process time by MU"),
    ("expectations", "Expectations, requests and scenarios", "what a model must achieve as lines crabsim judges; reference figures, verdicts and bounds; requests, drafts and answers; scenarios"),
    ("statistics", "Statistics", "what a run measures, states, the bottleneck, the operations reading results"),
    ("code", "User code", "hooks on entry, exit and around Init and Reset, a distribution by code, what code can do, writing and building a module with crabsim-guest"),
];

/// The whole document, with its list of topics and its example filled in. Its line ends are
/// `\n` whatever git checked out: with `core.autocrlf` on Windows the file has `\r\n`, which
/// `include_str!` keeps, and finding a topic's section would panic.
pub(crate) fn format_document() -> String {
    let topics: Vec<String> = FORMAT_TOPICS.iter().map(|(name, heading, about)| format!("- `{name}` (`{name}.md`), {heading}: {about}.")).collect();
    let example = crabsim_model::load(EXAMPLE).expect("the example is a valid model").save();
    DOCUMENT
        .replace("\r\n", "\n")
        .replacen("{topics}", &topics.join("\n"), 1)
        .replacen("{example}", example.trim_end(), 1)
        .replacen("{code_example}", CODE_EXAMPLE.replace("\r\n", "\n").trim_end(), 1)
        .replace("{build}", pinned_commit())
}

/// The overview, or a topic's section, of the whole document.
fn format_part(document: &str, topic: Option<&str>) -> String {
    let start_of = |heading: &str| document.find(&format!("\n## {heading}\n")).map(|at| at + 1).expect("every topic has its section");
    match topic.and_then(|name| FORMAT_TOPICS.iter().position(|(topic, _, _)| *topic == name)) {
        None => document[..start_of(FORMAT_TOPICS[0].1)].trim_end().to_string(),
        Some(index) => {
            let end = FORMAT_TOPICS.get(index + 1).map_or(document.len(), |(_, heading, _)| start_of(heading));
            document[start_of(FORMAT_TOPICS[index].1)..end].trim_end().to_string()
        }
    }
}

/// Writes the document as files into the models folder's `.crabsim/format/`, the overview as
/// `index.md` and each topic as `<topic>.md`, the same text `model_file_format` gives, and the
/// JSON Schema beside that folder, each only when it is missing or differs, as from another build,
/// and gives the index's path and the schema's, for an agent that reads files rather than calling
/// an operation (spec issue 258). Written to a temporary file first and renamed, so a reader never
/// sees half of one.
pub fn write_format_files(folder: &ModelsFolder) -> std::io::Result<(PathBuf, PathBuf)> {
    let directory = folder.crabsim_folder();
    let format = directory.join(FORMAT_FOLDER);
    std::fs::create_dir_all(&format)?;
    let document = format_document();
    let index = write_if_different(&format, FORMAT_INDEX_FILE, &(format_part(&document, None) + "\n"))?;
    for (topic, _, _) in FORMAT_TOPICS {
        write_if_different(&format, &format!("{topic}.md"), &(format_part(&document, Some(topic)) + "\n"))?;
    }
    // One file read whole was what cost agents most (issue 58), so the old one goes.
    let _ = std::fs::remove_file(directory.join(OLD_DOCUMENT_FILE));
    let schema = serde_json::to_string_pretty(&crabsim_model::schema::schema()).expect("a schema is JSON") + "\n";
    Ok((index, write_if_different(&directory, FORMAT_SCHEMA_FILE, &schema)?))
}

/// Writes `text` as the file `name` in `directory` if it is missing or differs, through a
/// temporary file and a rename, and gives its path as people write it.
pub(crate) fn write_if_different(directory: &Path, name: &str, text: &str) -> std::io::Result<PathBuf> {
    let path = directory.join(name);
    if std::fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
        let temporary = directory.join(format!("{name}.{}.tmp", std::process::id()));
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &path)?;
    }
    Ok(plain(path))
}

/// A path as people and agents write it: on Windows, without the `\\?\` that canonicalising the
/// models folder puts before it, which other programs' file tools may not read.
pub(crate) fn plain(path: PathBuf) -> PathBuf {
    let plain = match path.to_string_lossy().strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => Some(format!(r"\\{}", &rest[4..])),
        Some(rest) => Some(rest.to_string()),
        None => None,
    };
    plain.map_or(path, PathBuf::from)
}

#[cfg(test)]
mod plain_paths {
    use super::*;

    #[test]
    fn a_windows_path_loses_its_verbatim_prefix() {
        assert_eq!(plain(PathBuf::from(r"\\?\C:\Users\marcu\models\.crabsim\model-file-format.md")), PathBuf::from(r"C:\Users\marcu\models\.crabsim\model-file-format.md"));
        assert_eq!(plain(PathBuf::from(r"\\?\UNC\server\share\models")), PathBuf::from(r"\\server\share\models"));
        assert_eq!(plain(PathBuf::from("/home/user/models")), PathBuf::from("/home/user/models"));
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelFileFormatInput {
    /// overview, as when left out, objects, classes, mu_classes, carriers, conveyors, layouts,
    /// rules, expectations, statistics or code.
    pub topic: Option<String>,
}

/// A topic of the model file format.
#[derive(Serialize, JsonSchema)]
pub struct FormatTopic {
    /// What `topic` takes.
    pub name: String,
    /// What it covers.
    pub about: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ModelFileFormatOutput {
    /// `overview`, or the topic given.
    pub topic: String,
    /// The overview or the topic, in Markdown.
    pub text: String,
    /// Every topic, with what it covers.
    pub topics: Vec<FormatTopic>,
    /// The overview as a file, `.crabsim/format/index.md`, with each topic a file beside it,
    /// named `<topic>.md`, for an agent that reads files. Left out if they couldn't be written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// The model file's JSON Schema as a file beside it, for checking a file against it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
}

impl Operation for ModelFileFormat {
    const NAME: &'static str = "model_file_format";
    const DESCRIPTION: &'static str = "Gives the format of crabsim's model files, in an overview and ten topics: objects (how MUs move; Source, Station, Buffer and Drain; failures), classes (instances, classes, every attribute with its default), mu_classes (MU classes, work plans, destinations), carriers (carriers, Assembly and Disassembly stations, MU attributes), conveyors (Conveyors and cross conveyors), layouts (layouts and the hall), rules (distribution and process time by when/then lines), expectations (expectations, requests and scenarios), statistics (what is measured) and code (user code and writing a module). Left out, `topic` gives the overview: the file's shape, names, times, a small valid example in canonical form and the topics. `index` is the overview as a file, `.crabsim/format/index.md`, each topic a file beside it named `<topic>.md` with the same text, for an agent with file tools to read only the one it needs, and `schema` the JSON Schema. Read it before writing or judging a model.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = ModelFileFormatInput;
    type Output = ModelFileFormatOutput;

    fn run(catalogue: &Catalogue, input: ModelFileFormatInput) -> Result<ModelFileFormatOutput, OperationError> {
        // The overview is what no topic gives, and named as a topic too, since the output names it so.
        let topic = input.topic.as_deref().filter(|topic| *topic != OVERVIEW);
        if let Some(topic) = topic.filter(|topic| !FORMAT_TOPICS.iter().any(|(name, _, _)| name == topic)) {
            let names: Vec<&str> = std::iter::once(OVERVIEW).chain(FORMAT_TOPICS.iter().map(|(name, _, _)| *name)).collect();
            return Err(OperationError::invalid_input(format!("there is no topic `{topic}`: the topics are {}", names.join(", "))));
        }
        let document = format_document();
        let files = write_format_files(catalogue.folder()).ok();
        Ok(ModelFileFormatOutput {
            topic: topic.unwrap_or(OVERVIEW).to_string(),
            text: format_part(&document, topic),
            topics: FORMAT_TOPICS.iter().map(|(name, _, about)| FormatTopic { name: name.to_string(), about: about.to_string() }).collect(),
            index: files.as_ref().map(|(index, _)| index.display().to_string()),
            schema: files.as_ref().map(|(_, schema)| schema.display().to_string()),
        })
    }
}
