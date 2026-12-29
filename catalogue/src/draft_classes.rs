//! The class operations on the model's draft of a library (ADR 0040, spec issue 353, PR E6):
//! `library` on add_classes, remove_classes, rename_class, set_parent, set_class_values,
//! add_folder and move_to_folder changes the draft's `library.json` in place of the model file,
//! the draft made from the version the model uses if it has none. An agent needs the grant
//! (#339 A2). A class renamed, moved or removed in the draft carries into the model using it,
//! and the step keeps both files' texts, so undo puts both back.

use crate::edit::{apply_to_draft, carry_into_model, start_of, Change, ChangeTarget, Changed, LibraryClass, Rule};
use crate::error::OperationError;
use crate::model_files::read_file;
use crate::Catalogue;
use crabsim_model::{LibraryPlaces, Model, Move, PATH_SEPARATOR, LIBRARY_FILE};
use serde_json::Value;

/// Applies `labelled`, class changes each with how a refusal names it, to the model at
/// `target.path`'s draft of `library`, all or nothing, carrying what they rename and remove into
/// the model, as one step in the model's history. The claim, a file changed outside crabsim and
/// `expected_hash` are the model file's, as for any change; an agent needs the grant for the
/// library besides. `valid` and `problems` are the model's with the draft in it, under `rule`.
pub(crate) fn change_draft(catalogue: &Catalogue, target: ChangeTarget<'_>, library: &str, labelled: Vec<(String, Change)>, rule: Rule, for_user: bool) -> Result<Changed, OperationError> {
    let path = target.path;
    let changes: Vec<Change> = labelled.iter().map(|(_, change)| change.clone()).collect();
    let wording = format!("{} in library {library}", crate::edit::worded(&changes));
    let delete_dependents = changes.iter().any(|change| matches!(change, Change::RemovePath { delete_dependents: true, .. }));
    let mut editing = crate::editing::before_change(catalogue, path, target.expected_hash)?;
    editing.may_change_draft(&crate::editing::key_of(catalogue, path)?, library)?;
    let (file, text) = read_file(catalogue, path)?;
    let (relative, made) = crate::libraries::make_draft(catalogue, &mut editing, path, library)?;
    let folder = catalogue.folder().subfolder(&relative)?;
    let draft_file = folder.join(LIBRARY_FILE);
    let draft_key = format!("{relative}/{LIBRARY_FILE}");
    // A draft made for a call that is refused goes again: nothing was changed.
    let undo_made = |error: OperationError| {
        if made {
            let _ = std::fs::remove_dir_all(&folder);
        }
        error
    };
    let draft_text = std::fs::read_to_string(&draft_file).map_err(|error| undo_made(OperationError::run_error(format!("`{draft_key}` can't be read: {error}"))))?;
    let draft = crabsim_model::load_library(&draft_text).map_err(|problems| undo_made(OperationError::invalid_model(&format!("the draft `{draft_key}`"), &problems)))?;
    let draft_json: Value = serde_json::from_str(&draft_text).map_err(|error| undo_made(OperationError::run_error(format!("`{draft_key}` isn't JSON: {error}"))))?;
    let start = start_of(catalogue, path, &text, target.operation).map_err(undo_made)?;
    let places = crate::libraries::places_for(catalogue, Some(path));
    let user = catalogue.source().is_user() || for_user;
    let agent = (!catalogue.source().is_user()).then(|| catalogue.client_name());

    let applied = apply_to_draft(library, &draft_json, (built_on(&start.read, &draft), start.read.library_names_in(&draft)), labelled, user, agent.clone(), (&places, path.to_string())).map_err(undo_made)?;
    let changed = crabsim_model::load_library(&applied.file.to_string()).map_err(|problems| undo_made(OperationError::invalid_model("the draft these changes would make", &problems)))?;
    // What the model must follow: the classes renamed, then those removed by their last names.
    let after: Vec<&str> = changed.classes.iter().map(|class| class.name.as_str()).collect();
    let removed: Vec<String> = draft.classes.iter().map(|class| last_name(&class.name, &applied.renamed)).filter(|name| !after.contains(&name.as_str())).collect();
    let (model_json, model_also, not_renamed) = carry_into_model(&start, library, &applied.renamed, &removed, delete_dependents, user, agent.clone(), (&places, path.to_string())).map_err(undo_made)?;
    let new_draft = changed.save();
    let moves_file = folder.join(crate::libraries::DRAFT_MOVES);
    let moves_key = format!("{relative}/{}", crate::libraries::DRAFT_MOVES);
    let moves_text = std::fs::read_to_string(&moves_file).unwrap_or_default();
    let mut moves = crate::libraries::draft_moves(&folder);
    record_moves(&mut moves, &changed, &applied.renamed, &crate::libraries::places(catalogue));
    let new_moves = crate::libraries::draft_moves_text(&moves);
    let write_moves = |text: &str| match text.is_empty() {
        true => {
            let _ = std::fs::remove_file(&moves_file);
        }
        false => {
            let _ = std::fs::write(&moves_file, text);
        }
    };

    // The model is read with the draft as it would be, so the draft is written first and put
    // back if the change is refused.
    std::fs::write(&draft_file, &new_draft).map_err(|error| undo_made(OperationError::run_error(format!("`{draft_key}` can't be written: {error}"))))?;
    let put_back = |error: OperationError| {
        match made {
            true => {
                let _ = std::fs::remove_dir_all(&folder);
            }
            false => {
                let _ = std::fs::write(&draft_file, &draft_text);
                write_moves(&moves_text);
            }
        }
        error
    };
    write_moves(&new_moves);
    let model_text = model_json.to_string();
    let loaded = crate::libraries::load(catalogue, Some(path), &model_text);
    if loaded.is_err() {
        let (read, _) = crate::libraries::load_what_can_be_read(catalogue, Some(path), &model_text);
        crate::edit::refuse_never_right(Some(&start.read), &read, "these changes").map_err(put_back)?;
        if rule == Rule::SaveAny {
            use crate::wrong_types::{refuse, wrong_values};
            refuse(&wrong_values(&start.json(), &start.read), wrong_values(&model_json, &read), "these changes").map_err(put_back)?;
        }
        crate::wrong_types::refuse_in_scenarios(|| Some(start.read.clone()), &read, "these changes").map_err(put_back)?;
    }
    if let Ok(model) = &loaded {
        crate::wrong_types::refuse_in_scenarios(|| Some(start.read.clone()), model, "these changes").map_err(put_back)?;
    }
    if rule == Rule::NoNewProblems
        && let Err(problems) = &loaded
    {
        let new: Vec<crabsim_model::Problem> = problems.iter().filter(|problem| !start.problems.iter().any(|had| had.name == problem.name && had.message == problem.message)).cloned().collect();
        if !new.is_empty() {
            return Err(put_back(OperationError::invalid_model("the model these changes would make", &new)));
        }
    }
    let by = agent.clone().unwrap_or_else(|| crabsim_model::agree::USER.to_string());
    let at = crate::editing::iso(editing.now());
    let mut layout_rules = Vec::new();
    // A class of the draft changes the model without its text, so its hash says nothing.
    let keep_rules = |after: &Model| if for_user { Ok(()) } else { crate::layout_rules::guard(catalogue, path, &start.read, after, |_| None) };
    let (edited, next, problems) = match loaded {
        Ok(mut model) => {
            crate::agreeing::note_changes(&start.read, &mut model, &by, &at);
            keep_rules(&model).map_err(put_back)?;
            let edited = model.save();
            layout_rules = crate::layout_rules::not_met(catalogue, &model, &crate::edit::hash(&edited));
            (edited, crate::agreeing::next_step(catalogue, &model), Vec::new())
        }
        Err(problems) => {
            let (read, _) = crate::libraries::load_what_can_be_read(catalogue, Some(path), &model_text);
            keep_rules(&read).map_err(put_back)?;
            let mut json = model_json;
            crate::edit::assign_streams(&mut json);
            crate::edit::note_changes_in(&mut json, &problems, &start.read, &by, &at);
            (crabsim_model::fixed_form(json), crate::agreeing::next_step(catalogue, &read), problems)
        }
    };
    if !for_user {
        crate::agreeing::guard(catalogue, path, Some(&text), Some(&edited)).map_err(put_back)?;
    }
    if edited != text {
        std::fs::write(&file, &edited).map_err(|error| put_back(OperationError::run_error(format!("`{path}` can't be written: {error}"))))?;
    }
    editing.record(&edited);
    let model_change = crate::history::Change { before: crate::history::Before::Text(&text), after: &edited, kind: crate::history::Kind::Change, wording: wording.clone() };
    // Made again after one was thrown away or published, it follows on from there, so undoing goes back past both.
    let draft_before = if made && crate::library_drafts::follows_one_gone(catalogue, &relative) { "" } else { &draft_text };
    let draft_change = crate::history::Change { before: crate::history::Before::Text(draft_before), after: &new_draft, kind: crate::history::Kind::Change, wording: wording.clone() };
    let mut others = vec![(draft_key, draft_change)];
    if new_moves != moves_text {
        others.push((moves_key, crate::history::Change { before: crate::history::Before::Text(&moves_text), after: &new_moves, kind: crate::history::Kind::Change, wording: wording.clone() }));
    }
    crate::history::keep_together(catalogue, &editing, path, model_change, &others);

    // What went, by the names the model knows: the draft's classes with the library in front.
    let in_model = |name: String| format!("{library}{PATH_SEPARATOR}{name}");
    let mut also = model_also;
    also.classes.splice(0..0, applied.also.classes.into_iter().map(in_model));
    also.mu_classes_from.extend(applied.also.mu_classes_from.into_iter().map(in_model));
    Ok(Changed { file_hash: crate::edit::hash(&edited), also, also_added: Vec::new(), not_renamed, next, problems, scenario_problems: Vec::new(), layout_rules })
}

