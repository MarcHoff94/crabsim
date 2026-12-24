//! The models last read, kept so that nothing reads the same text twice: one change in the window
//! asks for the file as it was and as it is several times over, and reading a large model costs
//! tens of milliseconds.

use crabsim_model::{Model, Problem};
use std::sync::{Arc, Mutex, OnceLock};

/// How many texts are kept with their models: the open file's before and after a change.
const KEPT: usize = 2;

/// A model file's text, as far as it can be read, with every problem in it.
pub struct ReadText {
    text: String,
    pub model: Model,
    pub problems: Vec<Problem>,
    /// Worked out when first asked for.
    saved_hash: OnceLock<String>,
}

impl ReadText {
    pub(crate) fn new(text: &str, (model, problems): (Model, Vec<Problem>)) -> ReadText {
        ReadText { text: text.to_string(), model, problems, saved_hash: OnceLock::new() }
    }

    /// The hash runs record of a valid model, `None` for one with problems.
    pub(crate) fn model_hash(&self) -> Option<&str> {
        self.problems.is_empty().then(|| self.saved_hash())
    }

    /// The hash of the model, as far as it was read, as saving it writes it.
    pub(crate) fn saved_hash(&self) -> &str {
        self.saved_hash.get_or_init(|| crate::edit::hash(&self.model.save()))
    }

    /// Whether the text is known to be just what saving the model writes, as after crabsim saved it.
    pub(crate) fn as_saved(&self) -> bool {
        self.saved_hash.get().is_some_and(|saved| *saved == crate::edit::hash(&self.text))
    }

    /// The text saving the model with these kept `folders` in place of its own writes, when that
    /// is known without writing the whole.
    pub(crate) fn saved_with_folders(&self, folders: &[String]) -> Option<String> {
        self.as_saved().then(|| crabsim_model::saved_with_folders(&self.text, folders)).flatten()
    }

    /// A valid model as JSON in canonical form.
    pub(crate) fn canonical(&self) -> serde_json::Value {
        let json = if self.as_saved() { serde_json::from_str(&self.text) } else { serde_json::from_str(&self.model.save()) };
        json.expect("a saved model is JSON")
    }
}

/// The texts last read, the latest first.
#[derive(Default)]
pub(crate) struct LastRead(Mutex<Vec<Arc<ReadText>>>);

impl LastRead {
    pub(crate) fn find(&self, text: &str) -> Option<Arc<ReadText>> {
        let mut kept = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let at = kept.iter().position(|read| read.text == text)?;
        let read = kept.remove(at);
        kept.insert(0, read.clone());
        Some(read)
    }

    /// Keeps `read` unless it uses libraries, whose files can change while its text doesn't.
    pub(crate) fn keep(&self, read: &Arc<ReadText>) {
        if !read.model.libraries.is_empty() {
            return;
        }
        let mut kept = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        kept.retain(|other| other.text != read.text);
        kept.insert(0, read.clone());
        kept.truncate(KEPT);
    }

    /// Keeps `text`, just saved, with `model`, which must be just what reading it gives.
    pub(crate) fn keep_saved(&self, text: &str, model: Model, hash: &str) {
        #[cfg(debug_assertions)]
        if model.libraries.is_empty() {
            assert_eq!(crabsim_model::load(text), Ok(model.clone()), "a saved model reads back as it was");
        }
        let read = ReadText::new(text, (model, Vec::new()));
        let _ = read.saved_hash.set(hash.to_string());
        self.keep(&Arc::new(read));
    }
}

/// From this length on, a text's hash is kept: a shorter one takes no time worth saving.
const LONG: usize = 64 * 1024;

/// The hash `work_out` gives of `text`, worked out once for the long texts last hashed: a change
/// asks for the hash of the file before it and after it about eight times.
pub(crate) fn hash_once(text: &str, work_out: impl FnOnce(&str) -> String) -> String {
    static LAST: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    if text.len() < LONG {
        return work_out(text);
    }
    let last = || LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, hash)) = last().iter().find(|(known, _)| known == text) {
        return hash.clone();
    }
    let hash = work_out(text);
    let mut last = last();
    last.insert(0, (text.to_string(), hash.clone()));
    last.truncate(KEPT);
    hash
}
