//! Changing a model through operations: `edit_model` applies a batch of typed changes to a model
//! file, all or nothing, and `get_attributes` shows an instance's or class's values and where
//! each comes from. See `docs/design/operation-catalogue.md`.
//!
//! A batch applies to the file's JSON in canonical form, and only its result is checked, by the
//! model file's own rules through `crabsim_model::load`. So a batch may pass through invalid
//! states, values are written and checked exactly as in a file, and a problem's pointer points
//! into the file the batch would have produced.

use crate::error::{ErrorKind, OperationError};
use crate::model_files::read_file;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::{Attribute, LibraryPlaces, Origin, BUILT_IN_CLASSES};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<EditModel>(), entry::<GetAttributes>()]
}

/// The SHA-256 of a file's text, in hex. For a file crabsim saved, which is canonical, it equals
/// the `model_hash` the results store keeps for runs of it.
pub(crate) fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The SHA-256 of a valid model in canonical form, as runs record it, or none for an invalid one.
pub(crate) fn model_hash(catalogue: &crate::Catalogue, path: Option<&str>, text: &str) -> Option<String> {
    crate::libraries::load(catalogue, path, text).ok().map(|model| hash(&model.save()))
}

/// A position in metres, the centre of the object's footprint.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    /// 0 if left out.
    pub z: Option<f64>,
}

impl Position {
    fn to_json(self) -> Value {
        match self.z {
            Some(z) => json!({ "x": self.x, "y": self.y, "z": z }),
            None => json!({ "x": self.x, "y": self.y }),
        }
    }
}

/// What an attribute is set on: one instance, or a class and everything that inherits from it.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    /// An instance, by name, such as `{"instance": "Mill 1"}`.
    Instance(String),
    /// A class, by name, such as `{"class": "CNC mill"}`. A built-in class's name, such as
    /// `{"class": "Station"}`, means this model's own values for it, which every class and
    /// instance built on it inherits: setting one makes them, and restoring the last one removes
    /// them, so the built-in's defaults hold again.
    Class(String),
}

/// A draft line (ADR 0030): new, replacing the agreed line `replaces` names, or removing one,
/// `removes` alone.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DraftInput {
    /// Left out for the first free of `e1`, `e2` and so on: its id once agreed, unique among
    /// the agreed lines and the drafts of waiting requests.
    pub id: Option<String>,
    /// The line, such as `every Press.working_share since start >= 60%`. list_figures gives the
    /// figures with their units and scopes.
    pub text: Option<String>,
    /// `verification`, the default, or `validation`.
    pub stage: Option<String>,
    /// What it takes for granted, such as "two shifts a day".
    pub assumptions: Option<String>,
    /// Where it comes from: a SysML element, a document or a person.
    pub source: Option<String>,
    /// How long its check runs after the warm-up, such as "8h" or "8:00:00".
    pub length: Option<String>,
    /// Its check's warm-up, such as "1d".
    pub warm_up: Option<String>,
    /// Its check's observations, from 1 to 10,000.
    pub observations: Option<u32>,
    /// The agreed line it replaces once accepted, by id.
    pub replaces: Option<String>,
    /// The agreed line it removes once accepted, by id: given alone.
    pub removes: Option<String>,
}

/// One change to a model. Names are instance or class names, and attribute values are written
/// exactly as in a model file, such as `"0:45"` for a time.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    /// Adds an instance at the end of the instances, so runs stay paired with runs before.
    AddInstance {
        name: String,
        class: String,
        position: Option<Position>,
        /// The instances it passes MUs to, connected in this order of exits, each as the last
        /// entrance of its successor.
        successors: Option<Vec<String>>,
        /// Values set on this instance, as in a model file.
        attributes: Option<Map<String, Value>>,
    },
    /// Removes an instance and every connection to and from it. The instances after it move up,
    /// so runs before and after aren't paired any more.
    RemoveInstance { name: String },
    /// Renames an instance and every connection naming it.
    RenameInstance { name: String, to: String },
    /// Moves an instance to a new position.
    MoveInstance { name: String, position: Position },
    /// Makes an instance one of another class. The values set on it stay.
    SetClass { name: String, class: String },
    /// Adds a copy of an instance at the end, with its class and the values set on it, at
    /// `position` or the original's, with no connections.
    DuplicateInstance { name: String, to: String, position: Option<Position> },
    /// Connects `from` to `to`: as `from`'s exit `exit` (1 first, the order MUs are offered on) or
    /// its last, and as `to`'s entrance `entrance` or its last. The other connections at both ends
    /// move up to make room.
    Connect {
        from: String,
        to: String,
        exit: Option<u64>,
        entrance: Option<u64>,
        /// What the connection is, such as "via the lift".
        description: Option<String>,
        /// The side of `from` it leaves by, `front`, `back`, `left` or `right`: given when `from`
        /// is a cross conveyor, and only then.
        from_side: Option<String>,
        /// The side of `to` it comes in by: given when `to` is a cross conveyor, and only then.
        to_side: Option<String>,
    },
    /// Removes the connection from `from` to `to`. The other connections at both ends close up.
    Disconnect { from: String, to: String },
    /// Moves the connection from `from` to `to` to exit `exit` of `from` or entrance `entrance` of
    /// `to`, the others moving to make room, or sets its description, which `""` removes, or the
    /// side of a cross conveyor at either end it leaves or comes in by.
    SetConnection {
        from: String,
        to: String,
        exit: Option<u64>,
        entrance: Option<u64>,
        description: Option<String>,
        from_side: Option<String>,
        to_side: Option<String>,
    },
    /// Adds a class derived from `parent`, a built-in or another class.
    AddClass {
        name: String,
        parent: String,
        /// Values the class changes from its parent, as in a model file.
        attributes: Option<Map<String, Value>>,
    },
    /// Removes a class. Refused while classes derive from it or instances are of it, listing
    /// them, unless `delete_dependents` is true, which removes them all with their connections.
    /// On a built-in class's name it removes only this model's own values for it, so the
    /// built-in's defaults hold again, and nothing depending on it goes.
    RemoveClass {
        name: String,
        #[serde(default)]
        delete_dependents: bool,
    },
    /// Renames a class and every reference to it.
    RenameClass { name: String, to: String },
    /// Makes a class derive from another parent.
    SetParent { name: String, parent: String },
    /// Adds a copy of a class, with its parent and values, under a new name, not linked to it.
    /// Its derived classes and instances aren't copied.
    DuplicateClass { name: String, to: String },
    /// Adds an empty folder for the model's own classes (ADR 0040), by its path. A class in a
    /// folder names it already, so this keeps one nothing is in. The window's, and out of the
    /// schema: ADR 0041's `add_folder` is to give it to agents.
    #[schemars(skip)]
    AddFolder { folder: String },
    /// Removes a folder of the model's own that nothing is in, by its path, as `add_folder`.
    #[schemars(skip)]
    RemoveFolder { folder: String },
    /// Renames a folder of the model's own to another path, with every class and folder in it, so
    /// moving it is renaming it, as `add_folder`.
    #[schemars(skip)]
    RenameFolder { folder: String, to: String },
    /// Copies a class of a library the model uses into the model, unlinked, at its path in the
    /// library, with the classes of that library it derives from. The window's, as `add_folder`.
    #[schemars(skip)]
    CopyLibraryClass { name: String },
    /// Renames a class, or a folder with everything in it, whichever `name` is (spec issue 353,
    /// PR E4: `rename_class`). A class and a folder never share a path. Out of the schema, as
    /// the three below: the new operations make them.
    #[schemars(skip)]
    RenamePath { name: String, to: String },
    /// Removes a class, or a folder: an empty one, or with `delete_dependents` everything in it
    /// and what depends on that (`remove_classes`).
    #[schemars(skip)]
    RemovePath {
        name: String,
        #[serde(default)]
        delete_dependents: bool,
    },
    /// Moves a class or a folder into `folder`, `""` the root, keeping its own name
    /// (`move_to_folder`).
    #[schemars(skip)]
    MoveToFolder { name: String, folder: String },
    /// Adds `name`, a copy of the class `copy_of`: the model's own, with its parent and values, or
    /// a library's, unlinked, with the classes of that library it derives from (`add_classes`).
    #[schemars(skip)]
    CopyClass { name: String, copy_of: String },
    /// Sets an attribute on an instance or class, which cuts its inheritance of it.
    /// `on_change.failed`: one row.
    SetAttribute { target: Target, attribute: String, value: Value },
    /// Removes an attribute set on an instance or class, so it inherits it again.
    RestoreInheritance { target: Target, attribute: String },
    /// Sets the model's own description, or removes it if left out.
    SetModelDescription { description: Option<String> },
    /// For the user only: gives an instance another stream, which ends pairing with every earlier
    /// run of it. Not advised: crabsim gives each instance its stream when it's placed.
    SetStream { name: String, stream: u64 },
    /// For the user only: adds an expectation (ADR 0030) after the others, agreed at once: one
    /// line crabsim judges on its own after every run, such as `every Press.working_share since
    /// start >= 60%` or `Buffer.mus always <= 20`. list_figures gives the figures with their units
    /// and scopes. `id` is left out for the first free of `e1`, `e2` and so on. `stage` is
    /// `verification`, the default, or `validation`. `length`, `warm_up` and `observations` are for
    /// a check that must run otherwise than its stage's. An agent proposes lines as a request's
    /// drafts instead.
    AddExpectation {
        id: Option<String>,
        text: String,
        stage: Option<String>,
        /// What it takes for granted, such as "two shifts a day".
        assumptions: Option<String>,
        /// Where it comes from: a SysML element, a document or a person.
        source: Option<String>,
        /// How long its check runs after the warm-up, such as "8h" or "8:00:00".
        length: Option<String>,
        /// Its check's warm-up, such as "1d".
        warm_up: Option<String>,
        /// Its check's observations, from 1 to 10,000.
        observations: Option<u32>,
    },
    /// For the user only: changes what is given of an agreed expectation: its text, stage,
    /// assumptions, source or check settings, `""` removing any but the text. An agent proposes
    /// a change as a request whose draft `replaces` it.
    SetExpectation {
        id: String,
        text: Option<String>,
        stage: Option<String>,
        assumptions: Option<String>,
        source: Option<String>,
        length: Option<String>,
        warm_up: Option<String>,
        /// `0` removes it.
        observations: Option<u32>,
    },
    /// For the user only: removes an agreed expectation. An agent proposes it as a request with a
    /// draft that `removes` it.
    RemoveExpectation { id: String },
    /// Adds a request (ADR 0030), the only way an agent proposes lines: what the user wants, in
    /// `words`, exactly as the user said them, or for your own suggestion its `reason` instead;
    /// your precise `restatement`; and its `drafts`, each a line written as an expectation is,
    /// new, replacing an agreed line it names in `replaces`, or removing one, `removes` alone. `id`
    /// is left out for the first free of `r1`, `r2` and so on. It waits for the user, who accepts
    /// it whole, asks for changes or declines it; accepted, its drafts become agreed expectations
    /// with the same ids. crabsim judges drafts in checks, but no stage rests on them until then.
    /// `publish`: an own module, or your draft of `library`, as its next version.
    /// `use_library`: a library for the model to use, or a later version of one it uses; accepting
    /// it rewrites the model (get_library). `grant`: a library to edit, in its draft, while
    /// you hold the claim. `import_library`: a `.crablib` or folder in the models folder to
    /// install into crabsim.
    AddRequest {
        id: Option<String>,
        words: Option<String>,
        reason: Option<String>,
        restatement: Option<String>,
        drafts: Option<Vec<DraftInput>>,
        publish: Option<PublishInput>,
        use_library: Option<UseLibraryInput>,
        grant: Option<String>,
        import_library: Option<ImportLibraryInput>,
    },
    /// Changes a waiting request's `words`, `reason` or `restatement`, `""` removing the
    /// restatement; giving `words` drops a `reason` and the other way round. Only the agent that
    /// wrote it, or the user, changes it, and only while it waits.
    SetRequest { id: String, words: Option<String>, reason: Option<String>, restatement: Option<String> },
    /// Removes a request. An agent removes only a waiting request of its own the user hasn't
    /// answered yet: an answered one stays as the record. The agreed lines naming it become the
    /// user's own.
    RemoveRequest { id: String },
    /// Adds a draft line to the waiting request `request`, as add_request's `drafts` take it.
    AddDraft {
        request: String,
        id: Option<String>,
        text: Option<String>,
        stage: Option<String>,
        assumptions: Option<String>,
        source: Option<String>,
        length: Option<String>,
        warm_up: Option<String>,
        observations: Option<u32>,
        replaces: Option<String>,
        removes: Option<String>,
    },
    /// Changes what is given of a draft of the waiting request `request`, known by its `id`, or
    /// for a removal by the line it removes: its text, stage, assumptions, source, check settings
    /// or the agreed line it `replaces`, `""` removing any but the text. Only the agent that wrote
    /// the request, or the user, changes it. The user's change is noted in the request's thread,
    /// so the agent learns of it, and a batch of only the user's changes to drafts goes through
    /// the claim of the agent holding the file, as an answer does, without refusing the agent's
    /// next change.
    SetDraft {
        request: String,
        id: String,
        text: Option<String>,
        stage: Option<String>,
        assumptions: Option<String>,
        source: Option<String>,
        length: Option<String>,
        warm_up: Option<String>,
        /// `0` removes it.
        observations: Option<u32>,
        replaces: Option<String>,
        /// The draft's text as you read it: the batch is refused as a conflict if it reads
        /// otherwise now, such as when its agent revised it since.
        was: Option<String>,
    },
    /// Removes a draft of the waiting request `request`, known by its `id`, or for a removal by
    /// the line it removes. `was` is as for set_draft.
    RemoveDraft { request: String, id: String, was: Option<String> },
    /// Sets how a stage's checks run: `stage` is `verification` or `validation`, and each of
    /// `length`, `warm_up` and `observations` given replaces the stage's, `""` or `0` going back
    /// to the default (a day, no warm-up, 1 observation for verification and 10 for validation).
    /// An agent may not change how an accepted expectation is checked.
    SetStageSettings { stage: String, length: Option<String>, warm_up: Option<String>, observations: Option<u32> },
}

impl Change {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Change::AddInstance { .. } => "add_instance",
            Change::RemoveInstance { .. } => "remove_instance",
            Change::RenameInstance { .. } => "rename_instance",
            Change::MoveInstance { .. } => "move_instance",
            Change::SetClass { .. } => "set_class",
            Change::DuplicateInstance { .. } => "duplicate_instance",
            Change::Connect { .. } => "connect",
            Change::Disconnect { .. } => "disconnect",
            Change::SetConnection { .. } => "set_connection",
            Change::AddClass { .. } => "add_class",
            Change::RemoveClass { .. } => "remove_class",
            Change::RenameClass { .. } => "rename_class",
            Change::SetParent { .. } => "set_parent",
            Change::DuplicateClass { .. } => "duplicate_class",
            Change::AddFolder { .. } => "add_folder",
            Change::RemoveFolder { .. } => "remove_folder",
            Change::RenameFolder { .. } => "rename_folder",
            Change::CopyLibraryClass { .. } => "copy_library_class",
            Change::RenamePath { .. } => "rename_class",
            Change::RemovePath { .. } => "remove_classes",
            Change::MoveToFolder { .. } => "move_to_folder",
            Change::CopyClass { .. } => "add_classes",
            Change::SetAttribute { .. } => "set_attribute",
            Change::RestoreInheritance { .. } => "restore_inheritance",
            Change::SetModelDescription { .. } => "set_model_description",
            Change::SetStream { .. } => "set_stream",
            Change::AddExpectation { .. } => "add_expectation",
            Change::SetExpectation { .. } => "set_expectation",
            Change::RemoveExpectation { .. } => "remove_expectation",
            Change::AddRequest { .. } => "add_request",
            Change::SetRequest { .. } => "set_request",
            Change::RemoveRequest { .. } => "remove_request",
            Change::AddDraft { .. } => "add_draft",
            Change::SetDraft { .. } => "set_draft",
            Change::RemoveDraft { .. } => "remove_draft",
            Change::SetStageSettings { .. } => "set_stage_settings",
        }
    }
}

/// The longest wording the change history keeps for one batch.
const WORDING_LENGTH: usize = 200;

/// A batch in the command language, its changes joined with `;`, cut short past a length with
/// how many changes it was.
pub(crate) fn worded(changes: &[Change]) -> String {
    shortened(&changes.iter().map(Change::wording).collect::<Vec<_>>().join("; "), changes.len())
}