/// The name the class `name` ends with after `renamed`, followed in order.
fn last_name(name: &str, renamed: &[(String, String)]) -> String {
    renamed.iter().fold(name.to_string(), |name, (from, to)| if name == *from { to.clone() } else { name })
}

/// The classes of the libraries `draft` builds on, by their paths in it (`conveyors/Belt`), with
/// their library and the built-in class at the root of their chains, as the model reads them.
pub(crate) fn built_on(model: &Model, draft: &crabsim_model::Library) -> Vec<LibraryClass> {
    let mut classes = Vec::new();
    for (name, linked) in model.built_on_by(draft) {
        let version = linked.library.version;
        for class in &linked.library.classes {
            let built_in = model.chain(&format!("{}{PATH_SEPARATOR}{}", linked.name_in_model, class.name)).map(|(_, built_in)| built_in);
            classes.push((format!("{name}{PATH_SEPARATOR}{}", class.name), format!("library `{name}` version {version}"), built_in));
        }
    }
    classes
}

/// Records in `moves` the classes `renamed` moved or renamed in `draft` since the version it
/// started from, so a model upgrading to the version it is published as follows them (ADR 0040):
/// a class renamed again keeps its first path, one renamed back drops out, and one the version
/// didn't have, or one removed since, needs none.
fn record_moves(moves: &mut Vec<Move>, draft: &crabsim_model::Library, renamed: &[(String, String)], places: &LibraryPlaces) {
    let had: Vec<String> = places
        .find(&draft.name, draft.version)
        .and_then(|folder| std::fs::read_to_string(folder.join(LIBRARY_FILE)).ok())
        .and_then(|text| crabsim_model::load_library(&text).ok())
        .map(|version| version.classes.into_iter().map(|class| class.name).collect())
        .unwrap_or_default();
    for (from, to) in renamed {
        match moves.iter_mut().find(|moved| moved.to == *from) {
            Some(moved) => moved.to = to.clone(),
            None if had.contains(from) => moves.push(Move { from: from.clone(), to: to.clone() }),
            None => {}
        }
    }
    let names: Vec<&str> = draft.classes.iter().map(|class| class.name.as_str()).collect();
    moves.retain(|moved| moved.from != moved.to && names.contains(&moved.to.as_str()));
}
