//! One step of a file with an undo history (ADR 0048, spec issue 475): the file is opened for a
//! change, what it becomes is checked (`checks.rs`), and all files of the step are saved, or none
//! (`saving.rs`), recorded as crabsim's own and kept as one step of the history.
//!
//! Every operation that changes a model, a layout, a library draft or a model's own code goes
//! through an [`Opened`]. What changes, how a refusal names it and what the operation answers stay
//! with the operation.

use crate::checks::{Checker, Purpose};
use crate::code_files::CodeFile;
use crate::editing::Editing;
use crate::error::{ErrorKind, OperationError};
use crate::history::{Before, Change, Kind, Stepped, Way};
use crate::libraries::DRAFT_MOVES;
use crate::saving::Files;
use crate::Catalogue;
use crabsim_model::LIBRARY_FILE;
use std::cell::RefCell;

/// How the file is opened.
#[derive(Clone, Copy, Default)]
pub(crate) struct Opening<'a> {
    /// The version of the file the caller read, refused if it is another one.
    pub expected_hash: Option<&'a str>,
    /// The user's change goes past the claim of the agent waiting for it, which keeps its claim.
    pub past_claims: bool,
}

/// A file open for a change, by whoever may change it now. No one else changes a file of the
/// folder until this is dropped.
pub(crate) struct Opened<'c> {
    catalogue: &'c Catalogue,
    /// Where it is in the models folder, as the caller named it.
    path: String,
    /// The same as the edit state and the history know it.
    key: String,
    purpose: Purpose,
    /// It is a source file, which the model's claim covers.
    code: bool,
    carries_claim: bool,
    /// The step's files, for those saved beside the file itself. Before `editing`, so they are put
    /// back while no one else changes anything.
    pub files: Files<'c>,
    pub editing: Editing,
    /// The file's text, `None` if it isn't there.
    before: Option<String>,
    /// What the step changes in the model's library drafts, steps of the model's history.
    pub library_files: Vec<LibraryFile>,
}

/// The `library.json` of a library draft changed by a step of one of its other files, or made again
/// after a draft that was thrown away or published: a step of its own in the model's history, so
/// undoing goes back past it.
pub(crate) struct LibraryFile {
    pub model: String,
    pub key: String,
    /// Empty where there was none.
    pub before: String,
    pub after: String,
    pub wording: String,
}

/// Opens the file at `path`, a model or a layout, there or not. Refused while someone else has it,
/// and, unless it is to be adopted, when it was changed outside crabsim or isn't the version
/// `opening` names.
pub(crate) fn open<'c>(catalogue: &'c Catalogue, path: &str, purpose: Purpose, opening: Opening<'_>) -> Result<Opened<'c>, OperationError> {
    // One that isn't there is said to be so whoever has its path.
    if matches!(purpose, Purpose::Step | Purpose::Delete) && !catalogue.folder().tree().has_file(&catalogue.folder().model_key(path)?) {
        return Err(missing(path));
    }
    let (editing, before) = match purpose {
        Purpose::Adopt => crate::editing::before_adopt(catalogue, path)?,
        _ => crate::editing::before_change(catalogue, path, opening.expected_hash, opening.past_claims)?,
    };
    opened(catalogue, path, purpose, editing, before).map(|opened| Opened { carries_claim: opening.past_claims, ..opened })
}

/// Opens `path`, where there is no file, for a copy to be made there.
pub(crate) fn make<'c>(catalogue: &'c Catalogue, path: &str) -> Result<Opened<'c>, OperationError> {
    let editing = crate::editing::before_making(catalogue, path)?;
    opened(catalogue, path, Purpose::Copy, editing, None)
}

/// Opens a file of a model's own code, or of its draft of a library, which is made if there is
/// none. Refused as `open` does by the model's claim, unless it is to be adopted when it was
/// changed outside crabsim or isn't the version with `expected_hash`.
pub(crate) fn open_code<'c>(catalogue: &'c Catalogue, code: &CodeFile, adopting: bool, expected_hash: Option<&str>) -> Result<Opened<'c>, OperationError> {
    let mut editing = catalogue.editing()?;
    let mut files = Files::open(catalogue);
    let library_files = code.may_change(catalogue, &mut editing, &mut files)?.into_iter().collect();
    let before = crate::saving::read(catalogue.folder(), &code.key)?;
    if let Some(text) = &before
        && !adopting
        && !editing.recorded(&code.key, text)
    {
        return Err(OperationError::new(
            ErrorKind::ChangedOutside,
            format!("`{}` was changed outside crabsim since crabsim last saved it, or crabsim never saved it, so crabsim won't change it: read it with get_code, then accept it as it is with adopt_code", code.key),
        ));
    }
    if let Some(expected) = expected_hash {
        let now = before.as_deref().map(crate::edit::hash);
        if now.as_deref() != Some(expected) {
            let what = now.map_or_else(|| "doesn't exist".to_string(), |hash| format!("has the hash {hash} now"));
            return Err(OperationError::new(ErrorKind::Conflict, format!("`{}` isn't the version with the hash {expected} any more: it {what}. Read it again with get_code", code.key)));
        }
    }
    Ok(Opened { catalogue, path: code.key.clone(), key: code.key.clone(), purpose: Purpose::Code, code: true, carries_claim: false, files, editing, before, library_files })
}

