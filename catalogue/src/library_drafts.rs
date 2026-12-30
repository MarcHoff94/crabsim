//! Throwing a model's draft of a library away, and publishing one that a newer version overtook
//! (ADR 0040, issue 380).
//!
//! A draft thrown away takes the model back to the version it started from: the classes it renamed
//! are called what they were again, and it is refused while the model uses something only the draft
//! has. Its files are set aside in `.crabsim/discarded-drafts/`, as a published draft's are, so
//! undoing the step puts back the very draft, built module and all. The history holds the texts of its `library.json` and moves,
//! which is how a step finds it.

use crate::edit::{carry_into_model, start_of, Change, Start};
use crate::contents::Contents;
use crate::error::OperationError;
use crate::libraries::{draft_folder, draft_moves, drafts_of, known_versions, Moved, DRAFTS_FOLDER, DRAFT_MOVES};
use crate::checks::Purpose;
use crate::saving::Files;
use crate::step::{Opened, Opening};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::{Library, LibraryPlaces, Model, Move, Problem, TreeFolder, LIBRARIES_FOLDER, LIBRARY_FILE, PATH_SEPARATOR};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<DiscardLibraryDraft>()]
}

/// The folder in `.crabsim` the drafts thrown away or published are kept in, for undo.
pub(crate) const DISCARDED_FOLDER: &str = "discarded-drafts";

/// What a draft's folder there is called, before its number.
const DISCARDED: &str = "draft-";

// ---------- The model without its draft ----------

/// The model file `start` holds, at `path`, once its draft of `library` is gone, as JSON, reading
/// the libraries as `places` says but for that draft. Refused, saying what is in the way, while the
/// model uses something the version the draft started from doesn't have. A draft the model doesn't
/// run on, since it uses another version by now, goes without touching it. Nothing is saved.
pub(crate) fn without_draft(places: &LibraryPlaces, path: &str, start: &Start, library: &str) -> Result<Value, OperationError> {
    let folder = places.project.folder(&draft_folder(path, library));
    if !crabsim_model::is_library_name(library) || !folder.has_file(LIBRARY_FILE) {
        return Err(OperationError::not_found(format!("`{path}` has no draft of library `{library}`")));
    }
    if start.read.linked.iter().any(|linked| linked.name_in_model == library && linked.files != folder) {
        return Ok(start.json());
    }
    let mut without = places.clone();
    without.drafts.retain(|(name, _)| name != library);
    let moves = draft_moves(&folder);
    let refused = |why: String| OperationError::invalid_input(format!("`{path}`'s draft of library `{library}` can't be thrown away yet: {why}. Change that first"));

    // A class added in the draft may be called what a renamed one was, so it is looked for by its
    // name before the renamed ones get theirs back.
    let draft = folder.read_text(LIBRARY_FILE).ok().and_then(|text| crabsim_model::load_library(&text).ok());
    if let Some(draft) = &draft
        && let Some(version) = version_in(&without, library, draft.version)
    {
        let had = |name: &str| version.classes.iter().any(|class| class.name == name) && !moves.iter().any(|moved| moved.from == name);
        let added = draft.classes.iter().map(|class| class.name.as_str()).filter(|name| !had(name) && !moves.iter().any(|moved| moved.to == *name));
        let used: Vec<String> = added.filter_map(|name| crate::edit::uses_of_draft_class(start, library, name, places, path)).collect();
        if !used.is_empty() {
            return Err(refused(format!("the model uses what only the draft has: {}", used.join("; "))));
        }
    }

    let back = in_order(moves.iter().map(|moved| (moved.to.clone(), moved.from.clone())).collect());
    let (json, _, _) = carry_into_model(start, library, &back, &[], false, true, None, (places, path.to_string()))?;
    let (read, problems) = crabsim_model::load_with_libraries_what_can_be_read(&json.to_string(), &without);
    // The problems the model has already, under the names its classes get back.
    let in_model = |name: &str| format!("{library}{PATH_SEPARATOR}{name}");
    let by_its_names = |text: &str| back.iter().fold(text.to_string(), |text, (from, to)| text.replace(&in_model(from), &in_model(to)));
    let had: HashSet<(Option<String>, String)> = start.problems.iter().map(|problem| (problem.name.as_deref().map(by_its_names), by_its_names(&problem.message))).collect();
    let mut new: Vec<Problem> = problems.into_iter().filter(|problem| !had.contains(&(problem.name.clone(), problem.message.clone()))).collect();
    if new.is_empty() {
        new = code_only_in_draft(&start.read, &read, &places.project, path, library);
    }
    if !new.is_empty() {
        let mut error = OperationError::invalid_model(&format!("`{path}` without its draft of library `{library}`"), &new);
        error.message = format!("{}, so the draft can't be thrown away yet: change that first", error.message);
        return Err(error);
    }
    Ok(json)
}