/// One change of an `edit_model` batch, given as JSON, in the command language as the change
/// history words it, such as `connect Split > Drill`, for front-ends showing what an agent asks to
/// change, such as the chat's permission cards (ADR 0031). A change that isn't one gives why.
pub fn word_change(change: &Value) -> Result<String, String> {
    serde_json::from_value::<Change>(change.clone()).map(|change| change.wording()).map_err(|error| error.to_string())
}

/// `wording`, cut short past the length the history keeps, saying how many changes it was.
pub(crate) fn shortened(wording: &str, changes: usize) -> String {
    if wording.chars().count() <= WORDING_LENGTH {
        return wording.to_string();
    }
    format!("{}… ({changes} changes)", wording.chars().take(WORDING_LENGTH).collect::<String>())
}

impl Change {
    /// The change in the command language, as the change history words it, such as
    /// `connect Split > Drill`. Changes the language has no command for are worded like it.
    pub(crate) fn wording(&self) -> String {
        let place = |position: &Position| format!("{} {}", position.x, position.y);
        let name = |target: &Target| match target {
            Target::Instance(name) | Target::Class(name) => name.clone(),
        };
        match self {
            Change::AddInstance { name, class, position, .. } => match position {
                Some(position) => format!("add {class} as {name} at {}", place(position)),
                None => format!("add {class} as {name}"),
            },
            Change::RemoveInstance { name } => format!("remove {name}"),
            Change::RenameInstance { name, to } => format!("rename {name} to {to}"),
            Change::MoveInstance { name, position } => format!("move {name} to {}", place(position)),
            Change::SetClass { name, class } => format!("set the class of {name} to {class}"),
            Change::DuplicateInstance { name, to, .. } => format!("duplicate {name} as {to}"),
            Change::Connect { from, to, from_side, to_side, .. } => format!("connect {} > {}", at_side(from, from_side), at_side(to, to_side)),
            Change::Disconnect { from, to } => format!("disconnect {from} > {to}"),
            Change::SetConnection { from, to, .. } => format!("set the connection {from} > {to}"),
            Change::AddClass { name, parent, .. } => format!("derive {parent} as {name}"),
            Change::RemoveClass { name, .. } => format!("class remove {name}"),
            Change::RenameClass { name, to } => format!("class rename {name} to {to}"),
            Change::SetParent { name, parent } => format!("set the parent of {name} to {parent}"),
            Change::DuplicateClass { name, to } => format!("class duplicate {name} as {to}"),
            Change::AddFolder { folder } => format!("add the folder {folder}"),
            Change::RemoveFolder { folder } => format!("remove the folder {folder}"),
            Change::RenameFolder { folder, to } => format!("rename the folder {folder} to {to}"),
            Change::CopyLibraryClass { name } => format!("copy {name} into the model"),
            Change::RenamePath { name, to } => format!("class rename {name} to {to}"),
            Change::RemovePath { name, .. } => format!("class remove {name}"),
            Change::MoveToFolder { name, folder } if folder.is_empty() => format!("move {name} to the top"),
            Change::MoveToFolder { name, folder } => format!("move {name} into {folder}"),
            Change::CopyClass { name, copy_of } => format!("class duplicate {copy_of} as {name}"),
            Change::SetAttribute { target, attribute, value } => {
                // An observer's row as the command language writes it: its function, then its
                // `with` as JSON.
                let call = |value: &Value| {
                    let function = value.get("function")?.as_str()?;
                    let with = value.get("with").filter(|with| with.as_object().is_some_and(|with| !with.is_empty()));
                    (value.as_object()?.len() <= 2).then(|| with.map_or_else(|| function.to_string(), |with| format!("{function} {with}")))
                };
                let value = match value.as_str() {
                    Some(text) => text.to_string(),
                    None if observer_row(attribute).ok().flatten().is_some() => call(value).unwrap_or_else(|| value.to_string()),
                    None => value.to_string(),
                };
                format!("set {}.{attribute} {value}", name(target))
            }
            Change::RestoreInheritance { target, attribute } => format!("restore {}.{attribute}", name(target)),
            Change::SetModelDescription { description: Some(description) } => format!("describe the model as {description}"),
            Change::SetModelDescription { description: None } => "remove the model's description".to_string(),
            Change::SetStream { name, stream } => format!("set the stream of {name} to {stream}"),
            Change::AddExpectation { id: Some(id), text, .. } => format!("expect {id}: {text}"),
            Change::AddExpectation { id: None, text, .. } => format!("expect {text}"),
            Change::SetExpectation { id, text: Some(text), .. } => format!("set the expectation {id}: {text}"),
            Change::SetExpectation { id, .. } => format!("set the expectation {id}"),
            Change::RemoveExpectation { id } => format!("remove the expectation {id}"),
            Change::AddRequest { id, words, reason, .. } => {
                let said = words.as_deref().or(reason.as_deref()).unwrap_or_default();
                match id {
                    Some(id) => format!("request {id}: {said}"),
                    None => format!("request {said}"),
                }
            }
            Change::SetRequest { id, .. } => format!("set the request {id}"),
            Change::RemoveRequest { id } => format!("remove the request {id}"),
            Change::AddDraft { request, id, text, removes, .. } => match (id, text, removes) {
                (_, _, Some(removes)) => format!("draft in {request}: remove {removes}"),
                (Some(id), Some(text), _) => format!("draft in {request} {id}: {text}"),
                (_, text, _) => format!("draft in {request}: {}", text.as_deref().unwrap_or_default()),
            },
            Change::SetDraft { request, id, text: Some(text), .. } => format!("set the draft {id} of {request}: {text}"),
            Change::SetDraft { request, id, .. } => format!("set the draft {id} of {request}"),
            Change::RemoveDraft { request, id, .. } => format!("remove the draft {id} of {request}"),
            Change::SetStageSettings { stage, .. } => format!("set the {stage} settings"),
        }
    }
}

/// A module of the model's own code, or without `module` the model's draft of `library`, as the
/// library's next version (ADR 0040): `library` defaults to the module's name.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishInput {
    pub module: Option<String>,
    pub library: Option<String>,
}

/// A library version for the model to use (ADR 0040): `version` defaults to the newest installed.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseLibraryInput {
    pub library: String,
    pub version: Option<u32>,
    /// Where versions of a library meet: by library, a version or "keep" for all.
    pub versions: Option<std::collections::BTreeMap<String, crabsim_model::MeetingChoice>>,
}

// Libraries to import into crabsim from a `.crablib` or a folder in the models folder (ADR 0040),
// with a choice for each version installed already with other files. Plain comments, its schema
// being in add_request's budgeted tool.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportLibraryInput {
    pub file: String,
    /// Each version installed already with other files.
    pub clashes: Option<Vec<crabsim_model::ClashChoice>>,
}

/// A connection, from an instance to its successor.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Connection {
    pub from: String,
    pub to: String,
}

/// What a batch removed beyond what it named.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct AlsoRemoved {
    /// Instances removed with a class.
    pub instances: Vec<String>,
    /// Classes removed with a class they derive from.
    pub classes: Vec<String>,
    /// Connections removed with an instance.
    pub connections: Vec<Connection>,
    /// Instances and classes whose `mu_class` named a removed MU class: they now make the MUs
    /// they inherit.
    pub mu_classes_from: Vec<String>,
}

/// The model's JSON while a batch applies to it.
struct Draft {
    model: Value,
    also: AlsoRemoved,
    /// Classes a copy brought beyond the one named: those a library's class derives from.
    also_added: Vec<String>,
    /// The changes come from the user, who alone may set a stream and change what is agreed.
    user: bool,
    /// The agent making the changes, by the name its harness gave, which a request it adds
    /// names: none for the user.
    agent: Option<String>,
    /// The models folder and the model file's path in it, where a request to publish finds its
    /// module and the library's versions.
    folder: std::path::PathBuf,
    path: String,
    /// Where the libraries a request may propose are installed.
    places: LibraryPlaces,
    /// The classes of the libraries the model uses, by their paths in it, with their library's
    /// name and version: read-only here (ADR 0040).
    library_classes: Vec<LibraryClass>,
    /// The file had problems before the changes: renames go through the model crate's renaming of
    /// a file with problems, which names the lines it couldn't carry them into (ADR 0041).
    with_problems: bool,
    not_renamed: Vec<crabsim_model::NotRenamed>,
    /// The classes renamed, in the order they were, each from its name to its new one.
    renamed: Vec<(String, String)>,
    /// The library whose draft the changes are to (spec issue 353, PR E6): none for a model.
    in_library: Option<String>,
}

type Refusal = String;

