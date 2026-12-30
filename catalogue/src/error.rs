//! What a failed operation gives back: a kind an agent can act on, a message saying why, and for
//! an invalid model every problem in it.

use schemars::JsonSchema;
use serde::Serialize;
use std::fmt;

/// What kind of failure an operation had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The input doesn't fit the operation, such as a missing field, a length that isn't a time
    /// or a value of the wrong type for its attribute.
    InvalidInput,
    /// The model has problems, each listed with where it is.
    InvalidModel,
    /// No such model file, folder, run, object or class.
    NotFound,
    /// The path leaves the models folder, or names crabsim's own `.crabsim` folder.
    OutsideModelsFolder,
    /// The target already exists, and the operation never overwrites.
    AlreadyExists,
    /// Something went wrong while running or storing, such as a file that can't be written.
    RunError,
    /// You may not change this model file now: claim it first with claim_model, or the user has
    /// taken it and your claim is paused.
    NotEditor,
    /// Someone else holds this model file, so your claim is refused. Claims aren't queued.
    ModelInUse,
    /// The model file changed since your last change, by someone else: read it again.
    ModelChanged,
    /// The user has blocked this agent from changing models in this folder.
    Blocked,
    /// The file was written outside crabsim since crabsim last saved it, or crabsim never saved
    /// it: adopt_model accepts it as it is.
    ChangedOutside,
    /// The file isn't the version `expected_hash` names any more: read it again.
    Conflict,
    /// A crabsim window has the models folder open, so it alone changes models and who edits them
    /// there, and no second window may open it.
    FolderInUse,
    /// The crabsim file is open to look at only, since someone else has it open or it can't be
    /// written: work on a copy of it to change it.
    OnlyLooking,
    /// The crabsim file was made by a newer crabsim, which it needs.
    TooNew,
    /// The crabsim file can't be read: it is damaged, or isn't one.
    Damaged,
    /// The model file's change history holds nothing to undo, or nothing to redo.
    NothingToUndo,
    /// The change to undo or redo was made by someone else: an agent undoes and redoes only its
    /// own latest changes.
    NotYours,
    /// The change would accept something, or change or remove what the user accepted: only the
    /// user does that. An agent may question an accepted expectation instead (ADR 0030).
    Agreed,
    /// Whoever called gave up on the call before it ended, such as a harness cancelling a tool
    /// call, so it gave nothing: what it would have given comes with the next call.
    Cancelled,
    /// It needs something only the user allows, such as installing Rust to build code: ask the
    /// user, then call again.
    NotAllowed,
    /// crabsim is still installing what it needs, such as Rust to build code: call again.
    Installing,
    /// Someone locked the library, so nothing is published to it (ADR 0049): publish as a library of
    /// your own, or have it unlocked.
    Locked,
    /// The model changed since validate_model last found it valid: validate it, or start a quick
    /// run (spec issue 353, PR E5).
    NotValidated,
}

/// One thing wrong with a model, as `crabsim-model` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ModelProblem {
    /// A JSON Pointer to where it is in the file, such as `/instances/3/attributes/process_time`.
    /// Empty for the file as a whole.
    pub pointer: String,
    /// The instance or class it is about, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub message: String,
    /// For a problem a change operation's or run_commands batch made: the change that made it, by its
    /// place in the batch and its kind, such as `changes/3 (set_attribute)`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
    /// For problems grouped as one, the same message about several instances or classes: how
    /// many, its pointer and `name` the first's, and `names` the first 5.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

impl From<&crabsim_model::Problem> for ModelProblem {
    fn from(problem: &crabsim_model::Problem) -> ModelProblem {
        ModelProblem { pointer: problem.pointer.clone(), name: problem.name.clone(), message: problem.message.clone(), change: None, count: None, names: Vec::new() }
    }
}

/// How many names a group of alike problems shows (spec issue 258).
pub const GROUP_NAMES: usize = 5;

/// What a grouped list of problems says to get every one.
pub const GROUPED: &str = "Alike problems are grouped as one, with their count and the first 5 names: `full: true` lists every one, as validate_model does";

/// Problems grouped: those with the same message, made by the same change, about more than one
/// instance or class, as one, with their count and the first `GROUP_NAMES` names, in the order
/// of each group's first (spec issue 258, PR 2). Whether any were grouped comes with them.
pub fn group_problems(problems: Vec<ModelProblem>) -> (Vec<ModelProblem>, bool) {
    let mut grouped: Vec<ModelProblem> = Vec::with_capacity(problems.len());
    let mut any = false;
    for problem in problems {
        let alike = match problem.name {
            Some(_) => grouped.iter_mut().find(|earlier| earlier.message == problem.message && earlier.change == problem.change && earlier.name.is_some() && earlier.name != problem.name),
            None => None,
        };
        let Some(earlier) = alike else {
            grouped.push(problem);
            continue;
        };
        any = true;
        let count = earlier.count.unwrap_or(1) + 1;
        if earlier.names.is_empty() {
            earlier.names.extend(earlier.name.clone());
        }
        if earlier.names.len() < GROUP_NAMES {
            earlier.names.extend(problem.name);
        }
        earlier.count = Some(count);
    }
    (grouped, any)
}

/// A failed operation.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct OperationError {
    pub kind: ErrorKind,
    pub message: String,
    /// For `invalid_model`, every problem in the model, in file order; for `invalid_input`, what
    /// can't be saved, such as each value of the wrong type.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<ModelProblem>,
}

impl OperationError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> OperationError {
        OperationError { kind, message: message.into(), problems: Vec::new() }
    }

    pub fn invalid_input(message: impl Into<String>) -> OperationError {
        OperationError::new(ErrorKind::InvalidInput, message)
    }

    pub fn not_found(message: impl Into<String>) -> OperationError {
        OperationError::new(ErrorKind::NotFound, message)
    }

    pub fn run_error(message: impl Into<String>) -> OperationError {
        OperationError::new(ErrorKind::RunError, message)
    }

    pub fn invalid_model(what: &str, problems: &[crabsim_model::Problem]) -> OperationError {
        OperationError {
            kind: ErrorKind::InvalidModel,
            message: format!(
                "{what} has {} problem{}{}",
                problems.len(),
                if problems.len() == 1 { "" } else { "s" },
                crate::syntax::hint(&problems.iter().map(|problem| problem.pointer.as_str()).collect::<Vec<_>>())
            ),
            problems: problems.iter().map(ModelProblem::from).collect(),
        }
    }

    /// The error as JSON, as front-ends hand it on.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("an error always serialises")
    }
}

impl fmt::Display for OperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        for problem in &self.problems {
            let pointer = if problem.pointer.is_empty() { "/" } else { &problem.pointer };
            match (&problem.count, &problem.name) {
                (Some(count), _) => {
                    let names = problem.names.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ");
                    let more = count - problem.names.len();
                    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
                    write!(f, "\n{pointer} {names}{more}: {}", problem.message)?
                }
                (None, Some(name)) => write!(f, "\n{pointer} \"{name}\": {}", problem.message)?,
                (None, None) => write!(f, "\n{pointer}: {}", problem.message)?,
            }
            if let Some(change) = &problem.change {
                write!(f, " ({change})")?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for OperationError {}

impl From<rusqlite::Error> for OperationError {
    fn from(error: rusqlite::Error) -> OperationError {
        OperationError::run_error(format!("the results store: {error}"))
    }
}