/// The problems of the calls into `library`'s code module that the model as read `with` its draft
/// hasn't and `without` it has: functions only the draft has, or that take other parameters there.
/// None when the version's module isn't built, which building it before a run finds out.
fn code_only_in_draft(with: &Model, without: &Model, project: &TreeFolder, path: &str, library: &str) -> Vec<Problem> {
    let built = without.linked.iter().find(|linked| linked.name_in_model == library).is_none_or(|linked| linked.library.code.is_empty() || linked.files.has_file(&linked.wasm_file()));
    if !built || !without.code_modules().iter().any(|module| module == library) {
        return Vec::new();
    }
    let problems = |model: &Model| model.code_problems(&model.load_code(project, Some(path)).0);
    let had = problems(with);
    problems(without).into_iter().filter(|problem| !had.iter().any(|had| had.name == problem.name && had.message == problem.message)).collect()
}

/// `library` at `version`, if it is there and can be read, not from a draft.
fn version_in(places: &LibraryPlaces, library: &str, version: u32) -> Option<Library> {
    let text = places.find(library, version)?.read_text(LIBRARY_FILE).ok()?;
    crabsim_model::load_library(&text).ok()
}

/// Renames that happen at once, as steps one after another: one whose new name another still has
/// waits for it, and where they go round in a circle one steps aside first.
fn in_order(mut renames: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut steps = Vec::new();
    while !renames.is_empty() {
        match renames.iter().position(|(_, to)| !renames.iter().any(|(from, _)| from == to)) {
            Some(free) => steps.push(renames.remove(free)),
            None => {
                let aside = format!("{} (moving)", renames[0].0);
                steps.push((std::mem::replace(&mut renames[0].0, aside.clone()), aside));
            }
        }
    }
    steps
}

/// The text of the model file at `path`, `text`, once its draft of `library` is gone, as it is
/// saved, the changes to waiting requests noted as the user's.
pub(crate) fn text_without_draft(catalogue: &Catalogue, path: &str, text: &str, library: &str, operation: &str, at: &str) -> Result<String, OperationError> {
    let start = start_of(catalogue, path, text, operation)?;
    let places = crate::libraries::places_for(catalogue, Some(path));
    let mut json = without_draft(&places, path, &start, library)?;
    let mut without = places;
    without.drafts.retain(|(name, _)| name != library);
    Ok(match crabsim_model::load_with_libraries(&json.to_string(), &without) {
        Ok(mut model) => {
            crate::agreeing::note_changes(&start.read, &mut model, crabsim_model::agree::USER, at);
            model.save()
        }
        Err(problems) => {
            crate::edit::assign_streams(&mut json);
            crate::edit::note_changes_in(&mut json, &problems, &start.read, crabsim_model::agree::USER, at);
            crabsim_model::fixed_form(json)
        }
    })
}

// ---------- The draft's files ----------