/// A library class as a batch knows it: its path, `` library `robots` version 2 ``, and the
/// built-in class at the root of its chain.
pub(crate) type LibraryClass = (String, String, Option<&'static str>);

/// A model's library classes as a batch knows them.
fn library_classes(model: &crabsim_model::Model) -> Vec<LibraryClass> {
    model
        .classes
        .iter()
        .filter_map(|class| {
            let linked = model.library_of(&class.name)?;
            Some((class.name.clone(), format!("library `{}` version {}", linked.library.name, linked.library.version), model.chain(&class.name).map(|(_, built_in)| built_in)))
        })
        .collect()
}

impl Draft {
    /// A request's publish entry: a module of the model's own code, or without `module` the
    /// model's draft of `library` (ADR 0040), of a library the model names; the version is the
    /// library's next, after those published and those other waiting requests here propose.
    fn publish(&self, publish: PublishInput) -> Result<Value, Refusal> {
        let Some(library) = publish.library.clone().or_else(|| publish.module.clone()) else {
            return Err("give the `module` of the model's own code to publish, or the `library` whose draft to publish".to_string());
        };
        if !crabsim_model::is_library_name(&library) {
            return Err(format!("`{library}` isn't a library's name: lowercase letters, digits and `_`, starting with a letter"));
        }
        match &publish.module {
            Some(module) => {
                let own = self.folder.join(crabsim_model::model_code_folder(&self.path)).join(module);
                if !own.join("src").is_dir() {
                    return Err(format!("the model has no module `{module}` of its own to publish: write it with write_code first"));
                }
            }
            None => {
                if !self.folder.join(crate::libraries::draft_folder(&self.path, &library)).join(crabsim_model::LIBRARY_FILE).is_file() {
                    return Err(format!("the model has no draft of library `{library}` to publish: ask for a `grant` to edit it first"));
                }
                if self.model["libraries"].get(&library).is_none() {
                    return Err(format!("the model gets `{library}` only through another library, so publishing its draft isn't possible yet: draft and publish a library the model names in `libraries`"));
                }
            }
        }
        let proposed = self.model["requests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|request| request["state"].as_str().is_none_or(|state| state == "waiting") && request["publish"]["library"] == json!(library))
            .filter_map(|request| request["publish"]["version"].as_u64())
            .max()
            .unwrap_or(0) as u32;
        let version = crate::libraries::known_versions(&self.places, &library).last().copied().unwrap_or(0).max(proposed) + 1;
        let mut entry = json!({ "library": library, "version": version });
        if let Some(module) = publish.module {
            entry["module"] = json!(module);
        }
        Ok(entry)
    }

    /// A request's use_library entry: an installed version, the newest if none is named, later
    /// than any the model uses.
    fn use_library(&self, using: UseLibraryInput) -> Result<Value, Refusal> {
        let library = using.library;
        if library == crate::libraries::BUILT_IN_LIBRARY {
            return Err(format!("`{library}` is crabsim's built-in classes, which every model uses already"));
        }
        if !crabsim_model::is_library_name(&library) {
            return Err(format!("`{library}` isn't a library's name: lowercase letters, digits and `_`, starting with a letter"));
        }
        let installed = crate::libraries::installed_versions(&self.places, &library);
        let Some(version) = using.version.or_else(|| installed.last().copied()) else {
            return Err(format!("no version of library `{library}` is installed: ask your user to add it"));
        };
        if !installed.contains(&version) {
            return Err(format!("library `{library}` has no version {version} installed: its installed versions are {}", crate::libraries::listed(&installed)));
        }
        // An entry is a version, or an object with the version and the versions kept or used.
        let entry = &self.model["libraries"][&library];
        let used = entry.as_u64().or_else(|| entry["version"].as_u64());
        match used {
            Some(used) if used == u64::from(version) => return Err(format!("the model uses `{library}` version {version} already")),
            Some(used) if used > u64::from(version) => return Err(format!("the model uses `{library}` version {used}: a request moves only to a later version")),
            _ => {}
        }
        let using = crabsim_model::UseLibrary { library, version, versions: using.versions.unwrap_or_default() };
        // Where versions of a library would meet unanswered, the request couldn't be accepted:
        // the agent chooses first (spec issue 339, PR A3). A model that can't be read now is
        // tried when the user accepts.
        if let Ok(mut model) = crabsim_model::load_with_libraries(&self.model.to_string(), &self.places) {
            let tried = match used {
                Some(_) => model.upgrade(&using.library, version, &using.answers(), &self.places),
                None => model.use_library(&using.library, version, &using.answers(), &self.places),
            };
            if let Err(crabsim_model::LibraryRefused::Meetings(meetings)) = tried {
                return Err(crate::libraries::meetings_words(&meetings, "answer them in the use_library entry's `versions`"));
            }
        }
        Ok(serde_json::to_value(&using).expect("a use_library entry is JSON"))
    }

    /// A request's import_library entry: a `.crablib` or folder in the models folder that can be
    /// imported, with every clash answered.
    fn import_library(&self, import: ImportLibraryInput) -> Result<Value, Refusal> {
        let source = crate::crablib::in_models_folder(&self.folder, &import.file)?;
        let installed = self.places.installed.first().cloned().unwrap_or_default();
        let clashes = import.clashes.unwrap_or_default();
        let bundle = crate::crablib::open(&source, &self.folder.join(crate::folder::CRABSIM_FOLDER), &self.places).map_err(|error| error.message)?;
        let planned = crate::crablib::plan(&bundle, &installed, &self.places, &clashes).map_err(|error| error.message)?;
        if let Some(said) = crate::crablib::unanswered(&planned, "answer each in the entry's `clashes`") {
            return Err(said);
        }
        Ok(serde_json::to_value(crabsim_model::ImportLibrary { file: import.file, clashes }).expect("an import_library entry is JSON"))
    }

    /// A request's grant entry: an agent's, for a library the model uses at the version it names.
    fn grant(&self, library: String) -> Result<Value, Refusal> {
        if self.user {
            return Err("the user edits a library's draft without a grant: a grant is an agent's to ask".to_string());
        }
        if library == crate::libraries::BUILT_IN_LIBRARY {
            return Err(format!("`{library}` is crabsim's built-in classes, which no one edits"));
        }
        let (model, _) = crabsim_model::load_with_libraries_what_can_be_read(&self.model.to_string(), &self.places);
        if !model.linked.iter().any(|linked| linked.name_in_model == library) {
            let used: Vec<String> = model.linked.iter().map(|linked| format!("`{}`", linked.name_in_model)).collect();
            let used = if used.is_empty() { "none".to_string() } else { used.join(", ") };
            return Err(format!("the model uses no library `{library}`, so it has no draft of it to edit: it uses {used}"));
        }
        Ok(json!({ "library": library }))
    }

    fn instances(&mut self) -> &mut Vec<Value> {
        self.model["instances"].as_array_mut().expect("a loaded model has instances")
    }

    /// Every work plan step, detour and cross conveyor exit that names `name`, an instance or a
    /// class, names `to` instead (ADR 0025), so a rename keeps where MUs go.
    fn rename_destination(&mut self, name: &str, to: &str) {
        // Only what is there is touched: indexing a missing key mutably would add it.
        let rename_steps = |plan: Option<&mut Value>| {
            for step in plan.and_then(Value::as_array_mut).into_iter().flatten() {
                if step.get("at").is_some_and(|at| at == name) {
                    step["at"] = json!(to);
                }
            }
        };
        let rename = |owner: &mut Value| {
            let Some(attributes) = owner.get_mut("attributes").and_then(Value::as_object_mut) else { return };
            if attributes.get("detour").is_some_and(|detour| detour == name) {
                attributes.insert("detour".into(), json!(to));
            }
            rename_steps(attributes.get_mut("work_plan"));
            rename_steps(attributes.get_mut("mu_values").and_then(|values| values.get_mut("work_plan")));
            for names in attributes.get_mut("exits").and_then(Value::as_object_mut).into_iter().flat_map(|exits| exits.values_mut()) {
                for listed in names.as_array_mut().into_iter().flatten() {
                    if listed == name {
                        *listed = json!(to);
                    }
                }
            }
        };
        self.instances().iter_mut().for_each(rename);
        self.classes().iter_mut().for_each(rename);
    }

    fn expectations(&mut self) -> &mut Vec<Value> {
        let fields = self.model.as_object_mut().expect("a model is an object");
        fields.entry("expectations").or_insert_with(|| json!([])).as_array_mut().expect("expectations are a list")
    }

    /// The expectation `id`, by its place in the list.
    fn expectation(&mut self, id: &str) -> Result<usize, Refusal> {
        let ids: Vec<String> = self.expectations().iter().filter_map(|expectation| expectation["id"].as_str().map(str::to_owned)).collect();
        ids.iter().position(|found| found == id).ok_or_else(|| {
            if ids.is_empty() { format!("there is no expectation `{id}`: the model has none") } else { format!("there is no expectation `{id}`: there are {}", ids.join(", ")) }
        })
    }

    fn requests(&mut self) -> &mut Vec<Value> {
        let fields = self.model.as_object_mut().expect("a model is an object");
        fields.entry("requests").or_insert_with(|| json!([])).as_array_mut().expect("requests are a list")
    }

    /// The request `id`, by its place in the list.
    fn request(&mut self, id: &str) -> Result<usize, Refusal> {
        let ids: Vec<String> = self.requests().iter().filter_map(|request| request["id"].as_str().map(str::to_owned)).collect();
        ids.iter().position(|found| found == id).ok_or_else(|| {
            if ids.is_empty() { format!("there is no request `{id}`: the model has none") } else { format!("there is no request `{id}`: there are {}", ids.join(", ")) }
        })
    }

    /// Refused for an agent: the agreed lines are the user's to change.
    fn agreed_by_user(&self, what: &str) -> Result<(), Refusal> {
        if self.user {
            return Ok(());
        }
        Err(format!(
            "an agent doesn't {what} an agreed expectation: propose it as a request (add_request) with your reason, whose drafts add a line, replace one by naming it in `replaces`, or remove one with `removes`, and ask the user to answer it"
        ))
    }

    /// The waiting request `id`, by its place in the list, which the caller may revise: the
    /// user any, an agent only its own.
    fn revisable(&mut self, id: &str) -> Result<usize, Refusal> {
        let index = self.request(id)?;
        let request = &self.requests()[index];
        let state = request["state"].as_str().unwrap_or("waiting").to_string();
        let author = request["agent"].as_str().map(str::to_owned);
        match state.as_str() {
            "accepted" => return Err(format!("`{id}` is accepted, and stays as the record of its lines: propose a change as a new request")),
            "declined" => return Err(format!("the user declined `{id}`, which isn't revised: write a new request if you have a new proposal, saying what changed")),
            _ => {}
        }
        if let (Some(me), Some(author)) = (&self.agent, &author)
            && me != author
        {
            return Err(format!("`{id}` is {author}'s request: only the agent that wrote it revises it, so propose yours as a request of your own"));
        }
        Ok(index)
    }

    /// Every id a line has or had: the agreed lines' and every request's drafts', for a new id.
    fn line_ids(&mut self) -> Vec<String> {
        let mut ids: Vec<String> = self.expectations().iter().filter_map(|expectation| expectation["id"].as_str().map(str::to_owned)).collect();
        for request in self.requests().iter() {
            ids.extend(request["drafts"].as_array().into_iter().flatten().filter_map(|draft| draft["id"].as_str().map(str::to_owned)));
        }
        ids
    }

    /// A draft as the file writes it, given a free id if it has none.
    fn draft_json(&mut self, input: DraftInput) -> Result<Value, Refusal> {
        if let Some(removes) = input.removes {
            if input.id.is_some() || input.text.is_some() || input.replaces.is_some() || input.stage.is_some() || input.assumptions.is_some() || input.source.is_some() || input.length.is_some() || input.warm_up.is_some() || input.observations.is_some() {
                return Err("a draft that removes a line gives `removes` alone: to change the line instead, give its new `text` with `replaces`".to_string());
            }
            return Ok(json!({ "removes": removes }));
        }
        let Some(text) = input.text else {
            return Err("a draft gives its line's `text`, or `removes` alone to remove an agreed line".to_string());
        };
        let id = match input.id {
            Some(id) => id,
            None => {
                let ids = self.line_ids();
                (1..).map(|n| format!("e{n}")).find(|id| !ids.contains(id)).expect("a free id")
            }
        };
        let mut draft = json!({ "id": id, "text": text });
        for (key, value) in [("stage", input.stage), ("assumptions", input.assumptions), ("source", input.source), ("length", input.length), ("warm_up", input.warm_up), ("replaces", input.replaces)] {
            if let Some(value) = value {
                draft[key] = json!(value);
            }
        }
        if let Some(observations) = input.observations {
            draft["observations"] = json!(observations);
        }
        Ok(draft)
    }

    /// The drafts of the request at `index`, made if it has none.
    fn drafts(&mut self, index: usize) -> &mut Vec<Value> {
        let fields = self.requests()[index].as_object_mut().expect("a request is an object");
        fields.entry("drafts").or_insert_with(|| json!([])).as_array_mut().expect("drafts are a list")
    }

    /// The draft `id` of the request at `index`, known by its line's id or the line it removes.
    fn draft_at(&mut self, index: usize, id: &str) -> Result<usize, Refusal> {
        let request = self.requests()[index]["id"].as_str().unwrap_or_default().to_string();
        let drafts = self.drafts(index);
        drafts
            .iter()
            .position(|draft| draft["id"] == id || (draft.get("id").is_none() && draft["removes"] == id))
            .ok_or_else(|| {
                let known: Vec<String> = drafts.iter().filter_map(|draft| draft["id"].as_str().or(draft["removes"].as_str()).map(str::to_owned)).collect();
                if known.is_empty() { format!("`{request}` has no drafts") } else { format!("`{request}` has no draft `{id}`: there are {}", known.join(", ")) }
            })
    }

    /// Renames an instance, or with `class` a class, in the lines naming it, agreed and drafts
    /// of waiting requests alike, as their subject or among the classes or steps they list, so a
    /// rename never breaks one. An answered request's drafts are its record, kept as they were. A
    /// line that doesn't read is left for the model's own check.
    fn rename_in_expectations(&mut self, name: &str, to: &str, class: bool) {
        // A line naming a class with no `every` or `mean` is about an MU class (ADR 0036), unless an
        // instance has the name, which the line is then about.
        let mu_class = class && !self.instances().iter().any(|instance| instance["name"] == name);
        let rename = |line: &mut Value| {
            let Some(check) = line["text"].as_str().and_then(|text| crabsim_model::expect::Check::parse(text).ok()) else { return };
            let renamed = check.renamed(name, to, class);
            let renamed = match (mu_class, renamed) {
                (true, Some(renamed)) => Some(renamed.renamed_mu_class(name, to).unwrap_or(renamed)),
                (true, None) => check.renamed_mu_class(name, to),
                (false, renamed) => renamed,
            };
            if let Some(renamed) = renamed {
                line["text"] = json!(renamed.text());
            }
        };
        self.expectations().iter_mut().for_each(rename);
        for request in self.requests().iter_mut().filter(|request| request.get("state").is_none()) {
            for draft in request.get_mut("drafts").and_then(Value::as_array_mut).into_iter().flatten() {
                if draft.get("text").is_some() {
                    rename(draft);
                }
            }
        }
    }

    /// Renames an instance, or with `class` a class, in every rule line naming it (ADR 0030),
    /// distributions' and process times': a destination or a step is either, so it is renamed
    /// both ways. A line that doesn't read is left for
    /// the model's own check.
    fn rename_in_rules(&mut self, name: &str, to: &str, class: bool) {
        let rename = |owner: &mut Value| {
            if let Some(lines) = owner.pointer_mut("/attributes/distribution/rules").and_then(Value::as_array_mut) {
                for line in lines.iter_mut() {
                    let Some(read) = line.as_str().and_then(|text| crabsim_model::rules::Line::parse(text).ok()) else { continue };
                    if let Some(renamed) = read.renamed(name, to, class) {
                        *line = json!(renamed.text());
                    }
                }
            }
            // A Station's process time by MU, the same way.
            if let Some(lines) = owner.pointer_mut("/attributes/process_time/rules").and_then(Value::as_array_mut) {
                for line in lines.iter_mut() {
                    let Some(read) = line.as_str().and_then(|text| crabsim_model::rules::TimeLine::parse(text).ok()) else { continue };
                    if let Some(renamed) = read.renamed(name, to, class) {
                        *line = json!(renamed.text());
                    }
                }
            }
        };
        self.instances().iter_mut().for_each(rename);
        self.classes().iter_mut().for_each(rename);
    }

    fn classes(&mut self) -> &mut Vec<Value> {
        let fields = self.model.as_object_mut().expect("a model is an object");
        fields.entry("classes").or_insert_with(|| json!([])).as_array_mut().expect("classes are a list")
    }

    fn instance(&mut self, name: &str) -> Result<usize, Refusal> {
        self.instances().iter().position(|instance| instance["name"] == name).ok_or_else(|| format!("no instance is called `{name}`"))
    }

    /// The class called `name`, which mustn't be a built-in class: those keep their names and
    /// parents, and only their values change, through `Target::Class`.
    fn class(&mut self, name: &str) -> Result<usize, Refusal> {
        if BUILT_IN_CLASSES.contains(&name) {
            return Err(format!("`{name}` is a built-in class, which keeps its name and parent: only its values can change for this model"));
        }
        if let Some((_, library, _)) = self.library_classes.iter().find(|(class, _, _)| class == name) {
            if self.in_library.is_some() {
                return Err(format!("`{name}` is a class of {library}, which this library builds on and can't change"));
            }
            // A class of a library the model uses at its own version, not a kept one, changes in
            // the model's draft of it (spec issue 353, PR E6).
            let draft = match name.split_once(crabsim_model::PATH_SEPARATOR) {
                Some((in_model, path)) if crabsim_model::is_library_name(in_model) => format!(", or change it in the model's draft of the library: give `library` `{in_model}` and its path there, `{path}`"),
                _ => String::new(),
            };
            return Err(format!("`{name}` is a class of {library}, which a model can't change: add a class of the model's own with `{name}` as its parent and change that{draft}"));
        }
        self.classes().iter().position(|class| class["name"] == name).ok_or_else(|| format!("no class is called `{name}`"))
    }

    /// This model's own values for the built-in class `name`, if it has set any.
    fn refinement(&mut self, name: &str) -> Option<usize> {
        self.classes().iter().position(|class| class["name"] == name)
    }

    fn class_exists(&mut self, name: &str) -> Result<(), Refusal> {
        if BUILT_IN_CLASSES.contains(&name) || self.classes().iter().any(|class| class["name"] == name) || self.library_classes.iter().any(|(class, _, _)| class == name) {
            Ok(())
        } else {
            Err(format!("no class is called `{name}`"))
        }
    }

    /// The folders the file keeps while nothing is in them.
    fn kept_folders(&mut self) -> &mut Vec<Value> {
        let fields = self.model.as_object_mut().expect("a model is an object");
        fields.entry("folders").or_insert_with(|| json!([])).as_array_mut().expect("folders are a list")
    }

    /// Keeps the folder `path` was in, though it may have been all that named it.
    fn keep_folder_of(&mut self, path: &str) {
        if let Some(above) = crabsim_model::folder_of(path) {
            self.kept_folders().push(json!(above));
        }
    }

    /// Every folder of the model's own: those its classes and kept folders name, and those above.
    fn folders(&mut self) -> std::collections::BTreeSet<String> {
        let kept: Vec<String> = self.kept_folders().iter().filter_map(Value::as_str).map(str::to_string).collect();
        let mut folders: std::collections::BTreeSet<String> = kept.iter().cloned().collect();
        for path in self.classes().iter().filter_map(|class| class["name"].as_str()).map(str::to_string).chain(kept) {
            folders.extend(path.match_indices(crabsim_model::PATH_SEPARATOR).map(|(at, _)| path[..at].to_string()));
        }
        folders
    }

    fn new_instance_name(&mut self, name: &str) -> Result<(), Refusal> {
        if self.instances().iter().any(|instance| instance["name"] == name) {
            return Err(format!("an instance is already called `{name}`"));
        }
        Ok(())
    }

    fn new_class_name(&mut self, name: &str) -> Result<(), Refusal> {
        if BUILT_IN_CLASSES.contains(&name) {
            return Err(format!("`{name}` is a built-in class"));
        }
        if self.classes().iter().any(|class| class["name"] == name) {
            return Err(format!("a class is already called `{name}`"));
        }
        Ok(())
    }

    fn connections(&mut self) -> &mut Vec<Value> {
        let fields = self.model.as_object_mut().expect("a model is an object");
        fields.entry("connections").or_insert_with(|| json!([])).as_array_mut().expect("connections are a list")
    }

    /// The connection from `from` to `to`, by its place in the list.
    fn connection(&mut self, from: &str, to: &str) -> Result<usize, Refusal> {
        self.connections()
            .iter()
            .position(|connection| connection["from"] == from && connection["to"] == to)
            .ok_or_else(|| format!("`{from}` isn't connected to `{to}`"))
    }

    /// The connections whose `end` (`from` or `to`) is `name`, by place in the list, in the order
    /// of `field` (`exit` or `entrance`), leaving out `except`.
    fn ordered(&mut self, end: &str, name: &str, field: &str, except: Option<usize>) -> Vec<usize> {
        let connections = self.connections();
        let mut order: Vec<usize> =
            (0..connections.len()).filter(|&index| Some(index) != except && connections[index][end] == name).collect();
        order.sort_by_key(|&index| connections[index][field].as_u64().unwrap_or(u64::MAX));
        order
    }

    /// Numbers these connections' `field` 1 to n, in this order.
    fn number(&mut self, order: &[usize], field: &str) {
        for (place, &index) in order.iter().enumerate() {
            self.connections()[index][field] = json!(place + 1);
        }
    }

    /// Checks that `place` can be the `field` of a connection joining the others whose `end` is
    /// `name`, `moving` being the connection itself if it is already there.
    fn check_place(&mut self, end: &str, name: &str, field: &str, place: Option<u64>, moving: Option<usize>) -> Result<(), Refusal> {
        let count = self.ordered(end, name, field, moving).len() as u64 + 1;
        match place {
            Some(place) if place < 1 || place > count => {
                let way = if end == "from" { "out" } else { "in" };
                let others = count - 1;
                let plural = if others == 1 { "" } else { "s" };
                let range = if count == 1 { "only be 1".to_string() } else { format!("be 1 to {count}") };
                Err(format!("`{name}` has {others} other connection{plural} {way}, so its {field} can {range}, not {place}"))
            }
            _ => Ok(()),
        }
    }

    /// Puts the connection at `index` at `place` among those whose `end` is `name`, or last, and
    /// numbers them all again. The place must have passed `check_place`.
    fn place(&mut self, index: usize, end: &str, name: &str, field: &str, place: Option<u64>) {
        let mut order = self.ordered(end, name, field, Some(index));
        let at = place.map_or(order.len(), |place| place as usize - 1);
        order.insert(at, index);
        self.number(&order, field);
    }

    /// Connects `from` to `to`, checking both names and both places first, so a refusal changes
    /// nothing.
    #[allow(clippy::too_many_arguments)]
    fn connect(&mut self, from: &str, to: &str, exit: Option<u64>, entrance: Option<u64>, description: Option<String>, from_side: Option<String>, to_side: Option<String>) -> Result<(), Refusal> {
        self.instance(from)?;
        self.instance(to)?;
        if self.connection(from, to).is_ok() {
            return Err(format!("`{from}` is already connected to `{to}`"));
        }
        // What can never be right is refused for everyone, saved by no one as a problem: in the
        // model file's own words (Marcus, 2026-12-22, on #353).
        if from == to {
            return Err("an object can't be its own successor".to_string());
        }
        if self.built_in_of(to) == Some("Source") {
            return Err(format!("`{to}` is a Source, which creates MUs and can't take any in"));
        }
        if self.built_in_of(from) == Some("Drain") {
            return Err(format!("`{from}` is a Drain, which takes MUs out of the model, so no connection can leave it"));
        }
        self.check_place("from", from, "exit", exit, None)?;
        self.check_place("to", to, "entrance", entrance, None)?;
        let mut connection = json!({ "from": from, "to": to, "exit": 0, "entrance": 0 });
        if let Some(description) = description.filter(|description| !description.is_empty()) {
            connection["description"] = json!(description);
        }
        for (key, side) in [("from_side", from_side), ("to_side", to_side)] {
            if let Some(side) = side.filter(|side| !side.is_empty()) {
                connection[key] = json!(side);
            }
        }
        self.connections().push(connection);
        let index = self.connections().len() - 1;
        self.place(index, "from", from, "exit", exit);
        self.place(index, "to", to, "entrance", entrance);
        Ok(())
    }

    /// The built-in class at the root of the instance `name`'s chain, through the model's classes as
    /// the batch has changed them and the library classes it uses, if it can be told.
    fn built_in_of(&self, name: &str) -> Option<&'static str> {
        let instance = self.model["instances"].as_array()?.iter().find(|instance| instance["name"] == name)?;
        let mut class = instance["class"].as_str()?.to_string();
        for _ in 0..=self.model["classes"].as_array().map_or(0, Vec::len) {
            if let Some(built_in) = crabsim_model::BUILT_IN_CLASSES.iter().find(|built_in| **built_in == class) {
                return Some(built_in);
            }
            if let Some((_, _, built_in)) = self.library_classes.iter().find(|(path, _, _)| *path == class) {
                return *built_in;
            }
            class = self.model["classes"].as_array()?.iter().find(|found| found["name"] == class.as_str())?["parent"].as_str()?.to_string();
        }
        None
    }

    /// Removes the connection at `index`, closing up the exits and entrances at both its ends.
    fn disconnect(&mut self, index: usize) -> Connection {
        let from = self.connections()[index]["from"].as_str().unwrap_or_default().to_string();
        let to = self.connections()[index]["to"].as_str().unwrap_or_default().to_string();
        let exits = self.ordered("from", &from, "exit", Some(index));
        self.number(&exits, "exit");
        let entrances = self.ordered("to", &to, "entrance", Some(index));
        self.number(&entrances, "entrance");
        self.connections().remove(index);
        Connection { from, to }
    }

    /// The attributes of `target`, made if there are none yet.
    fn attributes(&mut self, target: &Target) -> Result<(&mut Map<String, Value>, String), Refusal> {
        let (owner, what) = match target {
            Target::Instance(name) => {
                let index = self.instance(name)?;
                (&mut self.instances()[index], format!("instance `{name}`"))
            }
            Target::Class(name) if BUILT_IN_CLASSES.contains(&name.as_str()) => {
                let index = match self.refinement(name) {
                    Some(index) => index,
                    None => {
                        self.classes().push(json!({ "name": name }));
                        self.classes().len() - 1
                    }
                };
                (&mut self.classes()[index], format!("this model's class `{name}`"))
            }
            Target::Class(name) => {
                let index = self.class(name)?;
                (&mut self.classes()[index], format!("class `{name}`"))
            }
        };
        let fields = owner.as_object_mut().expect("an owner is an object");
        let attributes = fields.entry("attributes").or_insert_with(|| json!({})).as_object_mut().ok_or("its attributes aren't an object")?;
        Ok((attributes, what))
    }

    /// Removes the instance at `index` and every connection to and from it, in the order of the
    /// list, closing up the exits and entrances of the instances they joined it to.
    fn remove_instance(&mut self, index: usize) {
        let removed = self.instances().remove(index);
        let name = removed["name"].as_str().unwrap_or_default().to_string();
        while let Some(at) = self.connections().iter().position(|connection| connection["from"] == name || connection["to"] == name) {
            let connection = self.disconnect(at);
            self.also.connections.push(connection);
        }
    }

    /// The classes deriving from `name` through any depth, in file order.
    fn derived_from(&mut self, name: &str) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        loop {
            let more: Vec<String> = self
                .classes()
                .iter()
                .filter(|class| {
                    let parent = class["parent"].as_str().unwrap_or_default();
                    (parent == name || found.iter().any(|f| f == parent)) && !found.iter().any(|f| *f == class["name"])
                })
                .map(|class| class["name"].as_str().unwrap_or_default().to_string())
                .collect();
            if more.is_empty() {
                break;
            }
            found.extend(more);
        }
        let order: Vec<String> = self.classes().iter().map(|class| class["name"].as_str().unwrap_or_default().to_string()).collect();
        found.sort_by_key(|name| order.iter().position(|o| o == name));
        found
    }

    /// The instances and classes, in file order, whose own `mu_class` names one of `family`.
    fn making_mus_of(&mut self, family: &[String]) -> Vec<String> {
        let names_one = |owner: &Value| owner["attributes"]["mu_class"].as_str().is_some_and(|class| family.iter().any(|name| name == class));
        let instances: Vec<String> = self.instances().iter().filter(|owner| names_one(owner)).map(|owner| owner["name"].as_str().unwrap_or_default().to_string()).collect();
        let classes = self
            .classes()
            .iter()
            .filter(|class| names_one(class) && !family.iter().any(|name| class["name"] == name.as_str()))
            .map(|class| class["name"].as_str().unwrap_or_default().to_string());
        instances.into_iter().chain(classes).collect()
    }

    /// Before the class `name` goes: refused, listing them, if classes derive from it,
    /// instances are of it or of one of those, or something makes MUs of them, unless
    /// `delete_dependents`, which removes those instances with their connections and the MU
    /// classes named. Gives the classes deriving from it, still to be removed.
    fn remove_dependents(&mut self, name: &str, delete_dependents: bool) -> Result<Vec<String>, Refusal> {
        let derived = self.derived_from(name);
        let mut family = derived.clone();
        family.push(name.to_string());
        let instances: Vec<String> = self
            .instances()
            .iter()
            .filter(|instance| family.iter().any(|class| instance["class"] == class.as_str()))
            .map(|instance| instance["name"].as_str().unwrap_or_default().to_string())
            .collect();
        let making = self.making_mus_of(&family);
        if !delete_dependents && !(derived.is_empty() && instances.is_empty() && making.is_empty()) {
            let list = |names: &[String]| names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
            let mut what = Vec::new();
            if !derived.is_empty() {
                what.push(format!("the classes {} derive from it", list(&derived)));
            }
            if !instances.is_empty() {
                what.push(format!("the instances {} are of it or of a class derived from it, with their connections", list(&instances)));
            }
            if !making.is_empty() {
                let verb = if making.len() == 1 { "makes" } else { "make" };
                what.push(format!("{} {verb} MUs of it or of a class derived from it, and would make the MUs they inherit", list(&making)));
            }
            return Err(format!("{} depend on `{name}`: removing it would remove them too. Give `delete_dependents: true` to remove them all, or change them first", what.join(", and ")));
        }
        for instance in &instances {
            let at = self.instance(instance)?;
            self.remove_instance(at);
        }
        self.also.instances.extend(instances);
        let unset = |owner: &mut Value| {
            let names_one = owner["attributes"]["mu_class"].as_str().is_some_and(|class| family.iter().any(|name| name == class));
            if names_one && let Some(attributes) = owner["attributes"].as_object_mut() {
                attributes.remove("mu_class");
            }
        };
        self.instances().iter_mut().for_each(unset);
        self.classes().iter_mut().for_each(unset);
        self.also.mu_classes_from.extend(making);
        Ok(derived)
    }

    fn apply(&mut self, change: Change) -> Result<(), Refusal> {
        match change {
            Change::AddInstance { name, class, position, successors, attributes } => {
                self.new_instance_name(&name)?;
                self.class_exists(&class)?;
                let successors = successors.unwrap_or_default();
                for successor in &successors {
                    if *successor != name {
                        self.instance(successor)?;
                    }
                }
                let mut instance = json!({ "name": name, "class": class });
                if let Some(position) = position {
                    instance["position"] = position.to_json();
                }
                if let Some(attributes) = attributes {
                    instance["attributes"] = Value::Object(attributes);
                }
                self.instances().push(instance);
                // Repeats and a connection to itself are left for the model's own check to report.
                for successor in successors {
                    let mut connection = json!({ "from": name, "to": successor, "exit": 0, "entrance": 0 });
                    connection["exit"] = json!(self.ordered("from", &name, "exit", None).len() + 1);
                    connection["entrance"] = json!(self.ordered("to", &successor, "entrance", None).len() + 1);
                    self.connections().push(connection);
                }
            }
            Change::RemoveInstance { name } => {
                let index = self.instance(&name)?;
                self.remove_instance(index);
            }
            Change::RenameInstance { name, to } => {
                let index = self.instance(&name)?;
                self.new_instance_name(&to)?;
                if self.with_problems {
                    let missed = crabsim_model::rename_in_file(&mut self.model, crabsim_model::Renamed::Instance, &name, &to);
                    self.not_renamed.extend(missed);
                    return Ok(());
                }
                self.instances()[index]["name"] = json!(to);
                for connection in self.connections().iter_mut() {
                    for end in ["from", "to"] {
                        if connection[end] == name.as_str() {
                            connection[end] = json!(to);
                        }
                    }
                }
                self.rename_destination(&name, &to);
                self.rename_in_expectations(&name, &to, false);
                self.rename_in_rules(&name, &to, false);
            }
            Change::MoveInstance { name, position } => {
                let index = self.instance(&name)?;
                self.instances()[index]["position"] = position.to_json();
            }
            Change::SetClass { name, class } => {
                let index = self.instance(&name)?;
                self.class_exists(&class)?;
                self.instances()[index]["class"] = json!(class);
            }
            Change::DuplicateInstance { name, to, position } => {
                let index = self.instance(&name)?;
                self.new_instance_name(&to)?;
                let mut copy = self.instances()[index].clone();
                let fields = copy.as_object_mut().expect("an instance is an object");
                fields.insert("name".into(), json!(to));
                // A copy is a new instance, so it gets a stream of its own when the model is read.
                fields.remove("stream");
                if let Some(position) = position {
                    fields.insert("position".into(), position.to_json());
                }
                self.instances().push(copy);
            }
            Change::Connect { from, to, exit, entrance, description, from_side, to_side } => {
                self.connect(&from, &to, exit, entrance, description, from_side, to_side)?;
            }
            Change::Disconnect { from, to } => {
                self.instance(&from)?;
                self.instance(&to)?;
                let index = self.connection(&from, &to)?;
                self.disconnect(index);
            }
            Change::SetConnection { from, to, exit, entrance, description, from_side, to_side } => {
                let index = self.connection(&from, &to)?;
                self.check_place("from", &from, "exit", exit, Some(index))?;
                self.check_place("to", &to, "entrance", entrance, Some(index))?;
                if exit.is_some() {
                    self.place(index, "from", &from, "exit", exit);
                }
                if entrance.is_some() {
                    self.place(index, "to", &to, "entrance", entrance);
                }
                let fields = self.connections()[index].as_object_mut().expect("a connection is an object");
                match description {
                    Some(text) if text.is_empty() => {
                        fields.remove("description");
                    }
                    Some(text) => {
                        fields.insert("description".into(), json!(text));
                    }
                    None => {}
                }
                // A side is changed when given, and `""` takes it away.
                for (key, side) in [("from_side", from_side), ("to_side", to_side)] {
                    match side {
                        Some(side) if side.is_empty() => {
                            fields.remove(key);
                        }
                        Some(side) => {
                            fields.insert(key.into(), json!(side));
                        }
                        None => {}
                    }
                }
            }
            Change::AddClass { name, parent, attributes } => {
                self.new_class_name(&name)?;
                self.class_exists(&parent)?;
                let mut class = json!({ "name": name, "parent": parent });
                if let Some(attributes) = attributes {
                    class["attributes"] = Value::Object(attributes);
                }
                self.classes().push(class);
            }
            Change::RemoveClass { name, .. } if BUILT_IN_CLASSES.contains(&name.as_str()) => {
                let index = self.refinement(&name).ok_or_else(|| format!("this model sets nothing on the built-in class `{name}`, so there's nothing to remove"))?;
                self.classes().remove(index);
            }
            Change::RemoveClass { name, delete_dependents } => {
                self.class(&name)?;
                let derived = self.remove_dependents(&name, delete_dependents)?;
                self.classes().retain(|class| class["name"] != name.as_str() && !derived.iter().any(|derived| class["name"] == derived.as_str()));
                self.also.classes.extend(derived);
            }
            Change::RenameClass { name, to } => {
                let index = self.class(&name)?;
                self.new_class_name(&to)?;
                self.renamed.push((name.clone(), to.clone()));
                if self.with_problems {
                    let missed = crabsim_model::rename_in_file(&mut self.model, crabsim_model::Renamed::Class, &name, &to);
                    self.not_renamed.extend(missed);
                    return Ok(());
                }
                self.classes()[index]["name"] = json!(to);
                for class in self.classes().iter_mut() {
                    if class["parent"] == name.as_str() {
                        class["parent"] = json!(to);
                    }
                }
                for instance in self.instances().iter_mut() {
                    if instance["class"] == name.as_str() {
                        instance["class"] = json!(to);
                    }
                }
                // Sources, and classes of them, that make MUs of it.
                // Assembly and Disassembly stations, and classes of them, that choose MUs of it
                // (ADR 0036).
                let rename = |owner: &mut Value| {
                    if owner["attributes"]["mu_class"] == name.as_str() {
                        owner["attributes"]["mu_class"] = json!(to);
                    }
                    let Some(attributes) = owner.get_mut("attributes").and_then(Value::as_object_mut) else { return };
                    let mut entries: Vec<&mut Value> = Vec::new();
                    for (key, value) in attributes.iter_mut() {
                        match key.as_str() {
                            "main" => entries.push(value),
                            "parts" | "unload" => entries.extend(value.as_array_mut().into_iter().flatten()),
                            _ => {}
                        }
                    }
                    for entry in entries {
                        if entry.get("class").is_some_and(|class| class == name.as_str()) {
                            entry["class"] = json!(to);
                        }
                    }
                };
                self.instances().iter_mut().for_each(rename);
                self.classes().iter_mut().for_each(rename);
                self.rename_destination(&name, &to);
                self.rename_in_expectations(&name, &to, true);
                self.rename_in_rules(&name, &to, true);
            }
            Change::SetParent { name, parent } => {
                let index = self.class(&name)?;
                self.class_exists(&parent)?;
                self.classes()[index]["parent"] = json!(parent);
            }
            Change::DuplicateClass { name, to } => {
                let index = self.class(&name)?;
                self.new_class_name(&to)?;
                let mut copy = self.classes()[index].clone();
                copy["name"] = json!(to);
                self.classes().push(copy);
            }
            Change::AddFolder { folder } => {
                if let Some(problem) = crabsim_model::path_problem(&folder) {
                    return Err(problem);
                }
                if self.folders().contains(&folder) {
                    return Err(format!("there is a folder `{folder}` already"));
                }
                self.kept_folders().push(json!(folder));
            }
            Change::RemoveFolder { folder } => {
                let below = format!("{folder}{}", crabsim_model::PATH_SEPARATOR);
                if !self.folders().contains(&folder) {
                    return Err(format!("there is no folder `{folder}`"));
                }
                if self.classes().iter().any(|class| class["name"].as_str().is_some_and(|name| name.starts_with(&below))) || self.folders().iter().any(|other| other.starts_with(&below)) {
                    return Err(format!("the folder `{folder}` isn't empty: move or remove what is in it first"));
                }
                self.kept_folders().retain(|other| *other != folder.as_str());
                self.keep_folder_of(&folder);
            }
            Change::RenameFolder { folder, to } => {
                let below = |path: &str| format!("{path}{}", crabsim_model::PATH_SEPARATOR);
                if let Some(problem) = crabsim_model::path_problem(&to) {
                    return Err(problem);
                }
                let folders = self.folders();
                if !folders.contains(&folder) {
                    return Err(format!("there is no folder `{folder}`"));
                }
                if to == folder || to.starts_with(&below(&folder)) {
                    return Err(format!("the folder `{folder}` can't be moved into itself"));
                }
                if folders.contains(&to) {
                    return Err(format!("there is a folder `{to}` already"));
                }
                let renamed = |path: &str| path.strip_prefix(&below(&folder)).map(|rest| format!("{}{rest}", below(&to)));
                for kept in self.kept_folders().iter_mut() {
                    let path = kept.as_str().unwrap_or_default().to_string();
                    if path == folder {
                        *kept = json!(to);
                    } else if let Some(new) = renamed(&path) {
                        *kept = json!(new);
                    }
                }
                let classes: Vec<String> = self.classes().iter().filter_map(|class| class["name"].as_str()).map(str::to_string).collect();
                for name in classes {
                    if let Some(to) = renamed(&name) {
                        self.apply(Change::RenameClass { name, to })?;
                    }
                }
                self.keep_folder_of(&folder);
            }
            Change::CopyLibraryClass { name } => {
                let mut model = crabsim_model::load_with_libraries(&self.model.to_string(), &self.places)
                    .map_err(|problems| format!("the model can't be read to copy into: {}", problems.first().map(ToString::to_string).unwrap_or_default()))?;
                let copies = model.copy_into_model(&name)?;
                self.also_added.extend(copies.into_iter().skip(1));
                self.model = serde_json::from_str(&model.save()).expect("a saved model is JSON");
            }
            Change::RenamePath { name, to } => match self.folders().contains(&name) {
                true => self.apply(Change::RenameFolder { folder: name, to })?,
                false => self.apply(Change::RenameClass { name, to })?,
            },
            Change::RemovePath { name, delete_dependents } => {
                if !self.folders().contains(&name) {
                    return self.apply(Change::RemoveClass { name, delete_dependents });
                }
                if delete_dependents {
                    let below = format!("{name}{}", crabsim_model::PATH_SEPARATOR);
                    let inside: Vec<String> = self.classes().iter().filter_map(|class| class["name"].as_str()).filter(|path| path.starts_with(&below)).map(str::to_string).collect();
                    for class in inside {
                        // A class an earlier one took with it is gone already.
                        if self.classes().iter().any(|other| other["name"] == class.as_str()) {
                            self.apply(Change::RemoveClass { name: class.clone(), delete_dependents: true })?;
                            self.also.classes.push(class);
                        }
                    }
                    self.kept_folders().retain(|kept| kept.as_str().is_none_or(|kept| kept != name && !kept.starts_with(&below)));
                    self.keep_folder_of(&name);
                    return Ok(());
                }
                self.apply(Change::RemoveFolder { folder: name })?;
            }
            Change::MoveToFolder { name, folder } => {
                if !folder.is_empty() && !self.folders().contains(&folder) {
                    return Err(format!("there is no folder `{folder}`: add it with add_folder"));
                }
                let own = name.rsplit(crabsim_model::PATH_SEPARATOR).next().unwrap_or(&name).to_string();
                let to = if folder.is_empty() { own } else { format!("{folder}{}{own}", crabsim_model::PATH_SEPARATOR) };
                if to != name {
                    self.apply(Change::RenamePath { name, to })?;
                }
            }
            Change::CopyClass { name, copy_of } => {
                if !self.library_classes.iter().any(|(class, _, _)| *class == copy_of) {
                    return self.apply(Change::DuplicateClass { name: copy_of, to: name });
                }
                self.apply(Change::CopyLibraryClass { name: copy_of.clone() })?;
                // The copy sits at its path in the library, the library's name left off.
                let at = copy_of.split_once(crabsim_model::PATH_SEPARATOR).map_or(copy_of.as_str(), |(_, rest)| rest).to_string();
                if at != name {
                    self.apply(Change::RenameClass { name: at, to: name })?;
                }
            }
            Change::SetAttribute { target, attribute, value } => {
                if let Some(problem) = crabsim_model::observe::read_only_problem(&attribute) {
                    return Err(problem);
                }
                let (attributes, _) = self.attributes(&target)?;
                match observer_row(&attribute)? {
                    // One row of an observer (ADR 0038 amended), set in its place or added last,
                    // the others as they are.
                    Some(row) => {
                        let table = attributes.entry(ON_CHANGE).or_insert_with(|| json!({}));
                        let rows = table.as_object_mut().ok_or("its `on_change` isn't a table of rows: set `on_change` as a whole first")?;
                        rows.insert(row.to_string(), value);
                    }
                    None => {
                        attributes.insert(attribute, value);
                    }
                }
            }
            Change::RestoreInheritance { target, attribute } => {
                if let Target::Class(name) = &target
                    && BUILT_IN_CLASSES.contains(&name.as_str())
                    && self.refinement(name).is_none()
                {
                    return Err(format!("`{attribute}` isn't set on this model's class `{name}`, so it has the built-in default"));
                }
                let row = observer_row(&attribute)?;
                let (attributes, what) = self.attributes(&target)?;
                match row {
                    // One row of an observer: its own row or `off` goes, so its classes' applies.
                    Some(row) => {
                        let rows = attributes.get_mut(ON_CHANGE).and_then(Value::as_object_mut);
                        if rows.is_none_or(|rows| rows.shift_remove(row).is_none()) {
                            return Err(format!("{what} has no row of its own on `{row}` in `on_change`, so its classes' rows apply already"));
                        }
                        // An empty table is no observer.
                        if attributes.get(ON_CHANGE).and_then(Value::as_object).is_some_and(Map::is_empty) {
                            attributes.remove(ON_CHANGE);
                        }
                    }
                    None => {
                        if attributes.remove(&attribute).is_none() {
                            return Err(format!("`{attribute}` isn't set on {what}, so it already inherits it"));
                        }
                    }
                }
                let nothing_left = attributes.is_empty();
                // With nothing left set, this model's values for a built-in class go.
                if let Target::Class(name) = &target
                    && BUILT_IN_CLASSES.contains(&name.as_str())
                    && nothing_left
                    && let Some(index) = self.refinement(name)
                {
                    self.classes().remove(index);
                }
            }
            Change::SetStream { name, stream } => {
                if !self.user {
                    return Err("set_stream is only for the user: crabsim gives each instance its stream when it's placed, and changing it ends pairing with earlier runs".to_string());
                }
                let index = self.instance(&name)?;
                self.instances()[index]["stream"] = json!(stream);
            }
            Change::SetModelDescription { description } => {
                let fields = self.model.as_object_mut().expect("a model is an object");
                match description {
                    Some(description) => fields.insert("description".into(), json!(description)),
                    None => fields.remove("description"),
                };
            }
            Change::AddExpectation { id, text, stage, assumptions, source, length, warm_up, observations } => {
                if !self.user {
                    // Shown the change that proposes it, filled from the line (spec issue 251).
                    let mut draft = json!({ "text": text });
                    for (field, value) in [("stage", &stage), ("assumptions", &assumptions), ("source", &source), ("length", &length), ("warm_up", &warm_up)] {
                        if let Some(value) = value {
                            draft[field] = json!(value);
                        }
                    }
                    if let Some(observations) = observations {
                        draft["observations"] = json!(observations);
                    }
                    let change = json!({ "change": "add_request", "reason": "<why the model must do this>", "drafts": [draft] });
                    return Err(format!("{}. In this batch, instead: {change}", self.agreed_by_user("add").expect_err("refused to an agent")));
                }
                let ids = self.line_ids();
                let id = match id {
                    Some(id) => {
                        if self.expectation(&id).is_ok() {
                            return Err(format!("there is already an expectation `{id}`"));
                        }
                        id
                    }
                    None => (1..).map(|n| format!("e{n}")).find(|id| !ids.contains(id)).expect("a free id"),
                };
                let mut expectation = json!({ "id": id, "text": text });
                for (key, value) in [("stage", stage), ("assumptions", assumptions), ("source", source), ("length", length), ("warm_up", warm_up)] {
                    if let Some(value) = value {
                        expectation[key] = json!(value);
                    }
                }
                if let Some(observations) = observations {
                    expectation["observations"] = json!(observations);
                }
                self.expectations().push(expectation);
            }
            Change::SetExpectation { id, text, stage, assumptions, source, length, warm_up, observations } => {
                self.agreed_by_user("change")?;
                let index = self.expectation(&id)?;
                let fields = self.expectations()[index].as_object_mut().expect("an expectation is an object");
                set_line_fields(fields, text, stage, assumptions, source, length, warm_up, observations);
            }
            Change::RemoveExpectation { id } => {
                self.agreed_by_user("remove")?;
                let index = self.expectation(&id)?;
                self.expectations().remove(index);
            }
            Change::AddRequest { id, words, reason, restatement, drafts, publish, use_library, grant, import_library } => {
                if [publish.is_some(), use_library.is_some(), grant.is_some(), import_library.is_some()].iter().filter(|given| **given).count() > 1 {
                    return Err("a request publishes a module, uses a library, asks a grant or imports libraries, only one of them: add a request for each".to_string());
                }
                let import_library = import_library.map(|import| self.import_library(import)).transpose()?;
                let publish = publish.map(|publish| self.publish(publish)).transpose()?;
                let use_library = use_library.map(|using| self.use_library(using)).transpose()?;
                let grant = grant.map(|library| self.grant(library)).transpose()?;
                let id = match id {
                    Some(id) => {
                        if self.request(&id).is_ok() {
                            return Err(format!("there is already a request `{id}`"));
                        }
                        id
                    }
                    None => (1..).map(|n| format!("r{n}")).find(|id| self.request(id).is_err()).expect("a free id"),
                };
                let mut request = json!({ "id": id });
                match (words, reason) {
                    (Some(words), None) => request["words"] = json!(words),
                    (None, Some(reason)) => request["reason"] = json!(reason),
                    _ => return Err("give the user's own `words`, exactly as they said them, or for your own suggestion its `reason`: one of them".to_string()),
                }
                if let Some(agent) = &self.agent {
                    request["agent"] = json!(agent);
                }
                if let Some(restatement) = restatement {
                    request["restatement"] = json!(restatement);
                }
                if let Some(publish) = publish {
                    request["publish"] = publish;
                }
                if let Some(using) = use_library {
                    request["use_library"] = using;
                }
                if let Some(grant) = grant {
                    request["grant"] = grant;
                }
                if let Some(import) = import_library {
                    request["import_library"] = import;
                }
                self.requests().push(request);
                let index = self.requests().len() - 1;
                for draft in drafts.unwrap_or_default() {
                    let draft = self.draft_json(draft)?;
                    self.drafts(index).push(draft);
                }
            }
            Change::SetRequest { id, words, reason, restatement } => {
                let index = self.revisable(&id)?;
                let fields = self.requests()[index].as_object_mut().expect("a request is an object");
                if words.is_some() && reason.is_some() {
                    return Err("give the user's own `words` or your own suggestion's `reason`, not both".to_string());
                }
                for (key, other, value) in [("words", "reason", words), ("reason", "words", reason)] {
                    if let Some(value) = value {
                        fields.insert(key.into(), json!(value));
                        fields.remove(other);
                    }
                }
                match restatement {
                    Some(restatement) if restatement.is_empty() => {
                        fields.remove("restatement");
                    }
                    Some(restatement) => {
                        fields.insert("restatement".into(), json!(restatement));
                    }
                    None => {}
                }
            }
            Change::RemoveRequest { id } => {
                let index = self.request(&id)?;
                if !self.user {
                    self.revisable(&id)?;
                    if self.requests()[index]["thread"].as_array().is_some_and(|thread| !thread.is_empty()) {
                        return Err(format!("the user has answered `{id}`, so it stays as the record of what was said: revise it, or write a new request"));
                    }
                }
                self.requests().remove(index);
                // The lines it brought in are the user's own from now on.
                for expectation in self.expectations().iter_mut() {
                    if expectation["request"] == id.as_str()
                        && let Some(fields) = expectation.as_object_mut()
                    {
                        fields.remove("request");
                    }
                }
            }
            Change::AddDraft { request, id, text, stage, assumptions, source, length, warm_up, observations, replaces, removes } => {
                let index = self.revisable(&request)?;
                let draft = self.draft_json(DraftInput { id, text, stage, assumptions, source, length, warm_up, observations, replaces, removes })?;
                self.drafts(index).push(draft);
            }
            Change::SetDraft { request, id, text, stage, assumptions, source, length, warm_up, observations, replaces, was: _ } => {
                let index = self.revisable(&request)?;
                let at = self.draft_at(index, &id)?;
                let draft = self.drafts(index)[at].as_object_mut().expect("a draft is an object");
                if draft.contains_key("removes") {
                    return Err(format!("the draft removing `{id}` has nothing more to change: remove it with remove_draft and add another"));
                }
                set_line_fields(draft, text, stage, assumptions, source, length, warm_up, observations);
                match replaces {
                    Some(replaces) if replaces.is_empty() => {
                        draft.remove("replaces");
                    }
                    Some(replaces) => {
                        draft.insert("replaces".into(), json!(replaces));
                    }
                    None => {}
                }
            }
            Change::RemoveDraft { request, id, was: _ } => {
                let index = self.revisable(&request)?;
                let at = self.draft_at(index, &id)?;
                self.drafts(index).remove(at);
            }
            Change::SetStageSettings { stage, length, warm_up, observations } => {
                if crabsim_model::CheckStage::named(&stage).is_none() {
                    return Err(format!("`stage` is `verification` or `validation`, not `{stage}`"));
                }
                let fields = self.model.as_object_mut().expect("a model is an object");
                let stages = fields.entry("stages").or_insert_with(|| json!({})).as_object_mut().ok_or("`stages` isn't an object")?;
                let settings = stages.entry(stage.clone()).or_insert_with(|| json!({})).as_object_mut().ok_or("the stage's settings aren't an object")?;
                for (key, value) in [("length", length), ("warm_up", warm_up)] {
                    match value {
                        Some(value) if value.is_empty() => {
                            settings.remove(key);
                        }
                        Some(value) => {
                            settings.insert(key.into(), json!(value));
                        }
                        None => {}
                    }
                }
                match observations {
                    Some(0) => {
                        settings.remove("observations");
                    }
                    Some(observations) => {
                        settings.insert("observations".into(), json!(observations));
                    }
                    None => {}
                }
                if settings.is_empty() {
                    stages.remove(&stage);
                }
                if stages.is_empty() {
                    fields.remove("stages");
                }
            }
        }
        Ok(())
    }
}

