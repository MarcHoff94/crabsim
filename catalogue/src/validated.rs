//! The mark that a model passed `validate_model` (ADR 0041, spec issue 353, PR E5): agents build
//! a model over several calls, saved with problems between them, so an agent's run or check needs
//! a model it validated since its last change. The mark is kept per model file in the edit state
//! (`.crabsim/editing.json`), so it lasts from one CLI command to the next: the hash of the
//! file's text, and one over the files of its own code modules (sources and built `.wasm`), of its
//! library drafts and of the CSV files its tables have their rows in. It is compared when asked
//! for, so nothing has to clear it: any change to the file, a source, a build, a draft or a CSV
//! file leaves it behind. The user's answers and draft changes
//! carry it over, as they carry a claim (`Editing::carry_claim`).
//!
//! Cost: a mark is worked out by reading those files, a few KB of sources and each module's
//! `.wasm`, and the model, which the caller mostly read a moment ago, for the names of its CSV files.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Catalogue, ErrorKind, OperationError};

/// A model file as `validate_model` found it valid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Mark {
    /// The SHA-256 of the file's text.
    pub file: String,
    /// The SHA-256 over its code's and drafts' files, `code_print`.
    pub code: String,
    /// With its tables' CSV files, a hash of what they held, empty without any.
    #[serde(default)]
    pub tables: String,
}

/// The mark the model file at `path` holding `text` would have now.
pub(crate) fn mark_of(catalogue: &Catalogue, path: &str, text: &str) -> Mark {
    let tables = crate::reading::with_tables(String::new(), &crate::libraries::read(catalogue, Some(path), text).model);
    Mark { file: crate::edit::hash(text), code: code_print(catalogue, path), tables }
}

/// The SHA-256 over every file of the model at `path`'s own code modules, their sources and their
/// built `.wasm`, and of its library drafts, each by its place and its bytes; build output in a
/// `target` folder left out.
fn code_print(catalogue: &Catalogue, path: &str) -> String {
    let root = catalogue.folder().root();
    let mut folders = vec![root.join(crabsim_model::model_code_folder(path))];
    folders.extend(crate::libraries::drafts_of(root, path).into_iter().map(|(_, folder)| folder));
    let mut digest = Sha256::new();
    for folder in folders {
        let mut files = Vec::new();
        files_in(&folder, &mut files);
        files.sort();
        for file in files {
            let Ok(bytes) = std::fs::read(&file) else { continue };
            let place = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
            digest.update(place.as_bytes());
            digest.update([0]);
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(&bytes);
        }
    }
    digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn files_in(folder: &Path, files: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                if entry.file_name() != "target" {
                    files_in(&path, files);
                }
            }
            Ok(kind) if kind.is_file() => files.push(path),
            _ => {}
        }
    }
}

/// Marks the model file at `path` holding `text`, which validate_model found valid.
pub(crate) fn mark(catalogue: &Catalogue, path: &str, text: &str) -> Result<(), OperationError> {
    let mark = mark_of(catalogue, path, text);
    let mut editing = catalogue.editing()?;
    // Written as the edit state is let go.
    editing.set_mark(catalogue, path, mark)
}

/// Whether the model file at `path` holding `text` is as validate_model last found it valid.
pub(crate) fn is_marked(catalogue: &Catalogue, path: &str, text: &str) -> Result<bool, OperationError> {
    let editing = catalogue.editing()?;
    Ok(editing.mark(catalogue, path)?.is_some_and(|mark| mark == mark_of(catalogue, path, text)))
}

/// Refuses an agent's run or check of the model file at `path` holding `text` unless it is marked,
/// naming validate_model. The user validates as the run starts, so the user is never refused.
pub(crate) fn needed(catalogue: &Catalogue, path: &str, text: &str, what: &str) -> Result<(), OperationError> {
    if catalogue.source().is_user() || is_marked(catalogue, path, text)? {
        return Ok(());
    }
    Err(OperationError::new(
        ErrorKind::NotValidated,
        format!(
            "`{path}` changed since validate_model last found it valid: call validate_model with its `path`, which checks it and its code whole, before {what}, or start_run with `quick: true` to try it now"
        ),
    ))
}
