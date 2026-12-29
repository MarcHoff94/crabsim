//! Changing a model through operations: the change core, which the change operations
//! (`edits.rs`), `run_commands` and `call_together` apply a batch of typed changes through to a
//! model file, all or nothing, and `get_attributes`, which shows an instance's or class's values
//! and where each comes from. See `docs/design/operation-catalogue.md`.
//!
//! A batch applies to the file's JSON in canonical form, and only its result is checked, by the
//! model file's own rules through `crabsim_model::load`. So a batch may pass through invalid
//! states, values are written and checked exactly as in a file, and a problem's pointer points
//! into the file the batch would have produced.

use crate::error::{ErrorKind, OperationError};
use crate::layouts::PlanPoint;
use crate::tables::CellInput;
use crate::model_files::read_file;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::{Attribute, LibraryPlaces, Origin, BUILT_IN_CLASSES};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<GetAttributes>(), entry::<crate::tables::GetRows>(), entry::<crate::tables::WriteRows>()]
}

/// The SHA-256 of a file's text, in hex. For a file crabsim saved, which is canonical, it equals
/// the `model_hash` the results store keeps for runs of it.
pub(crate) fn hash(text: &str) -> String {
    crate::reading::hash_once(text, |text| Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The SHA-256 of a valid model in canonical form, as runs record it, or none for an invalid one.
pub(crate) fn model_hash(catalogue: &crate::Catalogue, path: Option<&str>, text: &str) -> Option<String> {
    crate::libraries::read(catalogue, path, text).model_hash().map(str::to_string)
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
    /// Its id once agreed: left out, the first free of `e1`, `e2`…
    pub id: Option<String>,
    /// The line, such as `every Press.working_share since start >= 60%`.
    pub text: Option<String>,
    /// The scenarios it counts in, by name, at least one: the model's or this request's own. Left
    /// out with `replaces`, those of the line it replaces. None for a layout rule.
    pub scenarios: Option<Vec<String>>,
    /// What it takes for granted, such as "two shifts a day".
    pub assumptions: Option<String>,
    /// Where it comes from: a SysML element, a document or a person.
    pub source: Option<String>,
    /// The agreed line it replaces once accepted, by id.
    pub replaces: Option<String>,
    /// The agreed line it removes once accepted, by id: given alone.
    pub removes: Option<String>,
}

/// A row of a scenario (ADR 0043): which objects have which attribute at which value there.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangedValueInput {
    /// Every object that has the attribute, instead of `objects` and `classes`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<String>,
    /// Each reaches every object of it, also one with a value of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    /// Those left out again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<ExceptInput>,
    /// Such as `process_time`, `speed`, `mu_class`, `orders`, `breakdowns`, `availability` or
    /// `repair_time`, or an attribute of the user's own by its name.
    pub attribute: String,
    /// The failure profile meant, all of them by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Fixed, such as "45s" or "94%", relative, such as "-10%", "off" for `breakdowns`, or for
    /// `orders` and `detour` the name of another object, for `mu_class` an MU class's.
    pub value: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExceptInput {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
}

/// A scenario as an operation gives it (ADR 0043): the conditions a model is checked under.
/// Whatever is left out takes its default, or where it changes or replaces a scenario, stays as
/// that has it.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScenarioInput {
    /// Such as `A bad month`: expectations name it.
    pub name: String,
    /// How long it runs after the warm-up, such as "30d": a day by default, which `""` goes back
    /// to.
    pub length: Option<String>,
    /// None by default, which `""` goes back to.
    pub warm_up: Option<String>,
    /// Its number of runs, from 1 to 10,000: 10, or 1 where nothing is random, by default, which
    /// `0` goes back to.
    pub observations: Option<u32>,
    /// Whether it runs by itself, when a model is opened, released or before an experiment: by
    /// default only where nothing is random.
    pub runs_by_itself: Option<bool>,
    /// The values that differ from the model's, applied in order: every row, replacing those it
    /// had.
    #[schemars(with = "Option<Vec<Map<String, Value>>>")]
    pub changes: Option<Vec<ChangedValueInput>>,
}

/// A scenario a request proposes (ADR 0043): new, taking the place of the one `replaces` names, or
/// removing one, `removes` alone.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScenarioDraftInput {
    /// Left out with `replaces`, that scenario's.
    pub name: Option<String>,
    pub length: Option<String>,
    pub warm_up: Option<String>,
    pub observations: Option<u32>,
    pub runs_by_itself: Option<bool>,
    /// Every row, as syntax gives them with `kind` scenario.
    #[schemars(with = "Option<Vec<Map<String, Value>>>")]
    pub changes: Option<Vec<ChangedValueInput>>,
    /// The scenario whose place it takes once accepted, by name, keeping what you leave out.
    pub replaces: Option<String>,
    /// The scenario it removes once accepted, by name: given alone.
    pub removes: Option<String>,
}

impl ScenarioDraftInput {
    fn into_scenario(self) -> ScenarioInput {
        ScenarioInput { name: self.name.unwrap_or_default(), length: self.length, warm_up: self.warm_up, observations: self.observations, runs_by_itself: self.runs_by_itself, changes: self.changes }
    }
}

/// One change to a model, as the change operations, `run_commands` and `call_together` make
/// them, and as stored variants and recorded batches give them as JSON. Names are instance or
/// class names, and attribute values are written exactly as in a model file, such as `"0:45"`
/// for a time.
#[derive(Debug, Clone, Deserialize)]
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
    /// folder names it already, so this keeps one nothing is in (`add_folder`).
    AddFolder { folder: String },
    /// Removes a folder of the model's own that nothing is in, by its path, as `add_folder`.
    RemoveFolder { folder: String },
    /// Renames a folder of the model's own to another path, with every class and folder in it, so
    /// moving it is renaming it, as `add_folder`.
    RenameFolder { folder: String, to: String },
    /// Copies a class of a library the model uses into the model, unlinked, at its path in the
    /// library, with the classes of that library it derives from (`add_classes`' `copy_of`).
    CopyLibraryClass { name: String },
    /// Renames a class, or a folder with everything in it, whichever `name` is (spec issue 353,
    /// PR E4: `rename_class`). A class and a folder never share a path.
    RenamePath { name: String, to: String },
    /// Removes a class, or a folder: an empty one, or with `delete_dependents` everything in it
    /// and what depends on that (`remove_classes`).
    RemovePath {
        name: String,
        #[serde(default)]
        delete_dependents: bool,
    },
    /// Moves a class or a folder into `folder`, `""` the root, keeping its own name
    /// (`move_to_folder`).
    MoveToFolder { name: String, folder: String },
    /// Adds `name`, a copy of the class `copy_of`: the model's own, with its parent and values, or
    /// a library's, unlinked, with the classes of that library it derives from (`add_classes`).
    CopyClass { name: String, copy_of: String },
    /// Sets an attribute on an instance or class, which cuts its inheritance of it.
    /// `on_change.failed`: one row.
    SetAttribute { target: Target, attribute: String, value: Value },
    /// Removes an attribute set on an instance or class, so it inherits it again.
    RestoreInheritance { target: Target, attribute: String },
    /// Sets cells of a table or values of a list (ADR 0044), found as they stood before the change.
    SetCells { table: String, cells: Vec<CellInput> },
    /// Adds rows to a table or values to a list, before the row `before` or last, or in place of all
    /// it has.
    AddRows {
        table: String,
        rows: Vec<Value>,
        before: Option<Value>,
        #[serde(default)]
        replace: bool,
        /// The CSV file they are, noted as the table's `csv_file`.
        #[serde(default)]
        csv_file: Option<String>,
    },
    /// Removes rows of a table or values of a list.
    RemoveRows { table: String, rows: Vec<Value> },
    /// Puts the rows of a table or values of a list in the order these columns give (ADR 0047).
    SortRows { table: String, by: Vec<String> },
    /// Sets the model's own description, or removes it if left out.
    SetModelDescription { description: Option<String> },
    /// Has the model stand in `layout`, or in none if left out (ADR 0046): where, left out, stays
    /// as it is for the layout it stands in already, and is that layout's zero for another.
    UseLayout { layout: Option<String>, position: Option<PlanPoint>, rotation_degrees: Option<f64> },
    /// Adds an enum of the file's own (ADR 0044), or gives it these words in place of its own.
    /// None removes it, refused while an MU attribute is of it.
    SetEnum { name: String, words: Vec<String> },
    /// Renames an enum and every MU attribute's type naming it, or its word `word` with every
    /// value and line of an MU attribute of it.
    RenameEnum { name: String, word: Option<String>, to: String },
    /// For the user only: gives an instance another stream, which ends pairing with every earlier
    /// run of it. Not advised: crabsim gives each instance its stream when it's placed.
    SetStream { name: String, stream: u64 },
    /// For the user only: adds an expectation (ADR 0030) after the others, agreed at once: one
    /// line crabsim judges on its own in each of its `scenarios`, such as `every Press.working_share
    /// since start >= 60%` or `Buffer.mus always <= 20`. list_figures gives the figures with their
    /// units and scopes. `id` is left out for the first free of `e1`, `e2` and so on. An agent
    /// proposes lines as a request's drafts instead.
    AddExpectation {
        id: Option<String>,
        text: String,
        /// The scenarios it counts in, by name, at least one.
        scenarios: Option<Vec<String>>,
        /// What it takes for granted, such as "two shifts a day".
        assumptions: Option<String>,
        /// Where it comes from: a SysML element, a document or a person.
        source: Option<String>,
    },
    /// For the user only: changes what is given of an agreed expectation: its text, scenarios,
    /// assumptions or source, `""` removing the last two. An agent proposes a change as a request
    /// whose draft `replaces` it.
    SetExpectation { id: String, text: Option<String>, scenarios: Option<Vec<String>>, assumptions: Option<String>, source: Option<String> },
    /// For the user only: removes an agreed expectation. An agent proposes it as a request with a
    /// draft that `removes` it.
    RemoveExpectation { id: String },
    /// For the user only: adds a scenario (ADR 0043) after the others. An agent proposes one in a
    /// request's `scenarios`.
    AddScenario(ScenarioInput),
    /// For the user only: changes what is given of the scenario `name`, `to` renaming it, in the
    /// lines counting in it too.
    SetScenario {
        to: Option<String>,
        scenario: ScenarioInput,
    },
    /// For the user only: removes a scenario, refused while an expectation counts in it alone.
    RemoveScenario { name: String },
    /// Adds a request (ADR 0030), the only way an agent proposes lines: what the user wants, in
    /// `words`, exactly as the user said them, or for your own suggestion its `reason` instead;
    /// your precise `restatement`; and its `drafts`, each a line written as an expectation is,
    /// new, replacing an agreed line it names in `replaces`, or removing one, `removes` alone, and
    /// its `scenarios`, the same way. `id`
    /// is left out for the first free of `r1`, `r2` and so on. It waits for the user, who accepts
    /// it whole, asks for changes or declines it; accepted, its drafts become agreed expectations
    /// with the same ids. crabsim judges drafts too, but no scenario's verdict rests on them until
    /// then.
    /// `publish`: an own module, or your draft of `library`, as its next version.
    /// `use_library`: a library for the model to use, or a later version of one it uses; accepting
    /// it rewrites the model (get_library). `grant`: a library to edit, in its draft, while
    /// you hold the claim. `import_library`: a `.crablib` or folder in the models folder to
    /// install into crabsim. `discard_library_draft`: a library whose draft of the model's to throw
    /// away.
    AddRequest {
        id: Option<String>,
        words: Option<String>,
        reason: Option<String>,
        restatement: Option<String>,
        drafts: Option<Vec<DraftInput>>,
        scenarios: Option<Vec<ScenarioDraftInput>>,
        publish: Option<PublishInput>,
        use_library: Option<UseLibraryInput>,
        grant: Option<String>,
        import_library: Option<ImportLibraryInput>,
        discard_library_draft: Option<String>,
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
        scenarios: Option<Vec<String>>,
        assumptions: Option<String>,
        source: Option<String>,
        replaces: Option<String>,
        removes: Option<String>,
    },
    /// Changes what is given of a draft of the waiting request `request`, known by its `id`, or
    /// for a removal by the line it removes: its text, scenarios, assumptions, source or the agreed
    /// line it `replaces`, `""` removing any but the text. Only the agent that wrote
    /// the request, or the user, changes it. The user's change is noted in the request's thread,
    /// so the agent learns of it, and a batch of only the user's changes to drafts goes through
    /// the claim of the agent holding the file, as an answer does, without refusing the agent's
    /// next change.
    SetDraft {
        request: String,
        id: String,
        text: Option<String>,
        scenarios: Option<Vec<String>>,
        assumptions: Option<String>,
        source: Option<String>,
        replaces: Option<String>,
        /// The draft's text as you read it: the batch is refused as a conflict if it reads
        /// otherwise now, such as when its agent revised it since.
        was: Option<String>,
    },
    /// Removes a draft of the waiting request `request`, known by its `id`, or for a removal by
    /// the line it removes. `was` is as for set_draft.
    RemoveDraft { request: String, id: String, was: Option<String> },
    /// Adds a scenario to the waiting request `request`, as add_request's `scenarios` take it.
    AddScenarioDraft { request: String, scenario: ScenarioDraftInput },
    /// Changes what is given of the scenario `name` the waiting request `request` proposes, `to`
    /// renaming it in the request's drafts too, as SetDraft does a line.
    SetScenarioDraft {
        request: String,
        to: Option<String>,
        /// The scenario it replaces, `""` making it a new one.
        replaces: Option<String>,
        scenario: ScenarioInput,
    },
    /// Takes the scenario `name` out of the waiting request `request`, or its removal.
    RemoveScenarioDraft { request: String, name: String },
}