/// An observer's attributes, a table of rows.
const ON_CHANGE: &str = "on_change";

/// The attribute one row of an observer observes, from `on_change.<attribute>`, the path
/// `set_attribute` and `restore_inheritance` address it by; `None` for any other attribute.
fn observer_row(attribute: &str) -> Result<Option<&str>, String> {
    match attribute.strip_prefix(ON_CHANGE).and_then(|rest| rest.strip_prefix('.')) {
        Some("") => Err("`on_change.` names no row: write `on_change.failed` for the row on `failed`, or `on_change` for the whole table".to_string()),
        Some(row) => Ok(Some(row)),
        None => Ok(None),
    }
}

/// Sets what is given of an expectation's or a draft's line, `""` removing any but the text,
/// and `0` the observations.
#[allow(clippy::too_many_arguments)]
fn set_line_fields(fields: &mut Map<String, Value>, text: Option<String>, stage: Option<String>, assumptions: Option<String>, source: Option<String>, length: Option<String>, warm_up: Option<String>, observations: Option<u32>) {
    for (key, value) in [("text", text), ("stage", stage), ("assumptions", assumptions), ("source", source), ("length", length), ("warm_up", warm_up)] {
        match value {
            Some(value) if value.is_empty() && key != "text" => {
                fields.remove(key);
            }
            Some(value) => {
                fields.insert(key.into(), json!(value));
            }
            None => {}
        }
    }
    match observations {
        Some(0) => {
            fields.remove("observations");
        }
        Some(observations) => {
            fields.insert("observations".into(), json!(observations));
        }
        None => {}
    }
}