/// The files and folders in a draft's `folder` that are its own: a model in a folder called as
/// this one, `line/night.json` beside `line.json`, has its draft inside.
fn own_entries(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries: Vec<PathBuf> = std::fs::read_dir(folder)?.map(|entry| Ok(entry?.path())).collect::<std::io::Result<_>>()?;
    Ok(entries.into_iter().filter(|entry| !entry.is_dir() || !holds_a_draft(&entry.into())).collect())
}

/// `own_entries` of a draft's `folder` in a crabsim file, as every file in them, by its path there.
pub(crate) fn own_files(folder: &TreeFolder) -> Vec<String> {
    let others: Vec<String> = folder.folders().into_iter().filter(|inner| holds_a_draft(&folder.folder(inner))).map(|inner| format!("{inner}/")).collect();
    let mut files = crate::contents::files_of(folder);
    files.retain(|file| !others.iter().any(|other| file.starts_with(other)));
    files
}

/// Of a draft folder's `contents`, those that `own_files` names.
pub(crate) fn own_contents(mut contents: Contents) -> Contents {
    let inner = |file: &str| file.split_once('/').map(|(inner, _)| format!("{inner}/"));
    let others: Vec<String> = contents.iter().filter(|(file, _)| file.ends_with(&format!("/{LIBRARY_FILE}"))).filter_map(|(file, _)| inner(file)).collect();
    contents.retain(|(file, _)| !others.iter().any(|other| file.starts_with(other)));
    contents
}

/// Whether a model's draft is anywhere in `folder`.
pub(crate) fn holds_a_draft(folder: &TreeFolder) -> bool {
    folder.has_file(LIBRARY_FILE) || folder.folders().iter().any(|inner| holds_a_draft(&folder.folder(inner)))
}

/// Removes a draft's `folder` with the folders it leaves empty, up to the library's `drafts/`.
fn remove_empty(folder: &Path) {
    for folder in folder.ancestors() {
        if std::fs::remove_dir(folder).is_err() || folder.file_name().is_some_and(|name| name == DRAFTS_FOLDER) {
            break;
        }
    }
}

/// Removes the draft in `folder`, but no other model's inside it.
pub(crate) fn remove_draft(folder: &Path) -> std::io::Result<()> {
    if folder.is_dir() {
        for entry in own_entries(folder)? {
            if entry.is_dir() { std::fs::remove_dir_all(entry)? } else { std::fs::remove_file(entry)? }
        }
        remove_empty(folder);
    }
    Ok(())
}

/// Moves the draft's own entries from `from` into `to`, all or none.
pub(crate) fn move_draft(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for entry in own_entries(from)? {
        let target = to.join(entry.file_name().expect("an entry has a name"));
        if let Err(error) = std::fs::rename(&entry, &target) {
            for (was, is) in moved.iter().rev() {
                let _ = std::fs::rename(is, was);
            }
            return Err(error);
        }
        moved.push((entry, target));
    }
    remove_empty(from);
    Ok(())
}

/// Where the drafts in `relative`, `libraries/<library>/drafts/<model>`, are set aside, and the
/// numbers there, oldest first.
fn set_aside_there(catalogue: &Catalogue, relative: &str) -> (String, Vec<u32>) {
    let place = relative.strip_prefix(LIBRARIES_FOLDER).unwrap_or(relative).trim_start_matches('/');
    let aside = format!("{}/{DISCARDED_FOLDER}/{place}", crate::folder::CRABSIM_FOLDER);
    let there = catalogue.folder().tree().folder(&aside).folders();
    let mut numbers: Vec<u32> = there.iter().filter_map(|name| name.strip_prefix(DISCARDED)?.parse().ok()).collect();
    numbers.sort_unstable();
    (aside, numbers)
}

/// Whether the last draft in `relative`, as the model's history has it, was thrown away or
/// published: one made there now follows on from its being gone, so undoing goes back past both.
pub(crate) fn follows_one_gone(catalogue: &Catalogue, relative: &str) -> bool {
    crate::history::ends_gone(catalogue, &format!("{relative}/{LIBRARY_FILE}"))
}