fn opened<'c>(catalogue: &'c Catalogue, path: &str, purpose: Purpose, editing: Editing, before: Option<String>) -> Result<Opened<'c>, OperationError> {
    let key = crate::editing::key_of(catalogue, path)?;
    Ok(Opened { catalogue, path: path.to_string(), key, purpose, code: false, carries_claim: false, files: Files::open(catalogue), editing, before, library_files: Vec::new() })
}

fn missing(path: &str) -> OperationError {
    OperationError::not_found(format!("there is no model file `{path}` in the models folder"))
}

impl<'c> Opened<'c> {
    /// The file's text, `None` if it isn't there.
    pub(crate) fn before(&self) -> Option<&str> {
        self.before.as_deref()
    }

    /// The model or layout file's text, refused if it isn't there or isn't text.
    pub(crate) fn text(&self) -> Result<&str, OperationError> {
        match &self.before {
            Some(text) => Ok(text),
            None => match crate::model_files::read_file(self.catalogue, &self.path) {
                Err(why) => Err(why),
                Ok(_) => Err(OperationError::not_found(format!("there was no model file `{}` in the models folder when this began", self.path))),
            },
        }
    }

    /// The checks the change must pass, `for_user` for an agent with the user's rights over the
    /// agreed lines.
    pub(crate) fn checks<'a>(&'a self, for_user: bool) -> Checker<'a> {
        Checker { catalogue: self.catalogue, path: &self.path, purpose: self.purpose, for_user }
    }

    /// The change rewrites the model, so the agent whose claim it goes past reads it again before
    /// its next change.
    pub(crate) fn rewritten(&mut self) {
        self.carries_claim = false;
    }

    /// Saves the file as `after`, the last of the step's `files`, and keeps the step in the
    /// history as `kind`, worded as `wording`, with the changes to its `others`, saved already.
    /// Refused with nothing changed if it can't be saved. Why it can't be undone, if the history
    /// couldn't be written.
    pub(crate) fn save(&mut self, after: &str, (kind, wording): (Kind, String), others: &[(String, Change<'_>)]) -> Result<Option<String>, OperationError> {
        if self.before.as_deref() != Some(after) {
            self.files.write(&self.path, after)?;
        }
        self.files.keep();
        self.record(after);
        if let Some(before) = self.before.as_deref().filter(|_| self.carries_claim) {
            self.editing.carry_claim(&crate::edit::hash(before), &crate::edit::hash(after));
        }
        let first = self.keep_library_files();
        let why = first.or(self.keep(Change { before: Before::Text(self.before.as_deref().unwrap_or_default()), after, kind, wording }, others));
        self.files.finish()?;
        Ok(why)
    }

    /// Takes the file as it is for crabsim's own, one step of the history worded as `wording` if
    /// crabsim had saved it otherwise. Why it can't be undone, if the history couldn't be written.
    pub(crate) fn adopt(&mut self, wording: &str) -> Result<Option<String>, OperationError> {
        let Some(text) = self.before.clone() else { return Err(missing(&self.path)) };
        if self.editing.in_file() {
            self.files.keep();
            self.files.finish()?;
            return Ok(None);
        }
        let saved = self.saved_hash();
        self.files.keep();
        let first = self.keep_library_files();
        self.record(&text);
        let why = first.or(match &saved {
            Some(saved) if self.code && *saved == crate::edit::hash(&text) => None,
            Some(saved) => self.keep(Change { before: Before::Head(saved), after: &text, kind: Kind::Adopted, wording: wording.to_string() }, &[]),
            None => {
                self.forget_history();
                None
            }
        });
        self.files.finish()?;
        Ok(why)
    }

    /// The hash of the file as crabsim last saved it.
    pub(crate) fn saved_hash(&self) -> Option<String> {
        self.editing.recorded_hash(&self.key)
    }

    /// Undoes or redoes up to `steps` steps of the file, with what they changed beside it, all of
    /// it or none.
    pub(crate) fn step(&mut self, way: Way, steps: usize) -> Result<Stepped, OperationError> {
        self.files.wording(if way == Way::Undo { "undone" } else { "redone" });
        let (_, agent) = self.editing.author();
        let current = self.before.as_deref().ok_or_else(|| missing(&self.path))?;
        let checks = Checker { catalogue: self.catalogue, path: &self.path, purpose: self.purpose, for_user: false };
        let files = InStep { catalogue: self.catalogue, files: RefCell::new(&mut self.files), brought_back: RefCell::default() };
        let stepped = self.catalogue.change_history(|history| history.step(way, &self.key, steps, agent.as_deref(), current, |text| checks.step(current, text), &files), |error| files.files.borrow_mut().put_back(error))?;
        let brought_back = files.brought_back.into_inner();
        self.files.keep();
        self.files.finish()?;
        let stepped = stepped?;
        self.record(&stepped.text);
        for draft in brought_back {
            crate::libraries::record_sources(&mut self.editing, &self.catalogue.folder().tree().folder(&draft), &draft);
        }
        Ok(stepped)
    }

    /// Deletes the file with the model's library drafts and their histories. The libraries they
    /// were of.
    pub(crate) fn delete(&mut self) -> Result<Vec<String>, OperationError> {
        self.files.remove(&self.path)?;
        let drafts = crate::library_drafts::set_all_aside(self.catalogue, &mut self.files, &self.path)?;
        self.files.keep();
        self.editing.forget();
        self.forget_history();
        for library in &drafts {
            let folder = crate::libraries::draft_folder(&self.path, library);
            for file in [LIBRARY_FILE, DRAFT_MOVES] {
                crate::history::forget_at(self.catalogue, &format!("{folder}/{file}"));
            }
        }
        self.files.finish()?;
        Ok(drafts)
    }

    /// The new file holding `text`, created among the step's files, is made with all that goes
    /// with it: crabsim's own, unless it is `changed_outside`.
    pub(crate) fn made(&mut self, text: &str, changed_outside: bool) -> Result<(), OperationError> {
        self.files.keep();
        // So an outside change can't slip in through a copy.
        if !changed_outside {
            self.record(text);
        }
        self.forget_history();
        self.files.finish()
    }

    fn record(&mut self, text: &str) {
        match self.code {
            true => self.editing.record_at(self.key.clone(), text),
            false => self.editing.record(text),
        }
    }

    /// Keeps `change`, of the file as it was opened, with the changes to `others`. A new file
    /// starts with no history, whatever was at its path before.
    fn keep(&self, change: Change<'_>, others: &[(String, Change<'_>)]) -> Option<String> {
        if self.before.is_none() {
            self.forget_history();
            return None;
        }
        match others {
            _ if self.code => crate::history::keep_at(self.catalogue, &self.editing, &self.path, change),
            [] => crate::history::keep(self.catalogue, &self.editing, &self.path, change),
            others => crate::history::keep_together(self.catalogue, &self.editing, &self.path, change, others),
        }
    }

    /// Why they can't be undone, if they couldn't all be kept.
    fn keep_library_files(&mut self) -> Option<String> {
        let kept = std::mem::take(&mut self.library_files).into_iter().map(|LibraryFile { model, key, before, after, wording }| {
            crate::library_drafts::keep_library_file(self.catalogue, &self.editing, &model, key, (&before, &after), wording)
        });
        kept.reduce(Option::or).flatten()
    }

    fn forget_history(&self) {
        match self.code {
            true => crate::history::forget_at(self.catalogue, &self.path),
            false => crate::history::forget(self.catalogue, &self.path),
        }
    }
}