// --- edit_model ---

pub struct EditModel;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditModelInput {
    /// The model file to change, in the models folder, such as `line.json`. It must be valid:
    /// fix an invalid one with write_model.
    pub path: String,
    /// The changes, applied in order, all or nothing. Each names its kind in `change`.
    pub changes: Option<Vec<Change>>,
    /// Instead of `changes`, a file in your drafts folder holding them as a JSON array, removed
    /// once the model is written.
    pub file: Option<String>,
    /// The hash of the file as you read it, from read_model or get_attributes: the batch is
    /// refused as a conflict if the file has changed since, other than by the user's answers to
    /// your requests and changes to your drafts.
    pub expected_hash: Option<String>,
    /// Every problem, rather than alike ones grouped as one with their count and first 5 names.
    #[serde(default)]
    #[allow(dead_code, reason = "read by Catalogue::call, which groups problems")]
    pub full: bool,
}

/// A batch of changes to one model file, as `edit_model` applies it.
pub(crate) struct Batch {
    pub path: String,
    pub changes: Vec<Change>,
    pub expected_hash: Option<String>,
}

/// A JSON array of changes, or an object holding one as `changes`, as a draft gives a batch.
fn read_batch(text: String) -> Result<Vec<Change>, String> {
    let value: Value = serde_json::from_str(&text).map_err(|error| format!("isn't JSON: {error}"))?;
    let changes = match value {
        Value::Object(mut fields) if fields.contains_key("changes") => fields.remove("changes").unwrap_or_default(),
        value => value,
    };
    serde_json::from_value(changes).map_err(|error| format!("isn't a batch of changes, a JSON array of them: {error}"))
}