impl Change {
    /// Whether it adds or changes a scenario, the model's or one a request proposes.
    fn about_scenarios(&self) -> bool {
        match self {
            Change::AddScenario(_) | Change::SetScenario { .. } | Change::AddScenarioDraft { .. } | Change::SetScenarioDraft { .. } => true,
            Change::AddRequest { scenarios, .. } => scenarios.is_some(),
            _ => false,
        }
    }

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
            Change::SetCells { .. } => "set_cells",
            Change::AddRows { .. } => "add_rows",
            Change::RemoveRows { .. } => "remove_rows",
            Change::SortRows { .. } => "sort_rows",
            Change::SetModelDescription { .. } => "set_model_description",
            Change::UseLayout { .. } => "use_layout",
            Change::SetEnum { .. } => "set_enums",
            Change::RenameEnum { .. } => "rename_enum",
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
            Change::AddScenario(_) => "add_scenario",
            Change::SetScenario { .. } => "set_scenario",
            Change::RemoveScenario { .. } => "remove_scenario",
            Change::AddScenarioDraft { .. } => "add_scenario_draft",
            Change::SetScenarioDraft { .. } => "set_scenario_draft",
            Change::RemoveScenarioDraft { .. } => "remove_scenario_draft",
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
                    None if crate::tables::folded(value).is_some() => format!("[… {}]", crate::tables::rows_worded(value.as_array().map_or(0, Vec::len))),
                    None if observer_row(attribute).ok().flatten().is_some() => call(value).unwrap_or_else(|| value.to_string()),
                    None => value.to_string(),
                };
                format!("set {}.{attribute} {value}", name(target))
            }
            Change::RestoreInheritance { target, attribute } => format!("restore {}.{attribute}", name(target)),
            Change::SetCells { table, cells } => crate::tables::cells_worded(table, cells),
            Change::AddRows { table, rows, replace: true, csv_file, .. } => format!("replace the rows of {table} with {}{}", crate::tables::rows_worded(rows.len()), csv_file.as_ref().map_or(String::new(), |file| format!(" from {file}"))),
            Change::AddRows { table, rows, .. } => format!("add {} to {table}", crate::tables::rows_worded(rows.len())),
            Change::RemoveRows { table, rows } => crate::tables::removal_worded(table, rows),
            Change::SortRows { table, by } => crate::tables::sorting_worded(table, by),
            Change::SetModelDescription { description: Some(description) } => format!("describe the model as {description}"),
            Change::SetModelDescription { description: None } => "remove the model's description".to_string(),
            Change::UseLayout { layout: None, .. } => "stand in no layout".to_string(),
            Change::UseLayout { layout: Some(layout), position, rotation_degrees } => {
                let at = position.map(|position| format!(" at {} {}", position.x, position.y)).unwrap_or_default();
                let turned = rotation_degrees.map(|degrees| format!(" turned {degrees}°")).unwrap_or_default();
                format!("stand in the layout {layout}{at}{turned}")
            }
            Change::SetEnum { name, words } if words.is_empty() => format!("remove the enum {name}"),
            Change::SetEnum { name, words } => format!("enum {name}: {}", words.join(", ")),
            Change::RenameEnum { name, word: Some(word), to } => format!("rename {word} of the enum {name} to {to}"),
            Change::RenameEnum { name, word: None, to } => format!("rename the enum {name} to {to}"),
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
            Change::AddScenario(scenario) => format!("add the scenario {}", scenario.name),
            Change::SetScenario { to: Some(to), scenario } if *to != scenario.name => format!("rename the scenario {} to {to}", scenario.name),
            Change::SetScenario { scenario, .. } => format!("set the scenario {}{}", scenario.name, scenario.given()),
            Change::RemoveScenario { name } => format!("remove the scenario {name}"),
            Change::AddScenarioDraft { request, scenario } => match (&scenario.name, &scenario.replaces, &scenario.removes) {
                (_, _, Some(removes)) => format!("scenario in {request}: remove {removes}"),
                (Some(name), Some(replaces), _) if name != replaces => format!("scenario in {request}: {name}, replacing {replaces}"),
                (_, Some(replaces), _) => format!("scenario in {request}: change {replaces}"),
                (name, _, _) => format!("scenario in {request}: {}", name.as_deref().unwrap_or_default()),
            },
            Change::SetScenarioDraft { request, scenario, .. } => format!("set the scenario {} of {request}{}", scenario.name, scenario.given()),
            Change::RemoveScenarioDraft { request, name } => format!("remove the scenario {name} of {request}"),
        }
    }
}

impl ScenarioInput {
    /// The settings it gives, as a change words them: ` length=30d observations=40`.
    fn given(&self) -> String {
        let mut words = String::new();
        for (name, value) in [("length", &self.length), ("warm_up", &self.warm_up)] {
            if let Some(value) = value {
                words += &format!(" {name}={}", if value.is_empty() { "default" } else { value });
            }
        }
        if let Some(observations) = self.observations {
            words += &if observations == 0 { " observations=default".to_string() } else { format!(" observations={observations}") };
        }
        if let Some(by_itself) = self.runs_by_itself {
            words += &format!(" runs_by_itself={by_itself}");
        }
        if let Some(changes) = &self.changes {
            words += &format!(" with {} changed value{}", changes.len(), if changes.len() == 1 { "" } else { "s" });
        }
        words
    }

    /// Puts what it gives into `fields`, a scenario as the file writes it, or says which row can't
    /// be right whatever the model holds.
    fn put_into(self, fields: &mut Map<String, Value>) -> Result<(), Refusal> {
        for (key, value) in [("length", self.length), ("warm_up", self.warm_up)] {
            match value {
                Some(value) if value.is_empty() => {
                    fields.remove(key);
                }
                Some(value) => {
                    fields.insert(key.into(), json!(value));
                }
                None => {}
            }
        }
        match self.observations {
            Some(0) => {
                fields.remove("observations");
            }
            Some(observations) => {
                fields.insert("observations".into(), json!(observations));
            }
            None => {}
        }
        if let Some(by_itself) = self.runs_by_itself {
            fields.insert("runs_by_itself".into(), json!(by_itself));
        }
        if let Some(changes) = self.changes {
            for (row, change) in changes.iter().enumerate() {
                crabsim_model::Changeable::named(&change.attribute).and_then(|attribute| attribute.read(&change.value)).map_err(|why| format!("changes/{row}: {why}"))?;
            }
            fields.insert("changes".into(), json!(changes));
        }
        Ok(())
    }
}

/// Without `module`, your draft of `library`, which else defaults to the module's name (ADR 0040).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishInput {
    pub module: Option<String>,
    pub library: Option<String>,
}

/// `version` defaults to the newest installed (ADR 0040).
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

