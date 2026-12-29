//! One step of a file with an undo history (ADR 0048, spec issue 475): the file is opened for a
//! change, what it becomes is checked (`checks.rs`), and all files of the step are saved, or none
//! (`saving.rs`), recorded as crabsim's own and kept as one step of the history.
//!
//! What changes, how a refusal names it and what the operation answers stay with the operation.

use crate::checks::{Checker, Purpose};
use crate::editing::Editing;
use crate::error::OperationError;
use crate::history::{Before, Change, Kind};
use crate::saving::Files;
use crate::Catalogue;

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
    path: String,
    purpose: Purpose,
    past_claims: bool,
    pub editing: Editing,
    /// The file's text, `None` if it isn't there.
    before: Option<String>,
}

/// Opens the file at `path`, a model or a layout, there or not. Refused while someone else has it,
/// when it was changed outside crabsim or isn't the version `opening` names.
pub(crate) fn open<'c>(catalogue: &'c Catalogue, path: &str, purpose: Purpose, opening: Opening<'_>) -> Result<Opened<'c>, OperationError> {
    let (editing, before) = crate::editing::before_change_with(catalogue, path, opening.expected_hash, opening.past_claims)?;
    Ok(Opened { catalogue, path: path.to_string(), purpose, past_claims: opening.past_claims, editing, before })
}

impl<'c> Opened<'c> {
    /// The file's text, `None` if it isn't there.
    pub(crate) fn before(&self) -> Option<&str> {
        self.before.as_deref()
    }

    /// The file's text, refused if it isn't there or isn't text.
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

    /// The files of the step, for those saved beside the file itself.
    pub(crate) fn files(&mut self) -> Files<'c> {
        self.editing.files(self.catalogue)
    }

    /// Saves the file as `after`, the last of the step's `files`, and keeps the step in the
    /// history as `kind`, worded as `wording`, with the changes to its `others`, saved already.
    /// Refused with nothing changed if it can't be saved. Why it can't be undone, if the history
    /// couldn't be written.
    pub(crate) fn save(&mut self, mut files: Files<'c>, after: &str, (kind, wording): (Kind, String), others: &[(String, Change<'_>)]) -> Result<Option<String>, OperationError> {
        if self.before.as_deref() != Some(after) {
            files.write(&self.path, after)?;
        }
        files.keep();
        self.editing.record(after);
        let Some(before) = &self.before else {
            // A new file starts with no history, whatever was at its path before.
            crate::history::forget(self.catalogue, &self.path);
            return Ok(None);
        };
        if self.past_claims {
            self.editing.carry_claim(&crate::edit::hash(before), &crate::edit::hash(after));
        }
        let change = Change { before: Before::Text(before), after, kind, wording };
        Ok(match others {
            [] => crate::history::keep(self.catalogue, &self.editing, &self.path, change),
            others => crate::history::keep_together(self.catalogue, &self.editing, &self.path, change, others),
        })
    }
}