#[derive(Serialize, JsonSchema)]
pub struct EditModelOutput {
    pub path: String,
    /// SHA-256 of the file as saved, for the next `expected_hash`.
    pub file_hash: String,
    /// SHA-256 of the model in canonical form, as runs of it will record it: equal to
    /// `file_hash`, since crabsim saved it.
    pub model_hash: String,
    /// How many changes were applied.
    pub changes: usize,
    /// What the changes removed beyond what they named: connections with an instance, and
    /// instances and classes with a class.
    pub also_removed: AlsoRemoved,
    /// Lines with problems a rename couldn't reach: change them yourself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_renamed: Vec<NotRenamedOutput>,
    /// For an agent, while nothing is agreed about the model and no request waits: what to do
    /// next, which is to read get_status and propose a request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

impl Operation for EditModel {
    const NAME: &'static str = "edit_model";
    const DESCRIPTION: &'static str = "For the user, through the window and the CLI; agents have the change operations (spec issue 353): changes a model file by a batch of changes, applied in order, all or nothing, then saves it in canonical form. The batch is `changes`, each naming its kind in `change`, one of those its schema lists. Only the result is checked, and a result with a problem the file didn't have is refused: a refusal names every change that can't apply (changes/2) or every problem it would make, each with the change that made it, and changes nothing. With `expected_hash`, the file_hash you read, the batch is refused as a conflict if the file changed since. Gives the new file_hash and what went with what was removed.";
    const EFFECT: Effect = Effect::Destructive;
    // The window's until it calls the new change operations (spec issue 353, PR E7), and gone
    // after (E8): agents have those.
    const AUDIENCE: crate::Audience = crate::Audience::User;
    const FIELD_PROSE: bool = false;
    const CHANGES_MODELS: bool = true;
    type Input = EditModelInput;
    type Output = EditModelOutput;

    fn run(catalogue: &Catalogue, input: EditModelInput) -> Result<EditModelOutput, OperationError> {
        let given = crate::drafts::one_of(catalogue, "changes", input.changes, input.file.as_deref(), read_batch)?;
        let batch = Batch { path: input.path, changes: given.value.clone(), expected_hash: input.expected_hash };
        let edited = edit(catalogue, batch, None)?;
        given.written();
        Ok(edited)
    }
}

/// A model file as a batch of changes starts from (ADR 0041, spec issue 353, PR E2): a valid
/// file in canonical form, as before, or the JSON of a file with problems as it is, with those
/// problems and what can be read of it.
pub(crate) struct Start {
    pub json: Value,
    pub read: crabsim_model::Model,
    /// The file's own problems: none for a valid file.
    pub problems: Vec<crabsim_model::Problem>,
}

impl Start {
    /// A valid model, in canonical form.
    pub(crate) fn valid(model: &crabsim_model::Model) -> Start {
        Start { json: serde_json::from_str(&model.save()).expect("a saved model is JSON"), read: model.clone(), problems: Vec::new() }
    }
}

/// Where `text`, the model file at `path`, starts a batch from. A file with problems is refused,
/// with its problems and naming write_model, only when changes can't be applied to it: it isn't
/// JSON, it is in an older format version (which only a valid file is converted from), or a part
/// changes work on hasn't the shape of a model's (`misshapen`).
pub(crate) fn start_of(catalogue: &Catalogue, path: &str, text: &str, operation: &str) -> Result<Start, OperationError> {
    let problems = match crate::libraries::load(catalogue, Some(path), text) {
        Ok(model) => return Ok(Start::valid(&model)),
        Err(problems) => problems,
    };
    let refuse = |why: String| {
        let mut error = OperationError::invalid_model(&format!("`{path}`"), &problems);
        error.message = format!("{}, and {why}, so {operation} can't change it: fix it with write_model", error.message);
        error
    };
    let json: Value = serde_json::from_str(text).map_err(|_| refuse("it isn't JSON".to_string()))?;
    if json.get("format_version").and_then(Value::as_u64) != Some(crabsim_model::FORMAT_VERSION) {
        return Err(refuse(format!("it isn't in format version {}, which only a valid file is converted to", crabsim_model::FORMAT_VERSION)));
    }
    if let Some(part) = misshapen(&json) {
        return Err(refuse(format!("`{part}` hasn't the shape a model's has")));
    }
    let (read, _) = crate::libraries::load_what_can_be_read(catalogue, Some(path), text);
    Ok(Start { json, read, problems })
}

/// The first part of a file with problems that changes can't work on, by its pointer: the file
/// isn't an object, a list of instances, classes, connections, expectations or requests isn't a
/// list of objects, an item's `attributes` aren't an object, or a request's `drafts` or `thread`
/// aren't a list of objects. Whatever else is wrong is a problem changes may leave or mend.
fn misshapen(json: &Value) -> Option<String> {
    let Some(root) = json.as_object() else { return Some(String::new()) };
    let list_of_objects = |value: &Value| value.as_array().is_some_and(|items| items.iter().all(Value::is_object));
    for list in ["instances", "classes", "connections", "expectations", "requests"] {
        let Some(value) = root.get(list) else { continue };
        if !list_of_objects(value) {
            return Some(format!("/{list}"));
        }
        for (place, item) in value.as_array().into_iter().flatten().enumerate() {
            if item.get("attributes").is_some_and(|attributes| !attributes.is_object()) {
                return Some(format!("/{list}/{place}/attributes"));
            }
            for inner in ["drafts", "thread"].iter().filter(|_| list == "requests") {
                if item.get(*inner).is_some_and(|value| !list_of_objects(value)) {
                    return Some(format!("/{list}/{place}/{inner}"));
                }
            }
        }
    }
    None
}

/// Gives every instance in a file's JSON without a stream one, as `Model::assign_streams` does
/// when saving a valid model, so a later change hands out the same streams (spec issue 353).
pub(crate) fn assign_streams(json: &mut Value) {
    let Some(instances) = json.get_mut("instances").and_then(Value::as_array_mut) else { return };
    let first = instances.iter().filter_map(|instance| instance["stream"].as_u64()).max().map_or(0, |highest| highest + 1);
    for (offset, instance) in instances.iter_mut().filter(|instance| instance.get("stream").is_none()).enumerate() {
        instance["stream"] = json!(first + offset as u64);
    }
}

/// `edit_model`, with what the change history calls the batch: `wording`, such as the commands
/// it came from, or else its changes in the command language. A file with problems is changed
/// too, if the result has no problem the file didn't have (*no new problems*, spec issue 353),
/// compared by what each is about and its message, since pointers move: on a valid file, the
/// result must be valid, as before.
pub(crate) fn edit(catalogue: &Catalogue, input: Batch, wording: Option<String>) -> Result<EditModelOutput, OperationError> {
    let count = input.changes.len();
    let labelled = input.changes.into_iter().enumerate().map(|(place, change)| (format!("changes/{place} ({})", change.kind()), change)).collect();
    let changed = change_file(catalogue, ChangeTarget { path: &input.path, expected_hash: input.expected_hash.as_deref(), operation: "edit_model" }, labelled, wording, Rule::NoNewProblems, false)?;
    Ok(EditModelOutput {
        path: input.path,
        file_hash: changed.file_hash.clone(),
        model_hash: changed.file_hash,
        changes: count,
        also_removed: changed.also,
        not_renamed: changed.not_renamed.into_iter().map(|missed| NotRenamedOutput { pointer: missed.pointer, text: missed.text }).collect(),
        next: changed.next,
    })
}

/// Which model file a change goes to, and the `expected_hash` it was given.
#[derive(Clone, Copy)]
pub(crate) struct ChangeTarget<'a> {
    pub path: &'a str,
    pub expected_hash: Option<&'a str>,
    /// The operation's name, for a refusal of a file it can't work on.
    pub operation: &'a str,
}

/// How a change treats problems in its result (ADR 0041, spec issue 353).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Rule {
    /// Refused if the result has a problem the file didn't have: on a valid file, the result
    /// must be valid. edit_model's, and the window's for every change (`set_no_new_problems`).
    NoNewProblems,
    /// Saved whatever the result is: the new operations' and run_commands', the model being
    /// allowed problems between two calls.
    SaveAny,
}

/// What a change did to a model file, as saved.
pub(crate) struct Changed {
    pub file_hash: String,
    pub also: AlsoRemoved,
    pub also_added: Vec<String>,
    pub not_renamed: Vec<crabsim_model::NotRenamed>,
    pub next: Option<String>,
    /// The problems of the file as saved: none for a valid model.
    pub problems: Vec<crabsim_model::Problem>,
}

/// Applies `labelled`, changes each with how a refusal names it (`instances/3 (Mill 2)`), to the
/// model file `target.path`, all or nothing, as one step in its history worded as `wording` or
/// else its changes in the command language, under `rule`. `for_user` makes the changes the
/// user's in the agreed-lines guard, for an agent given the agreed-lines operations by its
/// profile; its history names the agent still. The claim, a file changed outside crabsim and
/// `expected_hash` are checked as for edit_model.
pub(crate) fn change_file(catalogue: &Catalogue, target: ChangeTarget<'_>, labelled: Vec<(String, Change)>, wording: Option<String>, rule: Rule, for_user: bool) -> Result<Changed, OperationError> {
    let path = target.path;
    let (labels, changes): (Vec<String>, Vec<Change>) = labelled.into_iter().unzip();
    let wording = wording.unwrap_or_else(|| worded(&changes));
    // The user changing drafts is part of answering (spec issue 172, PR 4): it goes through the
    // claim of the agent waiting for the answer, which keeps it, as an answer does.
    let drafts_only = catalogue.source().is_user() && !changes.is_empty() && changes.iter().all(|change| matches!(change, Change::SetDraft { .. } | Change::RemoveDraft { .. }));
    let mut editing = crate::editing::before_change_with(catalogue, path, target.expected_hash, drafts_only)?;
    let (file, text) = read_file(catalogue, path)?;
    let start = start_of(catalogue, path, &text, target.operation)?;
    let user = catalogue.source().is_user() || for_user;
    let agent = (!catalogue.source().is_user()).then(|| catalogue.client_name());
    let places = crate::libraries::places_for(catalogue, Some(path));
    let count = changes.len();
    // Kept to name the change behind a refusal (spec issue 258, PR 2), which replays the batch.
    let kept = changes.clone();
    let with_problems = !start.problems.is_empty();
    let replay = |count: usize| Replay { start: &start.json, user, agent: &agent, places: &places, path, library_classes: library_classes(&start.read), with_problems, changes: &kept[..count], labels: &labels[..count] };
    let blamed = |mut error: OperationError| {
        if !error.problems.is_empty() {
            replay(count).blame(&mut error.problems);
            error.message += ", each with the change that made it";
        }
        error
    };
    let applied = apply_labelled(&start, labels.iter().cloned().zip(changes).collect(), user, agent.clone(), (&places, path.to_string())).map_err(blamed)?;
    // A connection that can never be right is never saved, whatever made it: a class changed to
    // a Drain's as much as a connection added (Marcus, 2026-12-22).
    if applied.model.is_err() {
        let (after, _) = crabsim_model::load_with_libraries_what_can_be_read(&applied.json.to_string(), &places);
        refuse_never_right(Some(&start.read), &after, "these changes")?;
    }
    if rule == Rule::NoNewProblems
        && let Err(after) = &applied.model
    {
        let had = had_problems(&start, &kept, user, &agent, (&places, path));
        let new: Vec<crabsim_model::Problem> = after.iter().filter(|problem| !had.iter().any(|had| had.name == problem.name && had.message == problem.message)).cloned().collect();
        if !new.is_empty() {
            let mut error = OperationError::invalid_model("the model these changes would make", &new);
            if with_problems {
                // Only the new problems are given: the file's own stay as they were.
                let pointers: Vec<&str> = new.iter().map(|problem| problem.pointer.as_str()).collect();
                let had = after.len() - new.len();
                error.message = format!("the model these changes would make has {} problem{} it didn't have before, beside the {had} it keeps{}", new.len(), if new.len() == 1 { "" } else { "s" }, crate::syntax::hint(&pointers));
            }
            return Err(blamed(error));
        }
    }
    let by = agent.clone().unwrap_or_else(|| crabsim_model::agree::USER.to_string());
    let at = crate::editing::iso(editing.now());
    let (edited, next, problems) = match applied.model {
        Ok(mut model) => {
            crate::agreeing::note_changes(&start.read, &mut model, &by, &at);
            (model.save(), crate::agreeing::next_step(catalogue, &model), Vec::new())
        }
        Err(problems) => {
            let mut json = applied.json;
            assign_streams(&mut json);
            // What changed in a waiting request is noted in its thread as on a valid file, while
            // the requests read.
            let (mut read, _) = crabsim_model::load_what_can_be_read(&json.to_string());
            if !problems.iter().any(|problem| problem.pointer.starts_with("/requests")) && json.get("requests").is_some() {
                crate::agreeing::note_changes(&start.read, &mut read, &by, &at);
                let saved: Value = serde_json::from_str(&read.save()).expect("a saved model is JSON");
                json["requests"] = saved.get("requests").cloned().unwrap_or_else(|| json!([]));
            }
            (crabsim_model::fixed_form(json), crate::agreeing::next_step(catalogue, &read), problems)
        }
    };
    if !for_user {
        crate::agreeing::guard(catalogue, path, Some(&text), Some(&edited)).map_err(|mut error| {
            if error.kind == ErrorKind::Agreed {
                error.message += &replay(count).agreed(&start.read, &catalogue.client_name());
            }
            error
        })?;
    }
    std::fs::write(&file, &edited).map_err(|error| OperationError::run_error(format!("`{path}` can't be written: {error}")))?;
    editing.record(&edited);
    if drafts_only {
        editing.carry_claim(&hash(&text), &hash(&edited));
    }
    let change = crate::history::Change { before: crate::history::Before::Text(&text), after: &edited, kind: crate::history::Kind::Change, wording };
    crate::history::keep(catalogue, &editing, path, change);
    Ok(Changed { file_hash: hash(&edited), also: applied.also, also_added: applied.also_added, not_renamed: applied.not_renamed, next, problems })
}

impl Catalogue {
    /// Carries out several change operations on the model file at `path` as one (spec issue 353,
    /// PR E2): one write, one step of undo in the history, one check of the claim or takeover, all
    /// or none: a call that can't be read is named (`calls/1 (run_commands): …`), and so is a
    /// change that can't apply, by its call and its place there (`calls/0 connections/1 (A > B)`).
    /// For the user's front-ends, beside [`Catalogue::begin_group`], so a gesture of several changes
    /// is one step; an agent reaches the same through run_commands or several calls. Each call is
    /// a change operation's name and input or `run_commands`', each naming `path`; a later call's
    /// commands read the model as the earlier calls leave it. `expected_hash` is the first call's.
    /// One of a library's draft (`library`) goes alone. Gives what a change operation gives.
    pub fn call_together(&self, path: &str, calls: Vec<(String, Value)>) -> Result<Value, OperationError> {
        if !self.source().is_user() {
            return Err(OperationError::invalid_input("call_together is for the user's front-ends: an agent makes a gesture's changes by run_commands or several calls"));
        }
        if calls.is_empty() {
            return Err(OperationError::invalid_input("call_together needs at least one call"));
        }
        let (_, text) = read_file(self, path)?;
        let start = start_of(self, path, &text, "call_together")?;
        let places = crate::libraries::places_for(self, Some(path));
        let mut labelled: Vec<(String, Change)> = Vec::new();
        let mut words: Vec<String> = Vec::new();
        let mut expected_hash = None;
        let mut items = 0;
        for (place, (name, input)) in calls.into_iter().enumerate() {
            let named = |why: String| OperationError::invalid_input(format!("calls/{place} ({name}): {why}"));
            let given_path = input.get("path").and_then(Value::as_str).map(str::to_owned);
            if given_path.as_deref() != Some(path) {
                return Err(named(format!("every call names `{path}` as its `path`")));
            }
            if place == 0 {
                expected_hash = input.get("expected_hash").and_then(Value::as_str).map(str::to_owned);
            }
            if name == "run_commands" {
                let commands = input.get("commands").and_then(Value::as_str).ok_or_else(|| named("give `commands`".to_string()))?.to_string();
                // The commands read the model as the calls before them leave it.
                let now = if labelled.is_empty() {
                    start.read.clone()
                } else {
                    let applied = apply_labelled(&start, labelled.clone(), true, None, (&places, path.to_string())).map_err(|error| named(error.message))?;
                    applied.model.unwrap_or_else(|_| crabsim_model::load_what_can_be_read(&applied.json.to_string()).0)
                };
                let more = crate::commands::changes_of(&commands, &now).map_err(named)?;
                words.push(commands);
                items += more.len();
                labelled.extend(more.into_iter().enumerate().map(|(at, change)| (format!("calls/{place} changes/{at} ({})", change.kind()), change)));
                continue;
            }
            let asked = crate::edits::asked_of(&name, input).ok_or_else(|| named("call_together carries out the change operations and run_commands".to_string()))?.map_err(named)?;
            if let Some(library) = &asked.library {
                return Err(named(format!("a change to the model's draft of `{library}` goes in a call of its own")));
            }
            words.push(worded(&asked.labelled.iter().map(|(_, change)| change.clone()).collect::<Vec<_>>()));
            items += asked.items;
            labelled.extend(asked.labelled.into_iter().map(|(label, change)| (format!("calls/{place} {label}"), change)));
        }
        let wording = shortened(&words.join("; "), labelled.len());
        let target = ChangeTarget { path, expected_hash: expected_hash.as_deref(), operation: "call_together" };
        let changed = change_file(self, target, labelled, Some(wording), self.change_rule(), false)?;
        Ok(serde_json::to_value(crate::edits::ChangeOutput::of(changed, items)).expect("an output serialises"))
    }
}

