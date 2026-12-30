//! An agent's drafts (spec issue 251): files an agent writes with its own tools in
//! `.crabsim/drafts/<its name>/`, such as a model its script generated, and loads with one call
//! by naming the `file` to `write_model`, a change operation or `run_commands`, so the text never passes
//! through its context. A draft is removed once crabsim writes the model, and kept when the
//! operation is refused, so the agent fixes it and sends it again.

use crate::error::OperationError;
use crate::Catalogue;
use std::path::PathBuf;

/// What an operation was given: the inline value, or the text of a draft to read it from.
pub(crate) struct Given<T> {
    pub value: T,
    /// The draft it came from, removed once the model is written.
    draft: Option<PathBuf>,
}

impl<T> Given<T> {
    /// The value, apart from the draft to remove.
    pub fn split(self) -> (T, Given<()>) {
        (self.value, Given { value: (), draft: self.draft })
    }

    /// Whether it came from a draft.
    pub fn is_draft(&self) -> bool {
        self.draft.is_some()
    }

    /// Removes the draft it came from, if any, now that the model is written. A draft that can't
    /// be removed stays, which harms nothing.
    pub fn written(&self) {
        if let Some(draft) = &self.draft {
            let _ = std::fs::remove_file(draft);
        }
    }
}

/// Exactly one of `inline`, the field `field`, and `file`, a draft in the agent's own drafts
/// folder, read as text and made a value by `read`.
pub(crate) fn one_of<T>(
    catalogue: &Catalogue,
    field: &str,
    inline: Option<T>,
    file: Option<&str>,
    read: impl FnOnce(String) -> Result<T, String>,
) -> Result<Given<T>, OperationError> {
    match (inline, file) {
        (Some(value), None) => Ok(Given { value, draft: None }),
        (None, Some(file)) => {
            let draft = draft_file(catalogue, file)?;
            let text = std::fs::read_to_string(&draft).map_err(|error| OperationError::run_error(format!("the draft `{file}` can't be read: {error}")))?;
            // A byte order mark, as Windows PowerShell 5.1 writes one, isn't part of the text.
            let text = text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text);
            let value = read(text).map_err(|why| OperationError::invalid_input(format!("the draft `{file}` {why}")))?;
            Ok(Given { value, draft: Some(draft) })
        }
        _ => Err(OperationError::invalid_input(format!("give either `{field}` or `file`, a draft in your drafts folder, not both and not neither"))),
    }
}

/// What the CSV `file` holds: a draft in the agent's drafts folder, removed once the model is written,
/// or else a file beside the crabsim file, which stays.
pub(crate) fn csv(catalogue: &Catalogue, file: &str) -> Result<Given<Vec<u8>>, OperationError> {
    let draft = catalogue.drafts_agent().and_then(|agent| catalogue.project().draft_file(&agent, file).ok());
    let from = match &draft {
        Some(draft) => draft.clone(),
        None => catalogue.project().beside().csv_file(file)?,
    };
    let value = std::fs::read(&from).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => OperationError::not_found(format!("there is no `{file}` beside the crabsim file{}", if catalogue.drafts_agent().is_some() { " or your drafts folder" } else { "" })),
        _ => OperationError::run_error(format!("`{file}` can't be read: {error}")),
    })?;
    Ok(Given { value, draft })
}

/// The draft `file` in this agent's drafts folder.
fn draft_file(catalogue: &Catalogue, file: &str) -> Result<PathBuf, OperationError> {
    let Some(agent) = catalogue.drafts_agent() else {
        return Err(OperationError::invalid_input("only an agent has a drafts folder to load a `file` from: give the text itself"));
    };
    catalogue.project().draft_file(&agent, file)
}