/// Keeps a change to the `library.json` called `key` of the model at `path`'s draft, `before` and
/// `after` it, saved already, as a step of the model's history that leaves the model's file as it
/// is. Why it can't be undone, if it couldn't be kept.
pub(crate) fn keep_library_file(catalogue: &Catalogue, editing: &crate::editing::Editing, path: &str, key: String, (before, after): (&str, &str), wording: String) -> Option<String> {
    use crate::history::{Before, Change, Kind};
    let model = match crate::model_files::read_file(catalogue, path) {
        Ok((_, model)) => model,
        Err(error) => return Some(error.message),
    };
    let others = [(key, Change { before: Before::Text(before), after, kind: Kind::Change, wording: wording.clone() })];
    crate::history::keep_together(catalogue, editing, path, Change { before: Before::Text(&model), after: &model, kind: Kind::Change, wording }, &others)
}

/// Sets the draft in `relative` aside, out of the models a run or the window reads, without what
/// building it left, as part of a step saving `files`.
pub(crate) fn set_aside(catalogue: &Catalogue, files: &mut Files<'_>, relative: &str) -> Result<(), OperationError> {
    let relative = catalogue.folder().key(relative)?;
    let library = relative.split('/').nth(1).unwrap_or_default();
    let _ = catalogue.folder().remove(&format!("{relative}/{library}/target"));
    let (aside, numbers) = set_aside_there(catalogue, &relative);
    let to = format!("{aside}/{DISCARDED}{}", numbers.last().map_or(1, |last| last + 1));
    files.move_draft(&relative, (&relative, &to), "removed")
}

/// Puts back into `relative` the draft set aside last whose `library.json` reads `text`, or else
/// the last one, for a step that goes past the change after it, as part of a step saving `files`.
pub(crate) fn bring_back(catalogue: &Catalogue, files: &mut Files<'_>, relative: &str, text: &str) -> Result<(), OperationError> {
    let relative = &catalogue.folder().key(relative)?;
    let (aside, numbers) = set_aside_there(catalogue, relative);
    let named = |number: &u32| format!("{aside}/{DISCARDED}{number}");
    let same = |number: &&u32| catalogue.folder().tree().read_text(&format!("{}/{LIBRARY_FILE}", named(number))).is_ok_and(|kept| kept == text);
    let Some(number) = numbers.iter().rev().find(same).or(numbers.last()) else {
        return Err(files.put_back(OperationError::not_found(format!("the draft `{relative}`, which was thrown away or published, isn't in `.crabsim/{DISCARDED_FOLDER}` any more, so it can't be brought back"))));
    };
    files.move_draft(relative, (&named(number), relative), "brought back")
}

/// The draft's folder when `key` is its `library.json`.
pub(crate) fn draft_of_key(key: &str) -> Option<&str> {
    let relative = key.strip_suffix(LIBRARY_FILE)?.strip_suffix('/')?;
    let mut parts = relative.split('/');
    (parts.next() == Some(LIBRARIES_FOLDER) && parts.nth(1) == Some(DRAFTS_FOLDER)).then_some(relative)
}

/// The texts of a draft the history keeps when it is thrown away, by their keys: its
/// `library.json` first, which brings its folder back.
pub(crate) fn kept_texts(catalogue: &Catalogue, relative: &str) -> Result<Vec<(String, String)>, OperationError> {
    let folder = catalogue.folder().tree().folder(&catalogue.folder().key(relative)?);
    let texts = [LIBRARY_FILE, DRAFT_MOVES].into_iter().filter_map(|file| Some((format!("{relative}/{file}"), folder.read_text(file).ok()?)));
    Ok(texts.collect())
}