/// What changes made of a file: its JSON, and the model read from it, or its problems.
pub(crate) struct Applied {
    pub json: Value,
    pub model: Result<crabsim_model::Model, Vec<crabsim_model::Problem>>,
    pub also: AlsoRemoved,
    pub also_added: Vec<String>,
    pub not_renamed: Vec<crabsim_model::NotRenamed>,
}

/// The model `changes` make of `model`, a valid one, all or nothing, as the user or as `agent`,
/// with what went with what they removed: a refusal names every change that can't apply, or
/// every problem of the result. Nothing is saved.
pub(crate) fn apply(model: &crabsim_model::Model, changes: Vec<Change>, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Result<(crabsim_model::Model, AlsoRemoved), OperationError> {
    let applied = apply_to(&Start::valid(model), changes, user, agent, (places, path))?;
    let edited = applied.model.map_err(|problems| OperationError::invalid_model("the model these changes would make", &problems))?;
    Ok((edited, applied.also))
}

/// The draft of `start`'s model that changes are made to.
fn draft_of(start: &Start, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Draft {
    Draft { model: start.json.clone(), also: AlsoRemoved::default(), also_added: Vec::new(), user, agent, folder: places.models_folder.clone(), path, places: places.clone(), library_classes: library_classes(&start.read), with_problems: !start.problems.is_empty(), not_renamed: Vec::new(), renamed: Vec::new(), in_library: None }
}

/// The problems `start`'s file has, which changes to it may keep: its own, and where `changes`
/// rename things, the same problems under the new names, those of the file with only its renames
/// made, so renaming what has a problem isn't refused for it (spec issue 353).
pub(crate) fn had_problems(start: &Start, changes: &[Change], user: bool, agent: &Option<String>, (places, path): (&LibraryPlaces, &str)) -> Vec<crabsim_model::Problem> {
    let renames: Vec<Change> = changes.iter().filter(|change| matches!(change, Change::RenameInstance { .. } | Change::RenameClass { .. } | Change::RenameFolder { .. } | Change::RenamePath { .. } | Change::MoveToFolder { .. })).cloned().collect();
    if start.problems.is_empty() || renames.is_empty() {
        return start.problems.clone();
    }
    let mut draft = draft_of(start, user, agent.clone(), (places, path.to_string()));
    for rename in renames {
        let _ = draft.apply(rename);
    }
    let renamed = crabsim_model::load_with_libraries(&draft.model.to_string(), places).err().unwrap_or_default();
    start.problems.iter().cloned().chain(renamed).collect()
}

/// What `changes` make of the file `start` holds, all or nothing: a refusal names every change
/// that can't apply by its place (`changes/2 (connect)`), with the problems of what the others
/// would make. Whether the result may have problems is the caller's to say. Nothing is saved.
pub(crate) fn apply_to(start: &Start, changes: Vec<Change>, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Result<Applied, OperationError> {
    let labelled = changes.into_iter().enumerate().map(|(place, change)| (format!("changes/{place} ({})", change.kind()), change)).collect();
    apply_labelled(start, labelled, user, agent, (places, path))
}

/// `apply_to`, each change with how a refusal names it.
pub(crate) fn apply_labelled(start: &Start, changes: Vec<(String, Change)>, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Result<Applied, OperationError> {
    for (_, change) in &changes {
        revised_since(&start.read, change)?;
    }
    let plain: Vec<Change> = changes.iter().map(|(_, change)| change.clone()).collect();
    let had = had_problems(start, &plain, user, &agent, (places, &path));
    let mut draft = draft_of(start, user, agent, (places, path));
    // Every change that can't apply, after which the rest still apply, so the result's own
    // problems can be reported along with them in one go.
    let mut refused = Vec::new();
    for (label, change) in changes {
        if let Err(why) = draft.apply(change) {
            refused.push(format!("{label}: {why}"));
        }
    }
    let model = crabsim_model::load_with_libraries(&draft.model.to_string(), places);
    if !refused.is_empty() {
        let mut error = OperationError::invalid_input(format!("{}. Nothing was changed", refused.join("; ")));
        if let Err(problems) = &model {
            // In a file with problems, only those the other changes would add.
            let new = problems.iter().filter(|problem| !had.iter().any(|had| had.name == problem.name && had.message == problem.message));
            error.problems = new.map(crate::ModelProblem::from).collect();
            if !error.problems.is_empty() {
                error.message += ". The problems are those of the model the other changes would make";
            }
        }
        return Err(error);
    }
    Ok(Applied { json: draft.model, model, also: draft.also, also_added: draft.also_added, not_renamed: draft.not_renamed })
}

/// What class changes made of the model's draft of a library (spec issue 353, PR E6).
pub(crate) struct AppliedToDraft {
    /// The draft's `library.json` with its classes and folders as the changes leave them.
    pub file: Value,
    /// The classes renamed or moved, in the order they were, by their paths in the library.
    pub renamed: Vec<(String, String)>,
    pub also: AlsoRemoved,
}

/// What `changes` make of `file`, the `library.json` of the model's draft of `library`, all or
/// nothing: its classes and folders change as a model's own do, and the classes of the libraries
/// it builds on, `library_classes` by their paths in it, stay as they are. A library sets no
/// values on a built-in class and copies only its own classes. A refusal names every change that
/// can't apply. Nothing is saved.
pub(crate) fn apply_to_draft(library: &str, file: &Value, library_classes: Vec<LibraryClass>, changes: Vec<(String, Change)>, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Result<AppliedToDraft, OperationError> {
    let own = json!({ "classes": file.get("classes").cloned().unwrap_or_else(|| json!([])), "folders": file.get("folders").cloned().unwrap_or_else(|| json!([])), "instances": [], "connections": [] });
    let mut draft = Draft {
        model: own,
        also: AlsoRemoved::default(),
        also_added: Vec::new(),
        user,
        agent,
        folder: places.models_folder.clone(),
        path,
        places: places.clone(),
        library_classes,
        with_problems: false,
        not_renamed: Vec::new(),
        renamed: Vec::new(),
        in_library: Some(library.to_string()),
    };
    let mut refused = Vec::new();
    for (label, change) in changes {
        let built_in = match &change {
            Change::SetAttribute { target: Target::Class(name), .. } | Change::RestoreInheritance { target: Target::Class(name), .. } | Change::RemovePath { name, .. } => BUILT_IN_CLASSES.contains(&name.as_str()).then_some(name.clone()),
            _ => None,
        };
        let applied = match (&change, built_in) {
            (_, Some(name)) => Err(format!("`{name}` is a built-in class, on which a library sets no values: derive a class of the library's own from it")),
            (Change::CopyClass { copy_of, .. }, None) if draft.library_classes.iter().any(|(class, _, _)| class == copy_of) => Err(format!("`{copy_of}` is a class of a library this one builds on: derive from it instead, as a draft copies only its own classes")),
            _ => draft.apply(change),
        };
        if let Err(why) = applied {
            refused.push(format!("{label}: {why}"));
        }
    }
    if !refused.is_empty() {
        return Err(OperationError::invalid_input(format!("{}. Nothing was changed", refused.join("; "))));
    }
    let mut file = file.clone();
    let fields = file.as_object_mut().ok_or_else(|| OperationError::invalid_input("the draft's `library.json` isn't a JSON object: fix it first"))?;
    fields.insert("classes".to_string(), draft.model["classes"].take());
    match draft.model["folders"].take() {
        Value::Array(folders) if folders.is_empty() => fields.remove("folders"),
        folders => fields.insert("folders".to_string(), folders),
    };
    Ok(AppliedToDraft { file, renamed: draft.renamed, also: draft.also })
}

/// The model file `start` holds with what the model's draft of `library` renamed and removed,
/// by their paths in the library, carried into it (spec issue 353, PR E6): every name of a renamed
/// class follows it, and a removed class takes with it the instances of it, the model's classes
/// deriving from it and the MU classes named, only with `delete_dependents`, else refused while the
/// model uses it, listing what does. Refused too for a class another library the model uses
/// builds on, which a published version doesn't change. Nothing is saved.
#[allow(clippy::too_many_arguments)]
pub(crate) fn carry_into_model(start: &Start, library: &str, renamed: &[(String, String)], removed: &[String], delete_dependents: bool, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Result<(Value, AlsoRemoved, Vec<crabsim_model::NotRenamed>), OperationError> {
    let in_model = |path: &str| format!("{library}{}{path}", crabsim_model::PATH_SEPARATOR);
    let touched: Vec<String> = renamed.iter().map(|(from, _)| in_model(from)).chain(removed.iter().map(|name| in_model(name))).collect();
    let mut refused: Vec<String> = start
        .read
        .classes
        .iter()
        .filter(|class| class.library.as_deref().is_some_and(|other| other != library) && touched.contains(&class.parent))
        .map(|class| format!("`{}` of library `{}` derives from `{}`, and a published version doesn't change", class.name, class.library.as_deref().unwrap_or_default(), class.parent))
        .collect();
    let mut draft = draft_of(start, user, agent, (places, path));
    for (from, to) in renamed {
        let missed = crabsim_model::rename_in_file(&mut draft.model, crabsim_model::Renamed::Class, &in_model(from), &in_model(to));
        draft.not_renamed.extend(missed);
    }
    for name in removed {
        match draft.remove_dependents(&in_model(name), delete_dependents) {
            Ok(derived) => {
                draft.classes().retain(|class| !derived.iter().any(|derived| class["name"] == derived.as_str()));
                draft.also.classes.extend(derived);
            }
            Err(why) => refused.push(format!("the model uses `{}`: {why}", in_model(name))),
        }
    }
    if !refused.is_empty() {
        return Err(OperationError::invalid_input(format!("{}. Nothing was changed", refused.join("; "))));
    }
    Ok((draft.model, draft.also, draft.not_renamed))
}

// A line a rename couldn't be carried into, by its JSON Pointer.
#[derive(Serialize, JsonSchema)]
pub struct NotRenamedOutput {
    pub pointer: String,
    pub text: String,
}

/// Batches longer than this aren't replayed to name the change behind a refusal: each step reads
/// the whole model again.
const REPLAYED_MOST: usize = 300;

/// A batch replayed change by change, to name the change behind a refusal (spec issue 258, PR 2).
/// Only a refusal replays it, so a batch that applies costs nothing more.
struct Replay<'a> {
    start: &'a Value,
    user: bool,
    agent: &'a Option<String>,
    places: &'a LibraryPlaces,
    path: &'a str,
    library_classes: Vec<LibraryClass>,
    with_problems: bool,
    changes: &'a [Change],
    /// How a refusal names each change, as `changes/2 (connect)`.
    labels: &'a [String],
}

impl Replay<'_> {
    /// The model after each change, a change that can't apply leaving it as it was, as the batch
    /// went on past it.
    fn models(&self) -> Option<Vec<String>> {
        if self.changes.len() > REPLAYED_MOST {
            return None;
        }
        let mut draft = Draft { model: self.start.clone(), also: AlsoRemoved::default(), also_added: Vec::new(), user: self.user, agent: self.agent.clone(), folder: self.places.models_folder.clone(), path: self.path.to_string(), places: self.places.clone(), library_classes: self.library_classes.clone(), with_problems: self.with_problems, not_renamed: Vec::new(), renamed: Vec::new(), in_library: None };
        let mut models = Vec::with_capacity(self.changes.len());
        for change in self.changes {
            let before = draft.model.clone();
            if draft.apply(change.clone()).is_err() {
                draft.model = before;
            }
            models.push(draft.model.to_string());
        }
        Some(models)
    }

    fn named(&self, place: usize) -> String {
        self.labels[place].clone()
    }

    /// Names on each problem the change that made it: the last change before which the model
    /// didn't have it, by the problem's message and what it is about, since a pointer moves as
    /// the batch adds and removes. The model before the batch had none.
    fn blame(&self, problems: &mut [crate::ModelProblem]) {
        let Some(models) = self.models() else { return };
        let had: Vec<std::collections::HashSet<(Option<String>, String)>> = models
            .iter()
            .map(|model| match crabsim_model::load_with_libraries(model, self.places) {
                Ok(_) => Default::default(),
                Err(problems) => problems.into_iter().map(|problem| (problem.name, problem.message)).collect(),
            })
            .collect();
        for problem in problems.iter_mut() {
            let key = (problem.name.clone(), problem.message.clone());
            let made = (0..self.changes.len()).rev().find(|&place| place == 0 || !had[place - 1].contains(&key));
            problem.change = made.map(|place| self.named(place));
        }
    }

    /// For a batch refused for touching what the user agreed: the first change that touches
    /// each thing, as words to add to the refusal.
    fn agreed(&self, before: &crabsim_model::Model, me: &str) -> String {
        let Some(models) = self.models() else { return String::new() };
        let touched_by = |model: &String| crate::agreeing::touches(before, &crabsim_model::load_what_can_be_read(model).0, me);
        // What the whole batch touches, not what one change did and a later one put back.
        let in_the_end = models.last().map(touched_by).unwrap_or_default();
        let mut first: Vec<(String, usize)> = Vec::new();
        for (place, model) in models.iter().enumerate() {
            for touched in touched_by(model) {
                if in_the_end.contains(&touched) && !first.iter().any(|(earlier, _)| *earlier == touched) {
                    first.push((touched, place));
                }
            }
        }
        if first.is_empty() {
            return String::new();
        }
        let each: Vec<String> = first.iter().map(|(touched, place)| format!("{} {touched}", self.named(*place))).collect();
        format!(". By change: {}", each.join("; "))
    }
}

/// Refuses `change` as a conflict when it is to a draft whose text it gives as `was`, and the draft
/// reads otherwise in `model` now, as when its agent revised it since the user read it. A draft
/// that is gone is left to the change itself to refuse.
fn revised_since(model: &crabsim_model::Model, change: &Change) -> Result<(), OperationError> {
    let (Change::SetDraft { request, id, was: Some(was), .. } | Change::RemoveDraft { request, id, was: Some(was) }) = change else { return Ok(()) };
    let Some(now) = model.request(request).and_then(|found| found.drafts.iter().find(|draft| draft.id() == Some(id.as_str()))).and_then(|draft| draft.line.as_ref()) else {
        return Ok(());
    };
    let canonical = |text: &str| crabsim_model::expect::Check::parse(text).map_or_else(|_| text.trim().to_string(), |check| check.text());
    if canonical(&now.text) == canonical(was) {
        return Ok(());
    }
    Err(OperationError::new(
        ErrorKind::Conflict,
        format!("the draft `{id}` of {request} reads `{}` now, not `{was}` as you read it: it was revised since. Read it again and decide on your change from that", now.text),
    ))
}

// --- get_attributes ---

pub struct GetAttributes;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetAttributesInput {
    /// The model file, in the models folder, such as `line.json`.
    pub path: String,
    /// The instance or class, such as `{"instance": "Mill 1"}` or `{"class": "CNC mill"}`. A
    /// built-in class, such as `{"class": "Station"}`, gives the defaults.
    pub target: Target,
    /// Also the attributes set nowhere, and `model_hash` when it equals `file_hash`.
    #[serde(default)]
    pub all: bool,
}

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComesFrom {
    /// Set on the instance itself, which cuts its inheritance.
    Instance,
    /// From the class named in `class`, the nearest in the chain that sets it.
    Class,
    /// The built-in class's default.
    BuiltIn,
    /// Set nowhere, and with no default.
    NotSet,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AttributeValue {
    pub attribute: String,
    /// As a model file writes it. Left out when not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    pub from: ComesFrom,
    /// The class it comes from, when `from` is class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetAttributesOutput {
    pub path: String,
    /// SHA-256 of the file's bytes, for edit_model's `expected_hash`.
    pub file_hash: String,
    /// SHA-256 of the model in canonical form, as runs record it: left out when it equals
    /// `file_hash`, as for every file crabsim saved, unless `all` asks for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_hash: Option<String>,
    /// The file was changed outside crabsim, or crabsim never saved it: adopt_model before
    /// changing it.
    pub changed_outside: bool,
    pub built_in_class: String,
    /// Its classes, nearest first, ending with the built-in class.
    pub chain: Vec<String>,
    /// Every attribute its built-in class has, in a fixed order.
    pub attributes: Vec<AttributeValue>,
    /// An instance's stream, which with a run's seed gives its random numbers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<u64>,
    /// An instance's own position, if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Value>,
    /// An instance's successors, by exit: the order it offers MUs on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub successors: Option<Vec<String>>,
    /// An instance's predecessors, by entrance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub predecessors: Option<Vec<String>>,
    /// A conveyor's path worked out from its segments, read-only: where it starts and ends, how
    /// long it is, its bounds, its tightest bend and its steepest incline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<PathGeometry>,
    /// A cross conveyor instance's four sides, front, back, left and right, each with the
    /// connection at it, if any, and the destinations it lists as an exit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sides: Option<Vec<SideConnection>>,
    /// An Indexing table's figures, read-only: its dwell time, the longest place time, and its
    /// cycle, the dwell time and the index time, in which a full table passes on one MU.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<TableCycle>,
    /// Its observer's rows (ADR 0038 amended), every row that applies, its classes' and its own,
    /// each with where it comes from: what the window's On change table shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_change: Vec<ObserverRowOutput>,
}

/// One row of an observer as it applies to an instance or class.
#[derive(Serialize, JsonSchema)]
pub struct ObserverRowOutput {
    /// The attribute it observes, such as `failed`, `mus` or an MU class's `quality`.
    pub attribute: String,
    /// The row as a model file writes it: `{"function": …, "with": …}`, or "off".
    pub value: Value,
    /// `own` (its own row, on an attribute no class above observes), `inherited` (a class's, as
    /// it is), `replaces` (its own in place of a class's) or `off` (its own, switching a class's
    /// off). `restore_inheritance` on `on_change.<attribute>` takes back a replaced or off row.
    pub applies: String,
    /// The class whose row it inherits, replaces or switches off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
}

/// Every row that applies, as `get_attributes` gives them.
fn observer_rows(rows: Vec<crabsim_model::AppliedRow>) -> Vec<ObserverRowOutput> {
    use crabsim_model::Applies;
    rows.into_iter()
        .map(|row| {
            let value = row.call.map_or_else(|| json!("off"), |call| if call.with.is_empty() { json!({ "function": call.function }) } else { json!({ "function": call.function, "with": call.with }) });
            let (applies, class) = match row.applies {
                Applies::Own => ("own", None),
                Applies::Inherited(class) => ("inherited", Some(class)),
                Applies::Replaces(class) => ("replaces", Some(class)),
                Applies::Off(class) => ("off", Some(class)),
            };
            ObserverRowOutput { attribute: row.attribute, value, applies: applies.to_string(), class }
        })
        .collect()
}

/// An Indexing table's dwell time and cycle (ADR 0034), written as times are.
#[derive(Serialize, JsonSchema)]
pub struct TableCycle {
    pub dwell_time: String,
    pub cycle_time: String,
}

/// A cross conveyor's side (spec issue 148): what is connected there and which way, and the
/// destinations its exits list for it.
#[derive(Serialize, JsonSchema)]
pub struct SideConnection {
    /// `front`, `back`, `left` or `right`.
    pub side: String,
    /// `in` for an entry side, `out` for an exit side, `none` with nothing connected.
    pub way: String,
    /// The instance connected there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neighbour: Option<String>,
    /// The destinations the exits list for this side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exits: Vec<String>,
}

/// A conveyor's path worked out (spec issue 141), with its direction applied: `start` is where its
/// MUs enter and `end` where they leave. In metres and degrees, to a tenth of a millimetre.
#[derive(Serialize, JsonSchema)]
pub struct PathGeometry {
    /// Its length in 3D, rise included: what its MUs travel, and what sets how long they take.
    pub length: f64,
    /// Its length in plan, as laid out from above.
    pub plan_length: f64,
    pub start: PathPose,
    pub end: PathPose,
    /// The smallest rectangle along the axes, in plan, that holds its whole width.
    pub bounds: PathBounds,
    /// Its tightest bend's radius in plan, left out if it is straight throughout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tightest_radius: Option<f64>,
    /// Its steepest climb or fall, in degrees.
    pub steepest_incline_degrees: f64,
    /// Whether this is where it lies in the model: false for a class, or an instance with no
    /// position, whose path is laid from (0, 0) heading along its rotation.
    pub placed: bool,
}

/// A point on a path and which way MUs head there.
#[derive(Serialize, JsonSchema)]
pub struct PathPose {
    pub x: f64,
    pub y: f64,
    /// Its height, from the conveyor's position's z and the rises before it.
    pub z: f64,
    /// Which way MUs head there in plan, in degrees counter-clockwise from the x axis, as
    /// `rotation_degrees` turns, in (-180, 180].
    pub heading_degrees: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct PathBounds {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

/// A conveyor's path worked out as `resolved` lays it, from `position` if it has one.
fn path_geometry(resolved: &crabsim_model::Resolved, position: Option<crabsim::Position>) -> Option<PathGeometry> {
    let attributes = &resolved.attributes;
    let path = attributes.path.as_deref()?;
    let rotation = attributes.dimensions.map_or(0.0, |size| size.rotation_degrees);
    let at = position.unwrap_or(crabsim::Position { x: 0.0, y: 0.0, z: 0.0 });
    let laid = crabsim_model::path::Laid {
        origin: crabsim_model::path::Pose { x: at.x, y: at.y, z: at.z, heading_degrees: rotation },
        width: attributes.width.unwrap_or(0.6),
        direction: attributes.direction.unwrap_or_default(),
    };
    let geometry = crabsim_model::path::geometry(path, laid);
    let round = |value: f64| {
        let rounded = (value * 10_000.0).round() / 10_000.0;
        if rounded == 0.0 { 0.0 } else { rounded }
    };
    let pose = |pose: crabsim_model::path::Pose| PathPose { x: round(pose.x), y: round(pose.y), z: round(pose.z), heading_degrees: round(pose.heading_degrees) };
    let bounds = geometry.bounds;
    Some(PathGeometry {
        length: round(geometry.length),
        plan_length: round(geometry.plan_length),
        start: pose(geometry.start),
        end: pose(geometry.end),
        bounds: PathBounds { min_x: round(bounds.min_x), min_y: round(bounds.min_y), max_x: round(bounds.max_x), max_y: round(bounds.max_y) },
        tightest_radius: geometry.tightest_radius.map(round),
        steepest_incline_degrees: round(geometry.steepest_incline_degrees),
        placed: position.is_some(),
    })
}

impl Operation for GetAttributes {
    const NAME: &'static str = "get_attributes";
    const DESCRIPTION: &'static str = "Shows every attribute of an instance or class that is set, with its value as a model file writes it and where it comes from: `from` is instance (set on it), class (inherited, the class named) or built_in; `all: true` adds those set nowhere (not_set). It also gives the chain of classes, nearest first, an instance's stream, position, successors (by exit) and predecessors (by entrance), for a Conveyor its path's geometry (ends, length, bounds, tightest bend, steepest incline), for a CrossConveyor its sides with what each connects and lists, `on_change` rows with their sources, the file's file_hash, and the model_hash runs of it record when it differs. Use it to see why an object behaves as it does.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetAttributesInput;
    type Output = GetAttributesOutput;

    fn run(catalogue: &Catalogue, input: GetAttributesInput) -> Result<GetAttributesOutput, OperationError> {
        let (_, text) = read_file(catalogue, &input.path)?;
        crate::editing::note_read(catalogue, &input.path, &text);
        // Of a model with problems, what has a sound chain of classes (spec issue 353).
        let model = match crate::libraries::load(catalogue, Some(&input.path), &text) {
            Ok(model) => model,
            Err(_) if serde_json::from_str::<Value>(&text).is_ok() => crate::libraries::load_what_can_be_read(catalogue, Some(&input.path), &text).0,
            Err(problems) => return Err(OperationError::invalid_model(&format!("`{}`", input.path), &problems)),
        };
        let (resolved, class, instance) = match &input.target {
            Target::Instance(name) => {
                let index = model
                    .instances
                    .iter()
                    .position(|instance| &instance.name == name)
                    .ok_or_else(|| OperationError::not_found(format!("`{}` has no instance called `{name}`", input.path)))?;
                (model.resolve(index), model.instances[index].class.clone(), Some(&model.instances[index]))
            }
            Target::Class(name) => (model.resolve_class(name), name.clone(), None),
        };
        let unsound = || match missing_in_chain(&model, &class) {
            Some(missing) if missing != class || matches!(input.target, Target::Instance(_)) => OperationError::new(
                ErrorKind::InvalidModel,
                format!("`{}` has no class called `{missing}`, on the chain of classes of `{class}`, so its values can't be worked out: validate_model gives its problems", input.path),
            ),
            _ => OperationError::not_found(format!("`{}` has no class called `{class}`", input.path)),
        };
        let resolved = resolved.ok_or_else(unsound)?;
        let (chain, built_in) = model.chain(&class).ok_or_else(unsound)?;
        let mut chain: Vec<String> = chain.iter().map(|class| class.name.clone()).collect();
        if let Target::Class(name) = &input.target {
            chain.retain(|class| class != name);
        }
        // The model's own values for the built-in class, if any, are last in the chain already.
        if chain.last().map(String::as_str) != Some(built_in) {
            chain.push(built_in.to_string());
        }
        let values = resolved.attributes.to_json();
        let attributes = Attribute::ALL
            .into_iter()
            .filter(|attribute| attribute.applies_to(built_in))
            .map(|attribute| {
                let value = values.get(attribute.name()).cloned();
                let (from, class) = match (resolved.origin(attribute), &value) {
                    (Origin::Instance, _) => (ComesFrom::Instance, None),
                    (Origin::Class(class), _) => (ComesFrom::Class, Some(class.clone())),
                    (Origin::BuiltIn, Some(_)) => (ComesFrom::BuiltIn, None),
                    (Origin::BuiltIn, None) => (ComesFrom::NotSet, None),
                };
                AttributeValue { attribute: attribute.name().to_string(), value, from, class }
            })
            .filter(|value: &AttributeValue| input.all || value.from != ComesFrom::NotSet)
            // An observer's rows come in `on_change`, each with where it comes from, rather than
            // as the rows that call, all said to come from where the nearest was written.
            .filter(|value: &AttributeValue| input.all || value.attribute != Attribute::OnChange.name())
            .collect();
        let changed_outside = crate::editing::changed_outside(catalogue, &input.path, &text)?;
        let (file_hash, model_hash) = (hash(&text), hash(&model.save()));
        Ok(GetAttributesOutput {
            path: input.path,
            model_hash: (input.all || model_hash != file_hash).then_some(model_hash),
            file_hash,
            changed_outside,
            built_in_class: built_in.to_string(),
            chain,
            attributes,
            position: instance.and_then(|instance| instance.position).map(|position| {
                if position.z == 0.0 { json!({ "x": position.x, "y": position.y }) } else { json!({ "x": position.x, "y": position.y, "z": position.z }) }
            }),
            successors: instance.map(|instance| model.successors(&instance.name).into_iter().map(str::to_owned).collect()),
            predecessors: instance.map(|instance| model.predecessors(&instance.name).into_iter().map(str::to_owned).collect()),
            stream: instance.and_then(|instance| instance.stream),
            table: (built_in == "IndexingTable").then(|| {
                let (dwell, cycle) = crabsim_model::table_cycle(&resolved.attributes);
                TableCycle { dwell_time: crabsim::time::format_time_exact(dwell), cycle_time: crabsim::time::format_time_exact(cycle) }
            }),
            on_change: observer_rows(match &input.target {
                Target::Instance(name) => model.instances.iter().position(|instance| &instance.name == name).map(|index| model.observer_rows(index)).unwrap_or_default(),
                Target::Class(name) => model.class_observer_rows(name),
            }),
            geometry: (built_in == "Conveyor").then(|| path_geometry(&resolved, instance.and_then(|instance| instance.position))).flatten(),
            sides: instance.filter(|_| built_in == "CrossConveyor").map(|instance| {
                let listed = resolved.attributes.exits.clone().unwrap_or_default();
                crabsim_model::Side::ALL
                    .into_iter()
                    .map(|side| {
                        let out = model.connections.iter().find(|c| c.from == instance.name && c.from_side == Some(side)).map(|c| ("out", c.to.clone()));
                        let into = model.connections.iter().find(|c| c.to == instance.name && c.to_side == Some(side)).map(|c| ("in", c.from.clone()));
                        let (way, neighbour) = out.or(into).map_or(("none", None), |(way, neighbour)| (way, Some(neighbour)));
                        SideConnection { side: side.name().to_string(), way: way.to_string(), neighbour, exits: listed.get(&side).cloned().unwrap_or_default() }
                    })
                    .collect()
            }),
        })
    }
}

/// The first class on `class`'s chain that `model` hasn't, itself included, or none when the
/// chain ends at a built-in or goes round in a circle.
fn missing_in_chain(model: &crabsim_model::Model, class: &str) -> Option<String> {
    let mut at = class.to_string();
    for _ in 0..=model.classes.len() {
        if BUILT_IN_CLASSES.contains(&at.as_str()) {
            return None;
        }
        match model.class(&at) {
            Some(found) => at = found.parent.clone(),
            None => return Some(at),
        }
    }
    None
}

/// An end of a connection as the command language writes it: an instance's name, and for a cross
/// conveyor the side, such as `Cross.left`.
pub(crate) fn at_side(name: &str, side: &Option<String>) -> String {
    match side.as_deref().filter(|side| !side.is_empty()) {
        Some(side) => format!("{name}.{side}"),
        None => name.to_string(),
    }
}

/// The connections in `model` that can never be right, in words: one out of a Drain, one into a
/// Source and one from an object to itself (Marcus, 2026-12-22, on spec issue 353: crabsim must
/// not let anyone give a Drain a successor).
pub(crate) fn never_right(model: &crabsim_model::Model) -> Vec<String> {
    let built_in = |name: &str| model.instances.iter().find(|instance| instance.name == name).and_then(|instance| model.chain(&instance.class)).map(|(_, built_in)| built_in);
    model
        .connections
        .iter()
        .filter_map(|connection| {
            let (from, to) = (&connection.from, &connection.to);
            if from == to {
                Some(format!("`{from}` can't be its own successor"))
            } else if built_in(from) == Some("Drain") {
                Some(format!("`{from}` is a Drain, which takes MUs out of the model, so no connection can leave it, as `{from}` > `{to}` does"))
            } else if built_in(to) == Some("Source") {
                Some(format!("`{to}` is a Source, which creates MUs and can't take any in, as `{from}` > `{to}` would have it"))
            } else {
                None
            }
        })
        .collect()
}

/// Refuses `what` if the model it makes, `after`, has a connection that can never be right that
/// `before` didn't have, so a file holding one stays open to mending.
pub(crate) fn refuse_never_right(before: Option<&crabsim_model::Model>, after: &crabsim_model::Model, what: &str) -> Result<(), OperationError> {
    // Counted, so a rename of what one names isn't taken for a new one.
    let had = before.map(never_right).unwrap_or_default();
    let now = never_right(after);
    if now.len() <= had.len() {
        return Ok(());
    }
    let mut new: Vec<String> = now.iter().filter(|said| !had.contains(said)).cloned().collect();
    if new.is_empty() {
        new = now;
    }
    Err(OperationError::invalid_input(format!("{what} would make a connection that can never be right, which crabsim never saves: {}. Nothing was changed", new.join("; "))))
}