/// What depends on a class, by `Draft::dependents`.
struct Dependents {
    /// The class and those deriving from it.
    family: Vec<String>,
    derived: Vec<String>,
    instances: Vec<String>,
    /// The instances and classes whose own MU class is one of the family.
    making: Vec<String>,
    /// Each kind of dependence there is, in words.
    words: Vec<String>,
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
    /// What those classes declare that a renamed instance or class is carried into, attributes
    /// holding objects and tables (ADR 0044), and where the code modules are that say which
    /// parameters hold objects.
    library_names: crabsim_model::LibraryNames,
    /// The lines a rename couldn't be carried into (ADR 0041).
    not_renamed: Vec<crabsim_model::NotRenamed>,
    /// The classes renamed, in the order they were, each from its name to its new one.
    renamed: Vec<(String, String)>,
    /// The tables these changes gave rows of their own, which are for the columns they get.
    rows_given: Vec<String>,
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

/// What a rename in the model file at `path` has to know of the libraries and code modules it uses.
fn library_names(model: &crabsim_model::Model, places: &LibraryPlaces, path: &str) -> crabsim_model::LibraryNames {
    crabsim_model::LibraryNames { code: Some(model.code_files(&places.models_folder, Some(path))), ..model.library_names() }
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

    /// A request's discard_library_draft entry: an agent's, for a draft the model has and could do
    /// without, so what is in the way is the agent's to change before it asks.
    fn discard_library_draft(&self, library: String) -> Result<Value, Refusal> {
        if self.user {
            return Err("the user throws a library's draft away with discard_library_draft: a request for it is an agent's to make".to_string());
        }
        let (read, problems) = crabsim_model::load_with_libraries_what_can_be_read(&self.model.to_string(), &self.places);
        let start = Start { json: Some(self.model.clone()), from: None, read, problems };
        crate::library_drafts::without_draft(&self.places, &self.path, &start, &library).map_err(|error| error.message)?;
        Ok(json!({ "library": library }))
    }

    fn instances(&mut self) -> &mut Vec<Value> {
        self.model["instances"].as_array_mut().expect("a loaded model has instances")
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

    fn scenarios(&mut self) -> &mut Vec<Value> {
        let fields = self.model.as_object_mut().expect("a model is an object");
        fields.entry("scenarios").or_insert_with(|| json!([])).as_array_mut().expect("scenarios are a list")
    }

    fn scenario_names(&mut self) -> Vec<String> {
        self.scenarios().iter().filter_map(|scenario| scenario["name"].as_str().map(str::to_owned)).collect()
    }

    /// The scenario called `name`, by its place in the list.
    fn scenario(&mut self, name: &str) -> Result<usize, Refusal> {
        let names = self.scenario_names();
        names.iter().position(|found| found == name).ok_or_else(|| {
            if names.is_empty() { format!("there is no scenario `{name}`: the model has none") } else { format!("there is no scenario `{name}`: there are {}", quoted(&names)) }
        })
    }

    /// Refused for an agent, shown the request proposing it instead: the scenarios are the user's
    /// to change, as the agreed lines are (ADR 0043).
    fn scenarios_by_user(&self, what: &str, proposal: Value) -> Result<(), Refusal> {
        if self.user {
            return Ok(());
        }
        let instead = json!({ "change": "add_request", "reason": "<why>", "scenarios": [proposal] });
        Err(format!("only the user may {what} a scenario, as it says how what they agreed is checked: propose it in a request instead, for the user to answer: {instead}"))
    }

    /// The scenarios of the request at `index`, made if it has none.
    fn proposed_scenarios(&mut self, index: usize) -> &mut Vec<Value> {
        let fields = self.requests()[index].as_object_mut().expect("a request is an object");
        fields.entry("scenarios").or_insert_with(|| json!([])).as_array_mut().expect("scenarios are a list")
    }

    /// The scenario of the request at `index` called `name`, or its removal.
    fn proposed_scenario(&mut self, index: usize, name: &str) -> Result<usize, Refusal> {
        let request = self.requests()[index]["id"].as_str().unwrap_or_default().to_string();
        let names: Vec<String> = self.proposed_scenarios(index).iter().filter_map(|draft| draft.get("name").or(draft.get("removes")).and_then(Value::as_str).map(str::to_owned)).collect();
        names.iter().position(|found| found == name).ok_or_else(|| {
            if names.is_empty() { format!("`{request}` proposes no scenario `{name}`: it proposes none") } else { format!("`{request}` proposes no scenario `{name}`: it proposes {}", quoted(&names)) }
        })
    }

    /// A scenario a request proposes, as the file writes it. One that replaces another keeps of it
    /// what isn't given.
    fn scenario_draft_json(&mut self, input: ScenarioDraftInput) -> Result<Value, Refusal> {
        if let Some(removes) = &input.removes {
            if input.name.is_some() || input.replaces.is_some() || input.length.is_some() || input.warm_up.is_some() || input.observations.is_some() || input.runs_by_itself.is_some() || input.changes.is_some() {
                return Err("a request that removes a scenario gives `removes` alone: to change the scenario instead, give what changes with `replaces`".to_string());
            }
            self.scenario(removes)?;
            return Ok(json!({ "removes": removes }));
        }
        let mut fields = Map::new();
        if let Some(replaces) = &input.replaces {
            let index = self.scenario(replaces)?;
            fields = self.scenarios()[index].as_object().cloned().unwrap_or_default();
            fields.insert("replaces".into(), json!(replaces));
        }
        if let Some(name) = &input.name {
            fields.insert("name".into(), json!(name));
        }
        if !fields.contains_key("name") {
            return Err("a proposed scenario gives its `name`, or `replaces`, the scenario it changes, or `removes` alone".to_string());
        }
        input.into_scenario().put_into(&mut fields)?;
        Ok(Value::Object(fields))
    }

    /// The scenarios the new line `text` counts in, at least one, or a refusal naming those there
    /// are: `None` for a layout rule, which counts in none.
    fn counting_in(&mut self, text: &str, scenarios: Option<Vec<String>>) -> Result<Option<Vec<String>>, Refusal> {
        if is_layout_rule(text) {
            return match scenarios {
                Some(scenarios) if !scenarios.is_empty() => Err(format!("`{text}` is a layout rule, judged on the model itself without a run, so it counts in no scenario: leave `scenarios` out")),
                _ => Ok(None),
            };
        }
        match scenarios {
            Some(scenarios) if !scenarios.is_empty() => Ok(Some(scenarios)),
            _ => {
                let names = self.scenario_names();
                let there = if names.is_empty() { "The model has none yet: add one first, or propose one in the same request".to_string() } else { format!("The model has {}", quoted(&names)) };
                Err(format!("a line names the scenarios it counts in, in `scenarios`. {there}"))
            }
        }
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
            if input.id.is_some() || input.text.is_some() || input.replaces.is_some() || input.scenarios.is_some() || input.assumptions.is_some() || input.source.is_some() {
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
        // A line that takes another's place counts where that did, unless it says otherwise.
        let replaced = input.replaces.as_deref().and_then(|out| self.expectation(out).ok()).map(|at| self.expectations()[at]["scenarios"].clone());
        let kept = replaced.filter(|_| !is_layout_rule(&text)).and_then(|scenarios| serde_json::from_value(scenarios).ok());
        let scenarios = self.counting_in(&text, input.scenarios.or(kept))?;
        let mut draft = json!({ "id": id, "text": text });
        if let Some(scenarios) = scenarios {
            draft["scenarios"] = json!(scenarios);
        }
        for (key, value) in [("assumptions", input.assumptions), ("source", input.source), ("replaces", input.replaces)] {
            if let Some(value) = value {
                draft[key] = json!(value);
            }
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
    fn enums(&mut self) -> &mut Map<String, Value> {
        let enums = &mut self.model["enums"];
        if !enums.is_object() {
            *enums = json!({});
        }
        enums.as_object_mut().expect("just made one")
    }

    /// Refuses an enum the file doesn't define itself, naming those it does.
    fn own_enum(&mut self, name: &str) -> Result<(), Refusal> {
        self.not_a_librarys_enum(name)?;
        if self.enums().contains_key(name) {
            return Ok(());
        }
        let own: Vec<String> = self.enums().keys().cloned().collect();
        Err(match own.is_empty() {
            true => format!("there is no enum `{name}`: none is defined"),
            false => format!("there is no enum `{name}`: there {} {}", if own.len() == 1 { "is" } else { "are" }, quoted(&own)),
        })
    }

    fn not_a_librarys_enum(&self, name: &str) -> Result<(), Refusal> {
        match name.split_once(crabsim_model::PATH_SEPARATOR) {
            Some((library, own)) => Err(format!("`{name}` is an enum of the library `{library}`, which only its draft changes: set_enums with `library` \"{library}\" and the name `{own}`")),
            None => Ok(()),
        }
    }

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
        if let Some(table) = [from, to].into_iter().find(|end| self.built_in_of(end).is_some_and(crabsim_model::is_table)) {
            return Err(format!("`{table}` is a table, which MUs don't pass through: a line reads it, such as `Cycle times[this, mu.class]`"));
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

    /// The model as the changes so far leave it, what can be read of it.
    fn read(&self) -> crabsim_model::Model {
        crabsim_model::load_with_libraries_what_can_be_read(&self.model.to_string(), &self.places).0
    }

    /// Makes `change` to the rows of the table or list called `name`, those it inherits copied to it
    /// first, or with `replacing` to none.
    fn change_rows(&mut self, name: &str, replacing: bool, change: impl FnOnce(&crabsim_model::Model, &crabsim_model::OpenTable, &mut Vec<Value>) -> Result<(), String>) -> Result<(), Refusal> {
        let model = self.read();
        let table = model.open_table(name)?;
        let target = if table.instance { Target::Instance(table.owner.clone()) } else { Target::Class(table.owner.clone()) };
        let (attributes, _) = self.attributes(&target)?;
        let mut its = attributes.clone();
        change(&model, &table, crate::tables::rows_in(&table, &mut its, replacing)?)?;
        *attributes = its;
        Ok(())
    }

    /// Notes `file` as the CSV file the table `name` was last read from. One in an attribute of the user's
    /// own or in a cell has no such note.
    fn note_csv_file(&mut self, name: &str, file: String) -> Result<(), Refusal> {
        let table = self.read().open_table(name)?;
        if table.attribute == Attribute::Rows.name() && table.within.is_empty() {
            let target = if table.instance { Target::Instance(table.owner) } else { Target::Class(table.owner) };
            self.attributes(&target)?.0.insert(Attribute::CsvFile.name().to_string(), json!(file));
        }
        Ok(())
    }

    /// Carries each table's own rows into the columns it has now, where they aren't those it had in
    /// `before`, the model before its or a class's `columns` changed.
    fn carry_rows(&mut self, before: &crabsim_model::Model) {
        let after = self.read();
        let columns = |model: &crabsim_model::Model, class: bool, name: &str| {
            let resolved = if class { model.resolve_class(name) } else { model.instances.iter().position(|instance| instance.name == name).and_then(|index| model.resolve(index)) };
            resolved.filter(|resolved| resolved.built_in == "Table").map(|resolved| resolved.attributes.table_columns("Table"))
        };
        let given = std::mem::take(&mut self.rows_given);
        for (list, class) in [("instances", false), ("classes", true)] {
            for owner in self.model.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten() {
                let Some(name) = owner.get("name").and_then(Value::as_str).filter(|name| !given.iter().any(|given| given == name)).map(str::to_string) else { continue };
                let Some(rows) = owner.get_mut("attributes").and_then(|attributes| attributes.get_mut(Attribute::Rows.name())).and_then(Value::as_array_mut) else { continue };
                if let (Some(before), Some(after)) = (columns(before, class, &name), columns(&after, class, &name)) {
                    crate::tables::carried(rows, &before, &after);
                }
            }
        }
        self.rows_given = given;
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

    /// Whether a table's own rows hold the name of one of `family` anywhere, which tells apart the
    /// models worth reading whole for their orders.
    fn named_in_rows(&mut self, family: &[String]) -> bool {
        let named = |owner: &Value| {
            let rows = owner["attributes"][Attribute::Rows.name()].as_array();
            rows.into_iter().flatten().filter_map(Value::as_array).flatten().any(|cell| cell.as_str().is_some_and(|cell| family.iter().any(|name| name == cell)))
        };
        self.instances().iter().any(named) || self.classes().iter().any(named)
    }

    /// What derives from the class `name`, is of it or makes MUs of it, with the words for each.
    fn dependents(&mut self, name: &str) -> Dependents {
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
        let mut words = Vec::new();
        if !derived.is_empty() {
            words.push(format!("the classes {} derive from it", quoted(&derived)));
        }
        if !instances.is_empty() {
            words.push(format!("the instances {} are of it or of a class derived from it, with their connections", quoted(&instances)));
        }
        if !making.is_empty() {
            let verb = if making.len() == 1 { "makes" } else { "make" };
            words.push(format!("{} {verb} MUs of it or of a class derived from it, and would make the MUs they inherit", quoted(&making)));
        }
        Dependents { family, derived, instances, making, words }
    }

    /// Before the class `name` goes: refused, listing them, if classes derive from it,
    /// instances are of it or of one of those, or something makes MUs of them, unless
    /// `delete_dependents`, which removes those instances with their connections and the MU
    /// classes named. Gives the classes deriving from it, still to be removed.
    fn remove_dependents(&mut self, name: &str, delete_dependents: bool) -> Result<Vec<String>, Refusal> {
        let Dependents { family, derived, instances, making, words } = self.dependents(name);
        // Orders are what the user wants made, so they never go with a class.
        let ordering = if self.named_in_rows(&family) { self.read().ordering(&family) } else { Vec::new() };
        if !ordering.is_empty() {
            let have = if ordering.len() == 1 { "has" } else { "have" };
            return Err(format!("{} {have} orders of `{name}` or of a class derived from it: remove or change those rows first (remove_rows, set_cells)", quoted(&ordering)));
        }
        if !delete_dependents && !words.is_empty() {
            return Err(format!("{} depend on `{name}`: removing it would remove them too. Give `delete_dependents: true` to remove them all, or change them first", words.join(", and ")));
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
                self.instance(&name)?;
                self.new_instance_name(&to)?;
                let missed = crabsim_model::rename_in_file_with(&mut self.model, crabsim_model::Renamed::Instance, &name, &to, &self.library_names);
                self.not_renamed.extend(missed);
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
                self.class(&name)?;
                self.new_class_name(&to)?;
                self.renamed.push((name.clone(), to.clone()));
                let missed = crabsim_model::rename_in_file_with(&mut self.model, crabsim_model::Renamed::Class, &name, &to, &self.library_names);
                self.not_renamed.extend(missed);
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
                let tables = (attribute == Attribute::Columns.name()).then(|| self.read());
                if let (Target::Instance(name) | Target::Class(name), true) = (&target, attribute == Attribute::Rows.name()) {
                    self.rows_given.push(name.clone());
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
                if let Some(before) = tables {
                    self.carry_rows(&before);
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
                let tables = (attribute == Attribute::Columns.name()).then(|| self.read());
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
                        // The CSV file the rows were read from goes with them.
                        if attribute == Attribute::Rows.name() {
                            attributes.remove(Attribute::CsvFile.name());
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
                if let Some(before) = tables {
                    self.carry_rows(&before);
                }
            }
            Change::SetCells { table, cells } => self.change_rows(&table, false, |_, open, rows| crate::tables::set_cells(open, rows, &cells))?,
            Change::AddRows { table, rows: given, before, replace, csv_file } => {
                self.change_rows(&table, replace, |_, open, rows| crate::tables::add_rows(open, rows, &given, before.as_ref()))?;
                if let Some(file) = csv_file {
                    self.note_csv_file(&table, file)?;
                }
            }
            Change::RemoveRows { table, rows: given } => self.change_rows(&table, false, |_, open, rows| crate::tables::remove_rows(open, rows, &given))?,
            Change::SortRows { table, by } => self.change_rows(&table, false, |model, open, rows| crate::tables::sort_rows(model, open, rows, &by))?,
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
            Change::UseLayout { layout: None, .. } => {
                self.model.as_object_mut().expect("a model is an object").remove("layout");
            }
            Change::UseLayout { layout: Some(name), position, rotation_degrees } => {
                crate::layouts::refuse_missing(&self.folder, &name)?;
                let mut layout = match self.model.get("layout") {
                    Some(Value::Object(now)) if now.get("name").and_then(Value::as_str) == Some(name.as_str()) => now.clone(),
                    _ => Map::from_iter([("name".to_string(), json!(name))]),
                };
                if let Some(position) = position {
                    layout.insert("position".into(), json!(position));
                }
                if let Some(degrees) = rotation_degrees {
                    layout.insert("rotation_degrees".into(), json!(degrees));
                }
                self.model["layout"] = Value::Object(layout);
            }
            Change::AddExpectation { id, text, scenarios, assumptions, source } => {
                if !self.user {
                    // Shown the change that proposes it, filled from the line (spec issue 251).
                    let mut draft = json!({ "text": text });
                    if let Some(scenarios) = scenarios.as_ref().filter(|_| !is_layout_rule(&text)) {
                        draft["scenarios"] = json!(scenarios);
                    }
                    for (field, value) in [("assumptions", &assumptions), ("source", &source)] {
                        if let Some(value) = value {
                            draft[field] = json!(value);
                        }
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
                if let Some(scenarios) = self.counting_in(&text, scenarios)? {
                    expectation["scenarios"] = json!(scenarios);
                }
                for (key, value) in [("assumptions", assumptions), ("source", source)] {
                    if let Some(value) = value {
                        expectation[key] = json!(value);
                    }
                }
                self.expectations().push(expectation);
            }
            Change::SetExpectation { id, text, scenarios, assumptions, source } => {
                self.agreed_by_user("change")?;
                let index = self.expectation(&id)?;
                let fields = self.expectations()[index].as_object_mut().expect("an expectation is an object");
                set_line_fields(fields, text, scenarios, assumptions, source)?;
            }
            Change::RemoveExpectation { id } => {
                self.agreed_by_user("remove")?;
                let index = self.expectation(&id)?;
                self.expectations().remove(index);
            }
            Change::AddScenario(scenario) => {
                let mut fields = Map::from_iter([("name".to_string(), json!(scenario.name))]);
                scenario.clone().put_into(&mut fields)?;
                self.scenarios_by_user("add", Value::Object(fields.clone()))?;
                if self.scenario(&scenario.name).is_ok() {
                    return Err(format!("there is already a scenario `{}`: change it with set_scenario", scenario.name));
                }
                self.scenarios().push(Value::Object(fields));
            }
            Change::SetScenario { to, scenario } => {
                let name = scenario.name.clone();
                let mut given = Map::from_iter([("replaces".to_string(), json!(name))]);
                if let Some(to) = &to {
                    given.insert("name".into(), json!(to));
                }
                scenario.clone().put_into(&mut given)?;
                self.scenarios_by_user("change", Value::Object(given))?;
                let index = self.scenario(&name)?;
                scenario.put_into(self.scenarios()[index].as_object_mut().expect("a scenario is an object"))?;
                if let Some(to) = to.filter(|to| *to != name) {
                    if to.trim().is_empty() {
                        return Err("a scenario needs a name".to_string());
                    }
                    if self.scenario(&to).is_ok() {
                        return Err(format!("there is already a scenario `{to}`"));
                    }
                    let missed = crabsim_model::rename_in_file(&mut self.model, crabsim_model::Renamed::Scenario, &name, &to);
                    self.not_renamed.extend(missed);
                }
            }
            Change::RemoveScenario { name } => {
                self.scenarios_by_user("remove", json!({ "removes": name }))?;
                let index = self.scenario(&name)?;
                let named = |line: &Value| line["scenarios"].as_array().is_some_and(|scenarios| scenarios.iter().any(|named| named == name.as_str()));
                let alone = |line: &Value| named(line) && line["scenarios"].as_array().is_some_and(|scenarios| scenarios.iter().all(|named| named == name.as_str()));
                let only: Vec<String> = self.expectations().iter().filter(|line| alone(line)).filter_map(|line| line["id"].as_str().map(str::to_owned)).collect();
                if !only.is_empty() {
                    let (counts, it) = if only.len() == 1 { ("counts", "it") } else { ("count", "them") };
                    return Err(format!("{} {counts} in `{name}` alone: have {it} count in another scenario first (set_expectation), or remove {it}", quoted(&only)));
                }
                self.scenarios().remove(index);
                let leave = |line: &mut Value| {
                    if named(line) && !alone(line) {
                        line["scenarios"].as_array_mut().expect("it names scenarios").retain(|named| named != name.as_str());
                    }
                };
                self.expectations().iter_mut().for_each(leave);
                for request in self.requests().iter_mut().filter(|request| request.get("state").is_none()) {
                    request.get_mut("drafts").and_then(Value::as_array_mut).into_iter().flatten().for_each(leave);
                }
            }
            Change::AddRequest { id, words, reason, restatement, drafts, scenarios, publish, use_library, grant, import_library, discard_library_draft } => {
                if [publish.is_some(), use_library.is_some(), grant.is_some(), import_library.is_some(), discard_library_draft.is_some()].iter().filter(|given| **given).count() > 1 {
                    return Err("a request publishes a module, uses a library, asks a grant, imports libraries or throws a library's draft away, only one of them: add a request for each".to_string());
                }
                let import_library = import_library.map(|import| self.import_library(import)).transpose()?;
                let publish = publish.map(|publish| self.publish(publish)).transpose()?;
                let use_library = use_library.map(|using| self.use_library(using)).transpose()?;
                let grant = grant.map(|library| self.grant(library)).transpose()?;
                let discard = discard_library_draft.map(|library| self.discard_library_draft(library)).transpose()?;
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
                if let Some(discard) = discard {
                    request["discard_library_draft"] = discard;
                }
                self.requests().push(request);
                let index = self.requests().len() - 1;
                for scenario in scenarios.unwrap_or_default() {
                    let scenario = self.scenario_draft_json(scenario)?;
                    self.proposed_scenarios(index).push(scenario);
                }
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
            Change::AddDraft { request, id, text, scenarios, assumptions, source, replaces, removes } => {
                let index = self.revisable(&request)?;
                let draft = self.draft_json(DraftInput { id, text, scenarios, assumptions, source, replaces, removes })?;
                self.drafts(index).push(draft);
            }
            Change::SetDraft { request, id, text, scenarios, assumptions, source, replaces, was: _ } => {
                let index = self.revisable(&request)?;
                let at = self.draft_at(index, &id)?;
                let draft = self.drafts(index)[at].as_object_mut().expect("a draft is an object");
                if draft.contains_key("removes") {
                    return Err(format!("the draft removing `{id}` has nothing more to change: remove it with remove_draft and add another"));
                }
                set_line_fields(draft, text, scenarios, assumptions, source)?;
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
            Change::SetEnum { name, words } => {
                if words.is_empty() {
                    self.own_enum(&name)?;
                    let of_it = crabsim_model::enum_attributes_in_file(&mut self.model, &name);
                    if !of_it.is_empty() {
                        let of_it: Vec<String> = of_it.into_iter().map(|(class, attribute)| format!("{class}.{attribute}")).collect();
                        return Err(format!("the enum `{name}` is the type of {}: give them another type first", quoted(&of_it)));
                    }
                    self.enums().remove(&name);
                } else {
                    self.not_a_librarys_enum(&name)?;
                    self.enums().insert(name, json!(words));
                }
            }
            Change::RenameEnum { name, word: None, to } => {
                self.own_enum(&name)?;
                // Its own name in other capitals is no clash.
                if let Some(other) = self.enums().keys().find(|other| **other != name && other.eq_ignore_ascii_case(&to)) {
                    return Err(format!("there is an enum `{other}` already"));
                }
                if let Some(problem) = crabsim_model::types::enum_name_problem(&to) {
                    return Err(problem);
                }
                crabsim_model::rename_enum_in_file(&mut self.model, &name, &to);
            }
            Change::RenameEnum { name, word: Some(word), to } => {
                self.own_enum(&name)?;
                let words: Vec<String> = self.enums()[&name].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
                if !words.contains(&word) {
                    return Err(format!("`{word}` is no word of the enum `{name}`, which has {}", quoted(&words)));
                }
                if word != to && words.contains(&to) {
                    return Err(format!("`{to}` is a word of the enum `{name}` already"));
                }
                // Refused before a line is given it, which nothing could rename back.
                if let Some(problem) = crabsim_model::types::enum_word_problem(&to) {
                    return Err(problem);
                }
                let missed = crabsim_model::rename_enum_word_in_file(&mut self.model, &name, &word, &to);
                self.not_renamed.extend(missed);
            }
            Change::AddScenarioDraft { request, scenario } => {
                let index = self.revisable(&request)?;
                let scenario = self.scenario_draft_json(scenario)?;
                self.proposed_scenarios(index).push(scenario);
            }
            Change::SetScenarioDraft { request, to, replaces, scenario } => {
                let index = self.revisable(&request)?;
                let name = scenario.name.clone();
                let at = self.proposed_scenario(index, &name)?;
                let fields = self.proposed_scenarios(index)[at].as_object_mut().expect("a scenario is an object");
                if fields.contains_key("removes") {
                    return Err(format!("the removal of the scenario `{name}` has nothing more to change: take it out with remove_draft and add another"));
                }
                scenario.put_into(fields)?;
                match replaces {
                    Some(replaces) if replaces.is_empty() => {
                        fields.remove("replaces");
                    }
                    Some(replaces) => {
                        fields.insert("replaces".into(), json!(replaces));
                    }
                    None => {}
                }
                if let Some(to) = to.filter(|to| *to != name) {
                    fields.insert("name".into(), json!(to));
                    // The request's own lines counting in it follow.
                    for line in self.drafts(index).iter_mut() {
                        for named in line.get_mut("scenarios").and_then(Value::as_array_mut).into_iter().flatten().filter(|named| **named == name.as_str()) {
                            *named = json!(to);
                        }
                    }
                }
            }
            Change::RemoveScenarioDraft { request, name } => {
                let index = self.revisable(&request)?;
                let at = self.proposed_scenario(index, &name)?;
                self.proposed_scenarios(index).remove(at);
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

/// Sets what is given of an expectation's or a draft's line, `""` removing its assumptions or
/// source.
fn set_line_fields(fields: &mut Map<String, Value>, text: Option<String>, scenarios: Option<Vec<String>>, assumptions: Option<String>, source: Option<String>) -> Result<(), Refusal> {
    let rule = is_layout_rule(text.as_deref().or(fields.get("text").and_then(Value::as_str)).unwrap_or_default());
    match scenarios {
        Some(scenarios) if rule && !scenarios.is_empty() => return Err("a layout rule is judged on the model itself without a run, so it counts in no scenario: leave `scenarios` out".to_string()),
        // A line about a run that becomes one no longer counts where it did.
        _ if rule => drop(fields.remove("scenarios")),
        Some(scenarios) if scenarios.is_empty() => return Err("a line counts in one scenario at least: to take it out, remove it".to_string()),
        Some(scenarios) => drop(fields.insert("scenarios".into(), json!(scenarios))),
        None if text.is_some() && !fields.contains_key("scenarios") => return Err("it was a layout rule, which counts in no scenario: name those the new line counts in, in `scenarios`".to_string()),
        None => {}
    }
    for (key, value) in [("text", text), ("assumptions", assumptions), ("source", source)] {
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
    Ok(())
}

/// Whether `text` is a layout rule rather than a line about a run (ADR 0046).
fn is_layout_rule(text: &str) -> bool {
    crabsim_model::LayoutRule::parse(text).is_some()
}

/// Names in backquotes, with commas between.
pub(crate) fn quoted(names: &[String]) -> String {
    names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")
}

/// A model file as a batch of changes starts from (ADR 0041, spec issue 353, PR E2): a valid
/// file in canonical form, as before, or the JSON of a file with problems as it is, with those
/// problems and what can be read of it.
pub(crate) struct Start {
    /// Of a file with problems. A valid one's is worked out when asked for, since that takes
    /// longer on a large model than some changes to it.
    json: Option<Value>,
    /// What a valid file was read as.
    from: Option<std::sync::Arc<crate::reading::ReadText>>,
    pub read: crabsim_model::Model,
    /// The file's own problems: none for a valid file.
    pub problems: Vec<crabsim_model::Problem>,
}

impl Start {
    /// A valid model, in canonical form.
    pub(crate) fn valid(model: &crabsim_model::Model) -> Start {
        Start { json: None, from: None, read: model.clone(), problems: Vec::new() }
    }

    /// The file as JSON for changes to work on: of a valid model in canonical form, and otherwise
    /// as it is.
    pub(crate) fn json(&self) -> Value {
        match (&self.json, &self.from) {
            (Some(json), _) => json.clone(),
            (None, Some(from)) => from.canonical(),
            (None, None) => serde_json::from_str(&self.read.save()).expect("a saved model is JSON"),
        }
    }
}

/// Where `text`, the model file at `path`, starts a batch from. A file with problems is refused,
/// with its problems and naming write_model, only when changes can't be applied to it: it isn't
/// JSON, it is in an older format version (which only a valid file is converted from), or a part
/// changes work on hasn't the shape of a model's (`misshapen`).
pub(crate) fn start_of(catalogue: &Catalogue, path: &str, text: &str, operation: &str) -> Result<Start, OperationError> {
    let from = crate::libraries::read(catalogue, Some(path), text);
    if from.problems.is_empty() {
        return Ok(Start { from: Some(from.clone()), ..Start::valid(&from.model) });
    }
    let (read, problems) = (from.model.clone(), from.problems.clone());
    let refuse = |why: String| {
        let mut error = OperationError::invalid_model(&format!("`{path}`"), &problems);
        error.message = format!("{}, and {why}, so {operation} can't change it: fix it with write_model", error.message);
        error
    };
    if crate::layouts::is_layout_text(text) {
        return Err(OperationError::invalid_input(format!("`{path}` is a layout, not a model: set_layout changes it")));
    }
    let mut json: Value = serde_json::from_str(text).map_err(|_| refuse("it isn't JSON".to_string()))?;
    with_problems_converted(&mut json, &read, &problems);
    if json.get("format_version").and_then(Value::as_u64) != Some(crabsim_model::FORMAT_VERSION) {
        return Err(refuse(format!("it isn't in format version {}, which only a valid file is converted to", crabsim_model::FORMAT_VERSION)));
    }
    if let Some(part) = misshapen(&json) {
        return Err(refuse(format!("`{part}` hasn't the shape a model's has")));
    }
    Ok(Start { json: Some(json), from: None, read, problems })
}

/// The model `text` as JSON in the current format version, read as the file at `path`: converted
/// when it is an older one, also version 3 or 4 with problems, and otherwise as it is. `None` when it
/// isn't a JSON object.
pub(crate) fn in_current_form(catalogue: &Catalogue, path: &str, text: &str) -> Option<serde_json::Map<String, Value>> {
    let mut json: Value = serde_json::from_str(text).ok()?;
    if json.get("format_version").and_then(Value::as_u64) != Some(crabsim_model::FORMAT_VERSION) {
        match crate::libraries::load(catalogue, Some(path), text) {
            Ok(model) => json = serde_json::from_str(&model.save()).expect("a saved model is JSON"),
            Err(problems) => with_problems_converted(&mut json, &crate::libraries::load_what_can_be_read(catalogue, Some(path), text).0, &problems),
        }
    }
    match json {
        Value::Object(fields) => Some(fields),
        _ => None,
    }
}

/// Brings a file of format version 3 or 4 with problems, which only a valid file is otherwise
/// converted from, to the current one, so work on it goes on. Version 4 is read as it is: version
/// 5 only writes shares and types in a new way (ADR 0044). Version 3 is given the scenarios its
/// stages become (ADR 0043), not while something is wrong in what is converted, which would be
/// lost.
fn with_problems_converted(json: &mut Value, read: &crabsim_model::Model, problems: &[crabsim_model::Problem]) {
    const CONVERTED: [&str; 3] = ["expectations", "requests", "scenarios"];
    let in_converted = |problem: &crabsim_model::Problem| ["/expectations", "/requests", "/scenarios", "/stages"].iter().any(|part| problem.pointer.starts_with(part));
    if json.get("format_version").and_then(Value::as_u64) == Some(4) {
        json["format_version"] = json!(crabsim_model::FORMAT_VERSION);
        return;
    }
    if json.get("format_version").and_then(Value::as_u64) != Some(3) || misshapen(json).is_some() || problems.iter().any(in_converted) {
        return;
    }
    let mut converted: Value = serde_json::from_str(&read.save()).expect("a saved model is JSON");
    let fields = json.as_object_mut().expect("an object has a format version");
    fields.insert("format_version".into(), json!(crabsim_model::FORMAT_VERSION));
    fields.remove("stages");
    for part in CONVERTED {
        fields.remove(part);
        if let Some(value) = converted.get_mut(part) {
            fields.insert(part.to_string(), value.take());
        }
    }
}

/// The first part of a file with problems that changes can't work on, by its pointer: the file
/// isn't an object, `enums` isn't one of lists of words, a list of instances, classes, connections, expectations, requests or scenarios
/// isn't a list of objects, an item's `attributes` aren't an object, or a request's `drafts`,
/// `thread` or `scenarios` aren't a list of objects. Whatever else is wrong is a problem changes may leave or mend.
fn misshapen(json: &Value) -> Option<String> {
    let Some(root) = json.as_object() else { return Some(String::new()) };
    let list_of_objects = |value: &Value| value.as_array().is_some_and(|items| items.iter().all(Value::is_object));
    let list_of_words = |value: &Value| value.as_array().is_some_and(|words| words.iter().all(Value::is_string));
    if root.get("enums").is_some_and(|enums| !enums.as_object().is_some_and(|enums| enums.values().all(list_of_words))) {
        return Some("/enums".to_string());
    }
    for list in ["instances", "classes", "connections", "expectations", "requests", "scenarios"] {
        let Some(value) = root.get(list) else { continue };
        if !list_of_objects(value) {
            return Some(format!("/{list}"));
        }
        for (place, item) in value.as_array().into_iter().flatten().enumerate() {
            if item.get("attributes").is_some_and(|attributes| !attributes.is_object()) {
                return Some(format!("/{list}/{place}/attributes"));
            }
            for inner in ["drafts", "thread", "scenarios"].iter().filter(|_| list == "requests") {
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

/// Notes in the waiting requests' threads of a file's JSON with `problems` what `by` changed in
/// them from `before`, as `agreeing::note_changes` does on a valid model, while the requests read.
/// The file as it reads without its libraries.
pub(crate) fn note_changes_in(json: &mut Value, problems: &[crabsim_model::Problem], before: &crabsim_model::Model, by: &str, at: &str) -> crabsim_model::Model {
    let (mut read, _) = crabsim_model::load_what_can_be_read(&json.to_string());
    if !problems.iter().any(|problem| problem.pointer.starts_with("/requests")) && json.get("requests").is_some() {
        crate::agreeing::note_changes(before, &mut read, by, at);
        let saved: Value = serde_json::from_str(&read.save()).expect("a saved model is JSON");
        json["requests"] = saved.get("requests").cloned().unwrap_or_else(|| json!([]));
    }
    read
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
    /// must be valid. The window's for every change (`set_no_new_problems`).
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
    /// The problems of the file as saved: none for a valid model. Not those of its calls of code,
    /// which a change never checks, so what one leaves wrong there is said in the answer itself.
    pub problems: Vec<crabsim_model::Problem>,
    /// Of a valid model whose scenarios the changes touched: what keeps those from running.
    pub scenario_problems: Vec<crabsim_model::Problem>,
    /// Of a valid model: the agreed layout rules it doesn't meet, as `layout_rules::not_met` says.
    pub layout_rules: Vec<String>,
    /// Why undo can't take it back, if the history couldn't be written.
    pub cant_be_undone: Option<String>,
}

/// Applies `labelled`, changes each with how a refusal names it (`instances/3 (Mill 2)`), to the
/// model file `target.path`, all or nothing, as one step in its history worded as `wording` or
/// else its changes in the command language, under `rule`. `for_user` makes the changes the
/// user's in the agreed-lines guard, for an agent given the agreed-lines operations by its
/// profile; its history names the agent still. The claim, a file changed outside crabsim and
/// `expected_hash` are checked as for any change.
pub(crate) fn change_file(catalogue: &Catalogue, target: ChangeTarget<'_>, labelled: Vec<(String, Change)>, wording: Option<String>, rule: Rule, for_user: bool) -> Result<Changed, OperationError> {
    let path = target.path;
    let (labels, changes): (Vec<String>, Vec<Change>) = labelled.into_iter().unzip();
    let wording = wording.unwrap_or_else(|| worded(&changes));
    // The user changing drafts is part of answering (spec issue 172, PR 4): it goes through the
    // claim of the agent waiting for the answer, which keeps it, as an answer does.
    let drafts_only = catalogue.source().is_user() && !changes.is_empty() && changes.iter().all(|change| matches!(change, Change::SetDraft { .. } | Change::RemoveDraft { .. } | Change::SetScenarioDraft { .. } | Change::RemoveScenarioDraft { .. }));
    let mut editing = crate::editing::before_change_with(catalogue, path, target.expected_hash, drafts_only)?;
    let (_, text) = read_file(catalogue, path)?;
    let start = start_of(catalogue, path, &text, target.operation)?;
    let user = catalogue.source().is_user() || for_user;
    let agent = (!catalogue.source().is_user()).then(|| catalogue.client_name());
    let places = crate::libraries::places_for(catalogue, Some(path));
    let count = changes.len();
    // Kept to name the change behind a refusal (spec issue 258, PR 2), which replays the batch.
    let kept = changes.clone();
    let with_problems = !start.problems.is_empty();
    let replay = |count: usize| Replay { start: &start, user, agent: &agent, places: &places, path, library_classes: library_classes(&start.read), library_names: library_names(&start.read, &places, path), changes: &kept[..count], labels: &labels[..count] };
    let blamed = |mut error: OperationError| {
        if !error.problems.is_empty() {
            replay(count).blame(&mut error.problems, |text| match crabsim_model::load_with_libraries(text, &places) {
                Ok(_) => Default::default(),
                Err(problems) => problems.into_iter().map(|problem| (problem.name, problem.message)).collect(),
            });
            error.message += ", each with the change that made it";
        }
        error
    };
    let applied = apply_labelled(&start, labels.iter().cloned().zip(changes).collect(), user, agent.clone(), (&places, path.to_string())).map_err(blamed)?;
    let in_scenarios = |after: &crabsim_model::Model| {
        crate::wrong_types::refuse_in_scenarios(|| Some(start.read.clone()), after, "these changes").map_err(|mut error| {
            replay(count).blame(&mut error.problems, |text| crate::wrong_types::told_in_scenarios(&crabsim_model::load_with_libraries_what_can_be_read(text, &places).0).into_iter().collect());
            error
        })
    };
    // A connection that can never be right is never saved, whatever made it: a class changed to
    // a Drain's as much as a connection added (Marcus, 2026-12-22).
    if applied.model.is_err() {
        let json = applied.json.as_ref().expect("changes that leave problems give the file's JSON");
        let (after, _) = crabsim_model::load_with_libraries_what_can_be_read(&json.to_string(), &places);
        refuse_never_right(Some(&start.read), &after, "these changes")?;
        in_scenarios(&after)?;
        // Nor is a value of the wrong type (ADR 0044). The window's rule below refuses it with
        // every other new problem.
        if rule == Rule::SaveAny {
            use crate::wrong_types::{refuse, wrong_values};
            refuse(&wrong_values(&start.json(), &start.read), wrong_values(json, &after), "these changes").map_err(|mut error| {
                replay(count).blame(&mut error.problems, |text| {
                    let read = crabsim_model::load_with_libraries_what_can_be_read(text, &places).0;
                    let json = serde_json::from_str(text).unwrap_or_default();
                    wrong_values(&json, &read).into_iter().map(|wrong| (wrong.name, wrong.message)).collect()
                });
                error
            })?;
        }
    }
    if let Ok(after) = &applied.model {
        in_scenarios(after)?;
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
    let about_scenarios = kept.iter().any(Change::about_scenarios);
    let mut scenario_problems = Vec::new();
    let mut layout_rules = Vec::new();
    let mut saved = None;
    let keep_rules = |after: &crabsim_model::Model| match for_user {
        true => Ok(()),
        false => crate::layout_rules::guard(catalogue, path, &start.read, after, |breaks| replay(count).first(breaks)),
    };
    let (edited, next, problems) = match applied.model {
        Ok(mut model) => {
            crate::agreeing::note_changes(&start.read, &mut model, &by, &at);
            if about_scenarios {
                scenario_problems = model.scenario_problems();
            }
            keep_rules(&model)?;
            let next = crate::agreeing::next_step(catalogue, &model);
            let spliced = start.from.as_ref().filter(|_| applied.json.is_none()).and_then(|from| from.saved_with_folders(&model.folders));
            debug_assert!(spliced.as_ref().is_none_or(|spliced| *spliced == model.save()), "a save with other folders is the save of the model with them");
            let not_met = |edited: &str| crate::layout_rules::not_met(catalogue, &model, &hash(edited));
            let edited = match spliced {
                // The model read from the last save, with the folders this one has, is what
                // reading this one gives. After any other change it needn't be: a save leaves out
                // values that equal their default and sorts some lists.
                Some(edited) => {
                    layout_rules = not_met(&edited);
                    saved = Some(model);
                    edited
                }
                None => {
                    let edited = model.save();
                    layout_rules = not_met(&edited);
                    edited
                }
            };
            (edited, next, Vec::new())
        }
        Err(problems) => {
            let mut json = applied.json.expect("changes that leave problems give the file's JSON");
            keep_rules(&crabsim_model::load_with_libraries_what_can_be_read(&json.to_string(), &places).0)?;
            assign_streams(&mut json);
            // What changed in a waiting request is noted in its thread as on a valid file, while
            // the requests read.
            let read = note_changes_in(&mut json, &problems, &start.read, &by, &at);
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
    let mut files = editing.files(catalogue);
    files.write(path, &edited)?;
    files.keep();
    editing.record(&edited);
    if drafts_only {
        editing.carry_claim(&hash(&text), &hash(&edited));
    }
    let change = crate::history::Change { before: crate::history::Before::Text(&text), after: &edited, kind: crate::history::Kind::Change, wording };
    let cant_be_undone = crate::history::keep(catalogue, &editing, path, change);
    let file_hash = hash(&edited);
    if let Some(model) = saved {
        catalogue.last_read.keep_saved(&edited, model, &file_hash);
    }
    Ok(Changed { file_hash, also: applied.also, also_added: applied.also_added, not_renamed: applied.not_renamed, next, problems, scenario_problems, layout_rules, cant_be_undone })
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
        // As `call` refuses a change operation from the CLI while a window holds the folder.
        if self.source() == crate::Source::Cli && crate::ui_holds(&self.folder) {
            return Err(OperationError::new(
                ErrorKind::FolderInUse,
                "a crabsim window has this models folder open, so call_together is refused here: change models and who edits them in the window. Reading and running work here",
            ));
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
                    let applied = apply_labelled(&start, labelled.clone(), true, None, (&places, path.to_string()))?;
                    applied.model.unwrap_or_else(|_| crabsim_model::load_with_libraries_what_can_be_read(&applied.json.expect("changes that leave problems give the file's JSON").to_string(), &places).0)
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
    /// Always there with problems. Changes to a valid model's folders alone don't write it.
    pub json: Option<Value>,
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
    Draft { library_names: library_names(&start.read, places, &path), model: start.json(), also: AlsoRemoved::default(), also_added: Vec::new(), user, agent, folder: places.models_folder.clone(), path, places: places.clone(), library_classes: library_classes(&start.read), not_renamed: Vec::new(), renamed: Vec::new(), rows_given: Vec::new(), in_library: None }
}

/// The problems `start`'s file has, which changes to it may keep: its own, and where `changes`
/// rename things, the same problems under the new names, those of the file with only its renames
/// made, so renaming what has a problem isn't refused for it (spec issue 353).
pub(crate) fn had_problems(start: &Start, changes: &[Change], user: bool, agent: &Option<String>, (places, path): (&LibraryPlaces, &str)) -> Vec<crabsim_model::Problem> {
    let renames: Vec<Change> = changes.iter().filter(|change| matches!(change, Change::RenameInstance { .. } | Change::RenameClass { .. } | Change::RenameFolder { .. } | Change::RenamePath { .. } | Change::MoveToFolder { .. } | Change::RenameEnum { .. })).cloned().collect();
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

/// The folders `changes` leave a valid model with, when they apply and touch nothing but its
/// folders: made to its classes' names alone, so a large model isn't written and read again for
/// an empty folder. `None` leaves the changes, and any refusal of them, to be made to the whole.
fn folders_alone(start: &Start, changes: &[(String, Change)], user: bool, agent: &Option<String>, (places, path): (&LibraryPlaces, &str)) -> Option<Vec<String>> {
    let about_folders = |change: &Change| matches!(change, Change::AddFolder { .. } | Change::RemoveFolder { .. } | Change::RemovePath { .. });
    if !start.problems.is_empty() || !changes.iter().all(|(_, change)| about_folders(change)) {
        return None;
    }
    let read = &start.read;
    let names = crabsim_model::Model {
        classes: read.own_classes().map(|class| crabsim_model::Class::new(&class.name, &class.parent)).collect(),
        folders: read.folders.clone(),
        libraries: read.libraries.clone(),
        version_choices: read.version_choices.clone(),
        ..Default::default()
    };
    let mut draft = draft_of(&Start::valid(&names), user, agent.clone(), (places, path.to_string()));
    draft.library_classes = library_classes(read);
    let classes = draft.classes().clone();
    for (_, change) in changes {
        draft.apply(change.clone()).ok()?;
    }
    if *draft.classes() != classes {
        return None;
    }
    // Read back from a save, so they are the folders a save keeps.
    let names = crabsim_model::load_with_libraries(&draft.model.to_string(), places).ok()?;
    crabsim_model::load_with_libraries(&names.save(), places).ok().map(|names| names.folders)
}

/// `apply_to`, each change with how a refusal names it.
pub(crate) fn apply_labelled(start: &Start, changes: Vec<(String, Change)>, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Result<Applied, OperationError> {
    for (_, change) in &changes {
        revised_since(&start.read, change)?;
    }
    if let Some(folders) = folders_alone(start, &changes, user, &agent, (places, &path)) {
        let model = crabsim_model::Model { folders, ..start.read.clone() };
        return Ok(Applied { json: None, model: Ok(model), also: AlsoRemoved::default(), also_added: Vec::new(), not_renamed: Vec::new() });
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
    Ok(Applied { json: Some(draft.model), model, also: draft.also, also_added: draft.also_added, not_renamed: draft.not_renamed })
}

/// What class changes made of the model's draft of a library (spec issue 353, PR E6).
pub(crate) struct AppliedToDraft {
    /// The draft's `library.json` with its classes, folders and enums as the changes leave them.
    pub file: Value,
    /// The classes renamed or moved, in the order they were, by their paths in the library.
    pub renamed: Vec<(String, String)>,
    pub also: AlsoRemoved,
}

/// What `changes` make of `file`, the `library.json` of the model's draft of `library`, all or
/// nothing: its classes, folders and enums change as a model's own do, and the classes of the libraries
/// it builds on, `library_classes` by their paths in it with what renaming has to know of them, stay as they are. A library sets no
/// values on a built-in class and copies only its own classes. A refusal names every change that
/// can't apply. Nothing is saved.
pub(crate) fn apply_to_draft(library: &str, file: &Value, (library_classes, library_names): (Vec<LibraryClass>, crabsim_model::LibraryNames), changes: Vec<(String, Change)>, user: bool, agent: Option<String>, (places, path): (&LibraryPlaces, String)) -> Result<AppliedToDraft, OperationError> {
    let own = json!({ "classes": file.get("classes").cloned().unwrap_or_else(|| json!([])), "folders": file.get("folders").cloned().unwrap_or_else(|| json!([])), "enums": file.get("enums").cloned().unwrap_or_else(|| json!({})), "instances": [], "connections": [] });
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
        library_names,
        not_renamed: Vec::new(),
        renamed: Vec::new(),
        rows_given: Vec::new(),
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
    match draft.model["enums"].take() {
        Value::Object(enums) if enums.is_empty() => fields.remove("enums"),
        enums => fields.insert("enums".to_string(), enums),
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
        let missed = crabsim_model::rename_in_file_with(&mut draft.model, crabsim_model::Renamed::Class, &in_model(from), &in_model(to), &draft.library_names);
        draft.library_names.rename_class(&in_model(from), &in_model(to));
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

/// What of the model `start` holds uses the class `name` of its draft of `library`, a path in the
/// library, in words: what is of it, derives from it or makes MUs of it, or else that a line, rule
/// or other value names it. `None` when nothing does. What an answered request says is its record.
pub(crate) fn uses_of_draft_class(start: &Start, library: &str, name: &str, places: &LibraryPlaces, path: &str) -> Option<String> {
    let class = format!("{library}{}{name}", crabsim_model::PATH_SEPARATOR);
    let mut draft = draft_of(start, true, None, (places, path.to_string()));
    let depends = draft.dependents(&class);
    if !depends.words.is_empty() {
        return Some(format!("{} depend on `{class}`", depends.words.join(", and ")));
    }
    let before = draft.model.clone();
    let missed = crabsim_model::rename_in_file_with(&mut draft.model, crabsim_model::Renamed::Class, &class, &format!("{class} (going)"), &draft.library_names);
    (draft.model != before || !missed.is_empty()).then(|| format!("a rule, a line or another value names `{class}`"))
}

// A line, or a value given to code, a rename couldn't be carried into, by its JSON Pointer.
#[derive(Serialize, JsonSchema)]
pub struct NotRenamedOutput {
    pub pointer: String,
    pub text: String,
}

impl From<crabsim_model::NotRenamed> for NotRenamedOutput {
    fn from(missed: crabsim_model::NotRenamed) -> NotRenamedOutput {
        NotRenamedOutput { pointer: missed.pointer, text: missed.text }
    }
}

/// Batches longer than this aren't replayed to name the change behind a refusal: each step reads
/// the whole model again.
const REPLAYED_MOST: usize = 300;

/// A batch replayed change by change, to name the change behind a refusal (spec issue 258, PR 2).
/// Only a refusal replays it, so a batch that applies costs nothing more.
struct Replay<'a> {
    start: &'a Start,
    user: bool,
    agent: &'a Option<String>,
    places: &'a LibraryPlaces,
    path: &'a str,
    library_classes: Vec<LibraryClass>,
    library_names: crabsim_model::LibraryNames,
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
        let mut draft = Draft { model: self.start.json(), also: AlsoRemoved::default(), also_added: Vec::new(), user: self.user, agent: self.agent.clone(), folder: self.places.models_folder.clone(), path: self.path.to_string(), places: self.places.clone(), library_classes: self.library_classes.clone(), library_names: self.library_names.clone(), not_renamed: Vec::new(), renamed: Vec::new(), rows_given: Vec::new(), in_library: None };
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
    ///
    /// `of` finds such problems in a model's text, each by what it is about and its message.
    fn blame(&self, problems: &mut [crate::ModelProblem], of: impl Fn(&str) -> std::collections::HashSet<(Option<String>, String)>) {
        let Some(models) = self.models() else { return };
        let had: Vec<_> = models.iter().map(|model| of(model)).collect();
        for problem in problems.iter_mut() {
            let key = (problem.name.clone(), problem.message.clone());
            let made = (0..self.changes.len()).rev().find(|&place| place == 0 || !had[place - 1].contains(&key));
            problem.change = made.map(|place| self.named(place));
        }
    }

    /// For a batch of several changes: the first after which the model `breaks` something.
    fn first(&self, breaks: &dyn Fn(&crabsim_model::Model) -> bool) -> Option<String> {
        let models = if self.changes.len() > 1 { self.models()? } else { return None };
        let broken = |model: &String| breaks(&crabsim_model::load_with_libraries_what_can_be_read(model, self.places).0);
        models.iter().position(broken).map(|place| self.named(place))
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
    let canonical = |text: &str| match crabsim_model::LayoutRule::parse(text) {
        Some(Ok(rule)) => rule.text(),
        _ => crabsim_model::expect::Check::parse(text).map_or_else(|_| text.trim().to_string(), |check| check.text()),
    };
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
    /// Such as `line.json`.
    pub path: String,
    /// An instance or a class: a built-in one gives the defaults.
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
    /// What its value is, by crabsim's types (syntax, kind `types`), whichever way it is given:
    /// `Time`, `Int or unlimited`, `List<{at: Object, process_time: Time}>`. A value of another
    /// type is refused. Of a long one only its fields' names, unless `all` asks for all of it.
    #[serde(rename = "type")]
    pub value_type: String,
    /// The words it may be, for a type that is a fixed list of them, such as `StationStart`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Besides a fixed value, how it may be given: `lines` (when/then), `table` (a cell of one),
    /// `function` (of a code module) or `strategy` (one of crabsim's own).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub given_by: Vec<&'static str>,
    /// As a model file writes it. Left out when not set, or for long `rows`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// How many `rows` there are, when they are too long to give here: get_rows reads them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    pub from: ComesFrom,
    /// The class it comes from, when `from` is class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
}

/// An attribute of the user's own as an instance or class has it (ADR 0044): read as
/// `this.<attribute>`, set by its name like any other.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OwnAttributeValue {
    pub attribute: String,
    #[serde(rename = "type")]
    pub value_type: String,
    /// The words of its enum, when its type is one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// The value it starts a run with: `""` for a text or an object is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// In place of a long table's or list's value, how many rows it has: get_rows reads them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// `built_in` when no class gives one, so it is its type's own, such as 0 or false.
    pub from: ComesFrom,
    /// The class it comes from, when `from` is class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// The class whose `own_attributes` declares it, where its type is changed.
    pub declared_by: String,
}

#[derive(Serialize, JsonSchema)]
pub struct GetAttributesOutput {
    pub path: String,
    /// SHA-256 of the file's bytes, for a change's `expected_hash`.
    pub file_hash: String,
    /// SHA-256 of the model in canonical form, as runs record it: left out when it equals `file_hash`, unless `all` asks for it.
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
    /// The attributes of the user's own its classes declare, an MU class's too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<OwnAttributeValue>,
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
    /// The attribute it observes, such as `failed` or `mus`, or one of the user's own, an object's
    /// or an MU's.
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
    const DESCRIPTION: &'static str = "Shows every attribute of an instance or class that is set, with its type, its value as a model file writes it and where it comes from: `from` is instance (set on it), class (inherited, the class named) or built_in; `all: true` adds those set nowhere (not_set). It also gives the chain of classes, nearest first, an instance's stream, position, successors (by exit) and predecessors (by entrance), for a Conveyor its path's geometry (ends, length, bounds, tightest bend, steepest incline), for a CrossConveyor its sides with what each connects and lists, `on_change` rows with their sources, attributes of the user's own (`own`), the file's file_hash, and the model_hash runs of it record when it differs.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = GetAttributesInput;
    type Output = GetAttributesOutput;

    fn run(catalogue: &Catalogue, input: GetAttributesInput) -> Result<GetAttributesOutput, OperationError> {
        let (_, text) = read_file(catalogue, &input.path)?;
        crate::editing::note_read(catalogue, &input.path, &text);
        // Of a model with problems, what has a sound chain of classes (spec issue 353).
        let read = crate::libraries::read(catalogue, Some(&input.path), &text);
        if !read.problems.is_empty() && serde_json::from_str::<Value>(&text).is_err() {
            return Err(OperationError::invalid_model(&format!("`{}`", input.path), &read.problems));
        }
        let model = &read.model;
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
        let unsound = || match missing_in_chain(model, &class) {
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
        // The model's own values for `Order list` come before what crabsim gives one, under one name.
        chain.dedup();
        // The model's own values for the built-in class, if any, are last in the chain already.
        if chain.last().map(String::as_str) != Some(built_in) {
            chain.push(built_in.to_string());
        }
        let mut resolved = resolved;
        let long = resolved.attributes.rows.as_deref().and_then(crate::tables::folded_unwritten);
        if long.is_some() {
            resolved.attributes.rows = None;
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
                let kind = attribute.value_type(built_in);
                let count = if attribute == Attribute::Rows { long.or_else(|| value.as_ref().and_then(crate::tables::folded)) } else { None };
                AttributeValue {
                    attribute: attribute.name().to_string(),
                    value_type: if input.all { kind.gives.to_string() } else { short_type(&kind.gives) },
                    words: match kind.gives.single() {
                        Some(crabsim_model::Type::Enum(name)) => model.enum_words(name).unwrap_or_default(),
                        _ => Vec::new(),
                    },
                    given_by: kind.ways.iter().map(|way| way_name(*way)).collect(),
                    value: value.filter(|_| count.is_none()),
                    count,
                    from,
                    class,
                }
            })
            .filter(|value: &AttributeValue| input.all || value.from != ComesFrom::NotSet)
            // An observer's rows come in `on_change`, each with where it comes from, rather than
            // as the rows that call, all said to come from where the nearest was written.
            .filter(|value: &AttributeValue| input.all || value.attribute != Attribute::OnChange.name())
            // Attributes of the user's own come in `own`: this is every class's declarations as
            // one, and what an instance of its own gives as their defaults.
            .filter(|value: &AttributeValue| value.attribute != Attribute::OwnAttributes.name() || (input.all && matches!(input.target, Target::Class(_))))
            .collect();
        // Their values as a file writes them.
        let long = |own: &crabsim_model::OwnResolved| match &own.value {
            crabsim_model::OwnValue::List(rows) if own.table.is_some() => crate::tables::folded_unwritten(rows),
            _ => None,
        };
        let given = crabsim_model::Attributes { own_values: resolved.own.iter().filter(|own| long(own).is_none()).map(|own| (own.name.clone(), own.value.clone())).collect(), ..Default::default() }.to_json();
        let own = resolved
            .own
            .iter()
            .map(|own| {
                let (from, class) = match &own.origin {
                    Origin::Instance => (ComesFrom::Instance, None),
                    Origin::Class(class) => (ComesFrom::Class, Some(class.clone())),
                    Origin::BuiltIn => (ComesFrom::BuiltIn, None),
                };
                let value = given.get(&own.name).cloned().unwrap_or_default();
                let count = long(own).or_else(|| own.table.as_ref().and_then(|_| crate::tables::folded(&value)));
                OwnAttributeValue {
                    attribute: own.name.clone(),
                    value_type: own.kind.to_string(),
                    words: match &own.kind {
                        crabsim_model::Type::Enum(name) => model.enum_words(name).unwrap_or_default(),
                        _ => Vec::new(),
                    },
                    value: count.is_none().then_some(value),
                    count,
                    from,
                    class,
                    declared_by: own.declared_by.clone(),
                }
            })
            .collect();
        let changed_outside = crate::editing::changed_outside(catalogue, &input.path, &text)?;
        let (file_hash, model_hash) = (hash(&text), read.saved_hash().to_string());
        Ok(GetAttributesOutput {
            path: input.path,
            model_hash: (input.all || model_hash != file_hash).then_some(model_hash),
            file_hash,
            changed_outside,
            built_in_class: built_in.to_string(),
            chain,
            attributes,
            own,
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

/// The longest type said whole.
const TYPE_LENGTH: usize = 80;

/// A type as `get_attributes` gives it: whole when short, and otherwise its fields' names.
fn short_type(kind: &crabsim_model::ValueType) -> String {
    use crabsim_model::ValueType;
    fn names(kind: &ValueType) -> String {
        match kind {
            ValueType::List(of) => format!("List<{}>", names(of)),
            ValueType::Fields(known, None) => format!("{{{}}}", known.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")),
            kind => kind.to_string(),
        }
    }
    let whole = kind.to_string();
    if whole.len() <= TYPE_LENGTH { whole } else { names(kind) }
}

pub(crate) fn way_name(way: crabsim_model::Way) -> &'static str {
    match way {
        crabsim_model::Way::Lines => "lines",
        crabsim_model::Way::Table => "table",
        crabsim_model::Way::Function => "function",
        crabsim_model::Way::Strategy => "strategy",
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
/// Source, one from an object to itself and one to or from a table (Marcus, 2026-12-22, on spec issue 353: crabsim must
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
                let table = [from, to].into_iter().find(|end| built_in(end).is_some_and(crabsim_model::is_table))?;
                Some(format!("`{table}` is a table, which MUs don't pass through, as `{from}` > `{to}` would have it"))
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