/// Saves the model file `opened` at `path` as `edited`, its draft of `library` set aside, both or
/// neither, as one step of the model's history. Why it can't be undone, if the history couldn't be
/// written.
pub(crate) fn save_without_draft(catalogue: &Catalogue, opened: &mut Opened<'_>, path: &str, library: &str, edited: &str, (kind, wording): (crate::history::Kind, String)) -> Result<Option<String>, OperationError> {
    use crate::history::{Before, Change};
    let relative = draft_folder(path, library);
    let texts = kept_texts(catalogue, &relative)?;
    set_aside(catalogue, &mut opened.files, &relative)?;
    let others: Vec<(String, Change<'_>)> = texts.iter().map(|(key, before)| (key.clone(), Change { before: Before::Text(before), after: "", kind, wording: wording.clone() })).collect();
    opened.save(edited, (kind, wording), &others)
}

/// Sets aside every draft the model at `path` has, as it is deleted: a model made there later
/// would run on them. The libraries they were of.
pub(crate) fn set_all_aside(catalogue: &Catalogue, files: &mut Files<'_>, path: &str) -> Result<Vec<String>, OperationError> {
    drafts_of(catalogue.folder().tree(), path)
        .into_iter()
        .map(|(library, _)| {
            let relative = draft_folder(path, &library);
            set_aside(catalogue, files, &relative)?;
            Ok(library)
        })
        .collect()
}

// ---------- Publishing a draft a newer version overtook ----------

/// What publishing a draft does with the names of its classes, so a class a newer version moved
/// stays where that version put it.
pub(crate) struct Settled {
    /// The draft's classes to call what the newest version calls them, in the draft and the model
    /// using it, one after another.
    pub renames: Vec<(String, String)>,
    /// The same as each class's move.
    pub classes_moved: Vec<Moved>,
    /// The new version's own moves, from the names the version before it has.
    pub moves: Vec<Move>,
}

/// Settles the names of `draft`, a draft of `library` with the `moves` it recorded since the
/// version it started from, against every later version in `places`. Each class of that version is
/// followed two ways: a class the draft moved stays where the draft has it, and any other goes
/// where the later versions moved it. So a model on any version follows its classes to the new one.
/// Refused where the draft has another class at a name the new version's moves need free.
pub(crate) fn settled(places: &LibraryPlaces, library: &str, draft: &Library, moves: &[Move]) -> Result<Settled, String> {
    let Some(started) = version_in(places, library, draft.version) else { return Ok(Settled { renames: Vec::new(), classes_moved: Vec::new(), moves: moves.to_vec() }) };
    let later: Vec<Library> = known_versions(places, library).into_iter().filter(|version| *version > draft.version).filter_map(|version| version_in(places, library, version)).collect();
    let newest = later.last().map_or(draft.version, |version| version.version);
    let mut renames: Vec<(String, String)> = Vec::new();
    let mut recorded: Vec<Move> = Vec::new();
    for class in started.classes.iter().map(|class| class.name.as_str()) {
        let moved = moves.iter().find(|moved| moved.from == class).map(|moved| moved.to.as_str());
        let in_draft = moved.unwrap_or(class);
        if !draft.classes.iter().any(|class| class.name == in_draft) {
            continue;
        }
        let steps = later.iter().flat_map(|version| &version.moves);
        let in_newest = steps.fold(class, |at, step| if step.from == at { step.to.as_str() } else { at });
        let settled = if moved.is_some() { in_draft } else { in_newest };
        if settled != in_draft {
            renames.push((in_draft.to_string(), settled.to_string()));
        }
        if settled != in_newest {
            recorded.push(Move { from: in_newest.to_string(), to: settled.to_string() });
        }
    }
    // By the names the new version has.
    let name_of = |class: &str| renames.iter().find(|(from, _)| from == class).map_or(class, |(_, to)| to.as_str()).to_string();
    let names: Vec<String> = draft.classes.iter().map(|class| name_of(&class.name)).collect();
    for (from, to) in &renames {
        if names.iter().filter(|name| *name == to).count() > 1 {
            return Err(format!("version {newest} moved `{from}` to `{to}`, and the draft has another class called `{to}`: rename that one in the draft first"));
        }
    }
    for moved in &recorded {
        if names.contains(&moved.from) {
            return Err(format!("`{}` of version {newest} is `{}` in the draft, which has another class called `{}`, so a model moving on from version {newest} would take the wrong one: rename that one in the draft first", moved.from, moved.to, moved.from));
        }
    }
    let classes_moved = renames.iter().map(|(from, to)| Moved { from: from.clone(), to: to.clone() }).collect();
    Ok(Settled { renames: in_order(renames), classes_moved, moves: recorded })
}

/// `draft`, a library draft of the model `model` is read from, whose `library.json` is `text`, with
/// its classes renamed as `renames` says, everything in it that names them following.
pub(crate) fn renamed(model: &Model, places: &LibraryPlaces, path: &str, draft: Library, text: &str, renames: &[(String, String)]) -> Result<Library, OperationError> {
    if renames.is_empty() {
        return Ok(draft);
    }
    let json: Value = serde_json::from_str(text).map_err(|error| OperationError::run_error(format!("the draft isn't JSON: {error}")))?;
    let changes = renames.iter().map(|(name, to)| (format!("`{name}`"), Change::RenameClass { name: name.clone(), to: to.clone() })).collect();
    let known = (crate::draft_classes::built_on(model, &draft), model.library_names_in(&draft));
    let applied = crate::edit::apply_to_draft(&draft.name, &json, known, changes, true, None, (places, path.to_string()))?;
    crabsim_model::load_library(&applied.file.to_string()).map_err(|problems| OperationError::invalid_model(&format!("the draft of `{}` with the classes where the newest version has them", draft.name), &problems))
}

// --- discard_library_draft ---

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscardLibraryDraftInput {
    /// The model file whose draft it is, such as `line.json`.
    pub path: String,
    /// The library's name.
    pub library: String,
}

#[derive(Serialize, JsonSchema)]
pub struct DiscardLibraryDraftOutput {
    pub path: String,
    /// SHA-256 of the file as saved.
    pub file_hash: String,
    pub library: String,
    /// The version of it the model uses now, if it uses it still.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    /// Why undo can't take this back, if the change history couldn't be written: it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_be_undone: Option<String>,
}

pub struct DiscardLibraryDraft;

impl Operation for DiscardLibraryDraft {
    const NAME: &'static str = "discard_library_draft";
    const DESCRIPTION: &'static str = "For the user: throws away the model's draft of a library (ADR 0040), its classes and code, and takes the model back to the version the draft started from, classes the draft renamed called what they were. One step of the history, so undo_model brings the draft back. Refused, naming what is in the way, while the model uses something only the draft has. An agent asks for it with a request's `discard_library_draft`.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    const AUDIENCE: crate::Audience = crate::Audience::User;
    type Input = DiscardLibraryDraftInput;
    type Output = DiscardLibraryDraftOutput;

    fn run(catalogue: &Catalogue, input: DiscardLibraryDraftInput) -> Result<DiscardLibraryDraftOutput, OperationError> {
        let DiscardLibraryDraftInput { path, library } = input;
        let mut opened = crate::step::open(catalogue, &path, Purpose::Answer, Opening::default())?;
        let edited = text_without_draft(catalogue, &path, opened.text()?, &library, Self::NAME, &crate::editing::iso(opened.editing.now()))?;
        let cant_be_undone = save_without_draft(catalogue, &mut opened, &path, &library, &edited, (crate::history::Kind::Change, discarded_words(&library)))?;
        let version = crate::libraries::read(catalogue, Some(&path), &edited).model.linked.iter().find(|linked| linked.name_in_model == library).map(|linked| linked.library.version);
        Ok(DiscardLibraryDraftOutput { file_hash: crate::edit::hash(&edited), path, library, version, cant_be_undone })
    }
}

/// Throwing a draft away, as the history says it.
fn discarded_words(library: &str) -> String {
    format!("throw away the draft of library {library}")
}