/// The files of a step of undo or redo, by their paths in the models folder.
struct InStep<'a, 'c> {
    catalogue: &'c Catalogue,
    files: RefCell<&'a mut Files<'c>>,
    /// The folders of the library drafts the step brought back.
    brought_back: RefCell<Vec<String>>,
}

/// Another file that isn't there reads as empty, and an empty text removes it, as a step that made
/// the file kept it. A library draft's `library.json` goes and comes back with its whole folder.
impl crate::history::Files for InStep<'_, '_> {
    fn read(&self, key: &str) -> Option<String> {
        match self.catalogue.folder().tree().read_text(&self.catalogue.folder().key(key).ok()?) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
            Err(_) => None,
        }
    }

    fn save(&self, key: &str, text: &str) -> Result<(), OperationError> {
        self.files.borrow_mut().write(key, text)
    }

    fn save_other(&self, key: &str, text: &str) -> Result<(), OperationError> {
        let mut files = self.files.borrow_mut();
        if let Some(draft) = crate::library_drafts::draft_of_key(key) {
            match (text.is_empty(), self.catalogue.folder().tree().has_file(&self.catalogue.folder().key(key)?)) {
                (true, true) => return crate::library_drafts::set_aside(self.catalogue, &mut files, draft),
                (false, false) => {
                    crate::library_drafts::bring_back(self.catalogue, &mut files, draft, text)?;
                    self.brought_back.borrow_mut().push(draft.to_string());
                }
                _ => {}
            }
        }
        if text.is_empty() { files.remove(key) } else { files.write(key, text) }
    }
}
