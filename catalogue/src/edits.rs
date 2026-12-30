//! The change operations (ADR 0041, spec issue 353, PR E4): one action each, taking lists where
//! an action is done to several things, each turned into the change core's `Change`s and applied
//! through `edit::change_file`, all of a call or none of it. An agent's call is saved whatever
//! problems it leaves, so a model may have problems between two calls; the answer says whether it
//! is valid and how many problems it has, which validate_model gives. The window keeps *no new
//! problems* (`Catalogue::set_no_new_problems`).

use crate::drafts::Given;
use crate::edit::{change_file, AlsoRemoved, Change, ChangeTarget, ChangedValueInput, Changed, DraftInput, ScenarioDraftInput, ScenarioInput, NotRenamedOutput, Position, PublishInput, Target, ImportLibraryInput, UseLibraryInput};
use crate::layouts::PlanPoint;
use crate::tables::{AddRows, RemoveRows, SetCells, SortRows};
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation, OperationError};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Every change operation, for the catalogue's entries and for wording a call.
macro_rules! change_operations {
    ($($operation:ident),* $(,)?) => {
        pub(crate) fn entries() -> Vec<Entry> {
            vec![$(entry::<$operation>()),*]
        }

        /// A call of the change operation `name` in the command language, a line for each change
        /// it asks for, as the change history words it, such as `connect Split > Drill`, for
        /// front-ends showing what an agent asks to change, such as the chat's lines and
        /// permission cards (ADR 0031). `None` for another operation, an input that isn't one, or a
        /// list given as a draft file, which only the call reads.
        pub fn word_call(name: &str, input: &Value) -> Option<Vec<String>> {
            $(if name == <$operation as Operation>::NAME {
                return worded::<$operation>(input);
            })*
            None
        }

        /// What a call of the change operation `name` with `input` asks for, for
        /// `Catalogue::call_together`, or why it can't be read. `None` for another operation.
        pub(crate) fn asked_of(name: &str, input: Value) -> Option<Result<Asked, String>> {
            $(if name == <$operation as Operation>::NAME {
                return Some(read_asked::<$operation>(input));
            })*
            None
        }
    };
}

change_operations!(
    AddInstances,
    RemoveInstances,
    RenameInstance,
    MoveInstances,
    ChangeClass,
    SetInstanceValues,
    Connect,
    Disconnect,
    SetConnection,
    SetModelDescription,
    UseLayout,
    AddClasses,
    RemoveClasses,
    RenameClass,
    SetParent,
    SetClassValues,
    AddFolder,
    MoveToFolder,
    SetEnums,
    RenameEnum,
    AddRequest,
    ReviseRequest,
    WithdrawRequest,
    AddDraft,
    SetDraft,
    RemoveDraft,
    AddExpectations,
    SetExpectation,
    RemoveExpectations,
    AddScenario,
    SetScenario,
    RemoveScenario,
    SetCells,
    AddRows,
    RemoveRows,
    SortRows,
    SetStream,
);

/// The operations that change a model file, by name, as the history, the chat and the CLI's
/// `edit` know them.
pub fn change_operations() -> Vec<&'static str> {
    entries().into_iter().map(|entry| entry.info.name).collect()
}

/// The change operation's call that one change of an `edit_model` batch makes, as stored or
/// recorded before spec issue 353's PR E8 took edit_model away: its name and its input, `path`
/// left empty. So a front-end words a run's stored variant or a recorded conversation with
/// `word_call`. `None` for what isn't such a change.
pub fn recorded_call(change: &Value) -> Option<(&'static str, Value)> {
    let mut fields = change.as_object().cloned()?;
    let kind = fields.remove("change")?.as_str()?.to_string();
    let take = |fields: &mut Map<String, Value>, name: &str| fields.remove(name).unwrap_or(Value::Null);
    let one = |field: &str, item: Map<String, Value>| Map::from_iter([(field.to_string(), json!([item]))]);
    let target_value = |fields: &mut Map<String, Value>, value: Value| {
        let target = take(fields, "target");
        let attribute = take(fields, "attribute");
        let (name, object) = match (target.get("instance"), target.get("class")) {
            (Some(instance), _) => ("set_instance_values", instance.clone()),
            (_, class) => ("set_class_values", class.cloned().unwrap_or_default()),
        };
        (name, Map::from_iter([("values".to_string(), json!([{ "name": object, "attribute": attribute, "value": value }]))]))
    };
    let (name, mut call) = match kind.as_str() {
        "add_instance" => ("add_instances", one("instances", fields)),
        "remove_instance" => ("remove_instances", Map::from_iter([("names".to_string(), json!([take(&mut fields, "name")]))])),
        "rename_instance" => ("rename_instance", fields),
        "move_instance" => ("move_instances", one("moves", fields)),
        "set_class" => ("change_class", one("instances", fields)),
        "duplicate_instance" => {
            let copy_of = take(&mut fields, "name");
            let name = take(&mut fields, "to");
            fields.insert("name".to_string(), name);
            fields.insert("copy_of".to_string(), copy_of);
            ("add_instances", one("instances", fields))
        }
        "connect" => ("connect", one("connections", fields)),
        "disconnect" => ("disconnect", one("connections", fields)),
        "set_connection" => ("set_connection", fields),
        "add_class" => ("add_classes", one("classes", fields)),
        "remove_class" => {
            let mut call = Map::from_iter([("names".to_string(), json!([take(&mut fields, "name")]))]);
            if let Some(delete) = fields.remove("delete_dependents") {
                call.insert("delete_dependents".to_string(), delete);
            }
            ("remove_classes", call)
        }
        "rename_class" => ("rename_class", fields),
        "set_parent" => ("set_parent", one("classes", fields)),
        "duplicate_class" => ("add_classes", one("classes", Map::from_iter([("name".to_string(), take(&mut fields, "to")), ("copy_of".to_string(), take(&mut fields, "name"))]))),
        "add_folder" => ("add_folder", fields),
        "remove_folder" => ("remove_classes", Map::from_iter([("names".to_string(), json!([take(&mut fields, "folder")]))])),
        "rename_folder" => ("rename_class", Map::from_iter([("name".to_string(), take(&mut fields, "folder")), ("to".to_string(), take(&mut fields, "to"))])),
        "copy_library_class" => {
            let copy_of = take(&mut fields, "name");
            let name = copy_of.as_str().and_then(|path| path.split_once('/')).map_or(copy_of.clone(), |(_, inside)| json!(inside));
            ("add_classes", one("classes", Map::from_iter([("name".to_string(), name), ("copy_of".to_string(), copy_of)])))
        }
        "set_attribute" => {
            let value = take(&mut fields, "value");
            target_value(&mut fields, value)
        }
        "restore_inheritance" => target_value(&mut fields, Value::Null),
        "set_model_description" => ("set_model_description", Map::from_iter([("description".to_string(), json!(fields.remove("description").and_then(|text| text.as_str().map(str::to_string)).unwrap_or_default()))])),
        "set_stream" => ("set_stream", fields),
        "add_expectation" => ("add_expectations", one("expectations", fields)),
        "set_expectation" => ("set_expectation", fields),
        "remove_expectation" => ("remove_expectations", Map::from_iter([("ids".to_string(), json!([take(&mut fields, "id")]))])),
        "add_request" => ("add_request", fields),
        "set_request" => ("revise_request", fields),
        "remove_request" => ("withdraw_request", fields),
        "add_draft" => {
            let request = take(&mut fields, "request");
            ("add_draft", Map::from_iter([("request".to_string(), request), ("draft".to_string(), Value::Object(fields))]))
        }
        "set_draft" => {
            let mut call = Map::new();
            for name in ["request", "id", "was"] {
                if let Some(value) = fields.remove(name) {
                    call.insert(name.to_string(), value);
                }
            }
            call.insert("draft".to_string(), Value::Object(fields));
            ("set_draft", call)
        }
        "remove_draft" => ("remove_draft", fields),
        _ => return None,
    };
    call.insert("path".to_string(), json!(""));
    Some((name, Value::Object(call)))
}

/// The add_request input proposing what the agreed-lines operation `name` was called to do with
/// `input`, for an agent its profile doesn't give it to.
pub(crate) fn instead(name: &str, input: &Value) -> Option<Value> {
    let reason = json!("<why the model must do this>");
    let mut given = input.as_object()?.clone();
    given.retain(|field, _| !["path", "expected_hash"].contains(&field.as_str()));
    let scenario = match name {
        "add_scenario" => Some(Value::Object(given)),
        "set_scenario" => {
            let name = given.remove("name")?;
            if let Some(to) = given.remove("to") {
                given.insert("name".to_string(), to);
            }
            given.insert("replaces".to_string(), name);
            Some(Value::Object(given))
        }
        "remove_scenario" => Some(json!({ "removes": given["name"] })),
        _ => None,
    };
    if let Some(scenario) = scenario {
        return Some(json!({ "path": input["path"], "reason": reason, "scenarios": [scenario] }));
    }
    let drafts: Vec<Value> = match name {
        "add_expectations" => input["expectations"].as_array()?.clone(),
        "set_expectation" => {
            let mut draft = input.as_object()?.clone();
            let id = draft.remove("id")?;
            draft.retain(|field, _| !["path", "expected_hash"].contains(&field.as_str()));
            draft.insert("replaces".to_string(), id);
            vec![Value::Object(draft)]
        }
        "remove_expectations" => input["ids"].as_array()?.iter().map(|id| json!({ "removes": id })).collect(),
        _ => return None,
    };
    Some(json!({ "path": input["path"], "reason": reason, "drafts": drafts }))
}

/// What a change operation did.
#[derive(Serialize, JsonSchema)]
pub struct ChangeOutput {
    /// SHA-256 of the file as saved, for the next `expected_hash`.
    pub file_hash: String,
    /// How many of the items given were applied: all of them.
    pub changed: usize,
    /// Classes a copy brought with it beyond the one named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_added: Vec<String>,
    /// What went with what was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_removed: Option<AlsoRemoved>,
    /// Lines with problems, and values given to unknown code, a rename couldn't reach: change them yourself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_renamed: Vec<NotRenamedOutput>,
    /// Whether the model is valid now.
    pub valid: bool,
    /// How many problems it has now: validate_model gives them.
    pub problems: usize,
    /// What keeps the scenarios from running that this change gave: the model itself runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenario_problems: Vec<crate::ModelProblem>,
    /// The agreed layout rules the model doesn't meet now, each with what was found and why: they
    /// need no run, and get_status gives every one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layout_rules: Vec<String>,
    /// While nothing is agreed about the model and no request waits: what to do next.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Why undo can't take this back, if the change history couldn't be written: it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_be_undone: Option<String>,
}

/// What a call of a change operation asks for.
pub(crate) struct Asked {
    path: String,
    expected_hash: Option<String>,
    /// The changes, each labelled with the item it came from for a refusal, such as
    /// `instances/2 (Mill)`.
    pub(crate) labelled: Vec<(String, Change)>,
    /// How many items it gave.
    pub(crate) items: usize,
    /// The library whose draft the class changes are to (spec issue 353, PR E6): none for the
    /// model file.
    pub(crate) library: Option<String>,
}

impl Asked {
    pub(crate) fn new(path: &str, expected_hash: &Option<String>, labelled: Vec<(String, Change)>, items: usize) -> Asked {
        Asked { path: path.to_string(), expected_hash: expected_hash.clone(), labelled, items, library: None }
    }

    /// The changes to the model's draft of `library` instead, if given.
    fn in_library(self, library: &Option<String>) -> Asked {
        Asked { library: library.clone(), ..self }
    }

    /// One change, labelled with the operation's name.
    fn one(name: &str, path: &str, expected_hash: &Option<String>, change: Change) -> Asked {
        Asked::new(path, expected_hash, vec![(name.to_string(), change)], 1)
    }
}

/// A change operation: what its input asks for as the change core's changes, so a call is applied
/// and worded alike.
pub(crate) trait Asks: Operation<Output = ChangeOutput> {
    /// The changes `input` asks for. A list given as a draft `file` has been read into the input
    /// by `read_draft` for a call.
    fn asked(input: &Self::Input) -> Result<Asked, OperationError>;

    /// Reads a list given as a draft file into `input`, giving the draft to remove once written.
    fn read_draft(_catalogue: &Catalogue, _input: &mut Self::Input) -> Result<Option<Given<()>>, OperationError> {
        Ok(None)
    }

    /// Whether the call is made as the user's: an agreed-lines operation by an agent its profile
    /// gives it.
    fn for_user(_catalogue: &Catalogue) -> bool {
        false
    }
}

/// A call of the change operation `O`.
pub(crate) fn perform<O: Asks>(catalogue: &Catalogue, mut input: O::Input) -> Result<ChangeOutput, OperationError> {
    let draft = O::read_draft(catalogue, &mut input)?;
    let asked = O::asked(&input)?;
    let output = apply(catalogue, O::NAME, &asked, O::for_user(catalogue))?;
    if let Some(draft) = draft {
        draft.written();
    }
    Ok(output)
}

/// `input` of the change operation `O` as the changes it asks for.
fn read_asked<O: Asks>(input: Value) -> Result<Asked, String> {
    let input: O::Input = serde_json::from_value(input).map_err(|error| format!("isn't {}'s input: {error}", O::NAME))?;
    O::asked(&input).map_err(|error| error.message)
}

/// `input` of the change operation `O` worded, a line a change.
fn worded<O: Asks>(input: &Value) -> Option<Vec<String>> {
    let input: O::Input = serde_json::from_value(input.clone()).ok()?;
    let asked = O::asked(&input).ok()?;
    let library = asked.library.map(|library| format!(" in library {library}")).unwrap_or_default();
    Some(asked.labelled.iter().map(|(_, change)| format!("{}{library}", change.wording())).collect())
}

/// The list `field` of a call, read from its draft `file` where it gave one.
pub(crate) fn read_list<T: DeserializeOwned + Clone>(catalogue: &Catalogue, field: &'static str, items: &mut Option<Vec<T>>, file: &mut Option<String>) -> Result<Option<Given<()>>, OperationError> {
    let (value, draft) = list(catalogue, field, items.take(), file.take().as_deref())?.split();
    *items = Some(value);
    Ok(Some(draft))
}

/// The list `field` of an input, which a draft file gives only to a call.
pub(crate) fn inline<'a, T>(field: &str, items: &'a Option<Vec<T>>) -> Result<&'a [T], OperationError> {
    items.as_deref().ok_or_else(|| OperationError::invalid_input(format!("`{field}` is in a draft file, read only by the call")))
}

/// Applies what `asked` asks for as `operation`'s one step: to the model file, or to its draft of
/// a library and what that carries into the model.
fn apply(catalogue: &Catalogue, operation: &str, asked: &Asked, for_user: bool) -> Result<ChangeOutput, OperationError> {
    let target = ChangeTarget { path: &asked.path, expected_hash: asked.expected_hash.as_deref(), operation };
    let labelled = asked.labelled.clone();
    let items = asked.items;
    let changed = match &asked.library {
        Some(library) => crate::draft_classes::change_draft(catalogue, target, library, labelled, catalogue.change_rule(), for_user)?,
        None => change_file(catalogue, target, labelled, None, catalogue.change_rule(), for_user)?,
    };
    Ok(ChangeOutput::of(changed, items))
}

impl ChangeOutput {
    /// What `changed` did, of `items` given.
    pub(crate) fn of(changed: Changed, items: usize) -> ChangeOutput {
        let removed = changed.also.instances.len() + changed.also.classes.len() + changed.also.connections.len() + changed.also.mu_classes_from.len();
        ChangeOutput {
            file_hash: changed.file_hash,
            changed: items,
            also_added: changed.also_added,
            also_removed: (removed > 0).then_some(changed.also),
            not_renamed: changed.not_renamed.into_iter().map(Into::into).collect(),
            valid: changed.problems.is_empty(),
            problems: changed.problems.len(),
            scenario_problems: changed.scenario_problems.iter().map(crate::ModelProblem::from).collect(),
            layout_rules: changed.layout_rules,
            next: changed.next,
            cant_be_undone: changed.cant_be_undone,
        }
    }
}

/// The list `field`, given in the call or as `file`, a JSON array in the agent's drafts folder (or
/// an object holding it as `field`), with the draft to remove once the model is written.
fn list<T: DeserializeOwned>(catalogue: &Catalogue, field: &'static str, inline: Option<Vec<T>>, file: Option<&str>) -> Result<crate::drafts::Given<Vec<T>>, OperationError> {
    crate::drafts::one_of(catalogue, field, inline, file, |text| {
        let value: Value = serde_json::from_str(&text).map_err(|error| format!("isn't JSON: {error}"))?;
        let items = match value {
            Value::Object(mut fields) if fields.contains_key(field) => fields.remove(field).unwrap_or_default(),
            value => value,
        };
        serde_json::from_value(items).map_err(|error| format!("isn't a JSON array of `{field}`: {error}"))
    })
}

/// Refuses a call some of whose items can't be read, each named.
fn refuse_bad(bad: Vec<String>) -> Result<(), OperationError> {
    match bad.is_empty() {
        true => Ok(()),
        false => Err(OperationError::invalid_input(format!("{}. Nothing was changed", bad.join("; ")))),
    }
}

/// Sets `attribute` on `target`, or with `null` restores its inheritance.
fn set_or_restore(target: Target, attribute: String, value: Value) -> Change {
    match value {
        Value::Null => Change::RestoreInheritance { target, attribute },
        value => Change::SetAttribute { target, attribute, value },
    }
}

// --- The layout ---

pub struct AddInstances;

/// An instance to add.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewInstance {
    pub name: String,
    /// Its class, or else `copy_of`.
    pub class: Option<String>,
    /// An instance to copy: its class and own values, with no connections.
    pub copy_of: Option<String>,
    /// Left out: the original's for a copy, else beside the last.
    pub position: Option<Position>,
    /// Instances it passes MUs to, in the order of its exits, any of this call's.
    pub successors: Option<Vec<String>>,
    /// Values set on it, as in a model file.
    pub attributes: Option<Map<String, Value>>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddInstancesInput {
    pub path: String,
    pub instances: Option<Vec<NewInstance>>,
    /// Instead of the list, a JSON file of it in your drafts folder.
    pub file: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for AddInstances {
    const NAME: &'static str = "add_instances";
    const DESCRIPTION: &'static str = "Adds instances to a model file at the end of its instances, each a stream of its own, then connects their successors. Claim the file first (claim_model). Every call of these change operations applies all of it or none, naming each item that can't apply, and saves the model even with problems, which its answer counts, but never a value of the wrong type (syntax `types`); with `expected_hash`, the file_hash you read, it is refused as a conflict if the file changed since.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = AddInstancesInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddInstancesInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddInstances {
    fn asked(input: &AddInstancesInput) -> Result<Asked, OperationError> {
        let items = inline("instances", &input.instances)?;
        let (mut labelled, mut connections, mut bad) = (Vec::new(), Vec::new(), Vec::new());
        for (place, item) in items.iter().enumerate() {
            let label = format!("instances/{place} ({})", item.name);
            match (&item.class, &item.copy_of) {
                (Some(class), None) => labelled.push((label.clone(), Change::AddInstance { name: item.name.clone(), class: class.clone(), position: item.position, successors: None, attributes: item.attributes.clone() })),
                (None, Some(original)) => {
                    labelled.push((label.clone(), Change::DuplicateInstance { name: original.clone(), to: item.name.clone(), position: item.position }));
                    for (attribute, value) in item.attributes.clone().unwrap_or_default() {
                        labelled.push((label.clone(), set_or_restore(Target::Instance(item.name.clone()), attribute, value)));
                    }
                }
                _ => bad.push(format!("{label}: give `class` or `copy_of`, one of them")),
            }
            for successor in item.successors.iter().flatten() {
                connections.push((label.clone(), connect(&item.name, successor)));
            }
        }
        refuse_bad(bad)?;
        labelled.extend(connections);
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, items.len()))
    }

    fn read_draft(catalogue: &Catalogue, input: &mut AddInstancesInput) -> Result<Option<Given<()>>, OperationError> {
        read_list(catalogue, "instances", &mut input.instances, &mut input.file)
    }
}

fn connect(from: &str, to: &str) -> Change {
    Change::Connect { from: from.to_string(), to: to.to_string(), exit: None, entrance: None, description: None, from_side: None, to_side: None }
}

pub struct RemoveInstances;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NamesInput {
    pub path: String,
    pub names: Vec<String>,
    pub expected_hash: Option<String>,
}

/// Each of `names` as `change` makes it, labelled `names/<place> (<name>)`.
fn by_name(names: &[String], change: impl Fn(&str) -> Change) -> Vec<(String, Change)> {
    names.iter().enumerate().map(|(place, name)| (format!("names/{place} ({name})"), change(name))).collect()
}

impl Operation for RemoveInstances {
    const NAME: &'static str = "remove_instances";
    const DESCRIPTION: &'static str = "Removes instances and every connection to and from them. Those after move up, so runs before and after aren't paired any more: change an instance in place rather than removing and adding it.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = NamesInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: NamesInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RemoveInstances {
    fn asked(input: &NamesInput) -> Result<Asked, OperationError> {
        let labelled = by_name(&input.names, |name| Change::RemoveInstance { name: name.to_string() });
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.names.len()))
    }
}

pub struct RenameInstance;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameInput {
    pub path: String,
    pub name: String,
    pub to: String,
    pub expected_hash: Option<String>,
}

impl Operation for RenameInstance {
    const NAME: &'static str = "rename_instance";
    const DESCRIPTION: &'static str = "Renames an instance in every connection, line and value naming it.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = RenameInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RenameInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RenameInstance {
    fn asked(input: &RenameInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::RenameInstance { name: input.name.clone(), to: input.to.clone() }))
    }
}

pub struct MoveInstances;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub name: String,
    pub position: Position,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveInstancesInput {
    pub path: String,
    pub moves: Vec<Move>,
    pub expected_hash: Option<String>,
}

impl Operation for MoveInstances {
    const NAME: &'static str = "move_instances";
    const DESCRIPTION: &'static str = "Moves instances to new positions, `x` and `y` as in the file.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = MoveInstancesInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: MoveInstancesInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for MoveInstances {
    fn asked(input: &MoveInstancesInput) -> Result<Asked, OperationError> {
        let labelled = input.moves.iter().enumerate().map(|(place, item)| (format!("moves/{place} ({})", item.name), Change::MoveInstance { name: item.name.clone(), position: item.position })).collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.moves.len()))
    }
}

pub struct ChangeClass;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstanceClass {
    pub name: String,
    pub class: String,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeClassInput {
    pub path: String,
    pub instances: Vec<InstanceClass>,
    pub expected_hash: Option<String>,
}

impl Operation for ChangeClass {
    const NAME: &'static str = "change_class";
    const DESCRIPTION: &'static str = "Makes instances ones of other classes. The values set on them stay.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = ChangeClassInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: ChangeClassInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for ChangeClass {
    fn asked(input: &ChangeClassInput) -> Result<Asked, OperationError> {
        let labelled = input.instances.iter().enumerate().map(|(place, item)| (format!("instances/{place} ({})", item.name), Change::SetClass { name: item.name.clone(), class: item.class.clone() })).collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.instances.len()))
    }
}

/// A value to set, on an instance or a class.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NamedValue {
    pub name: String,
    /// Such as `process_time`, or `on_change.failed` for one observer row.
    pub attribute: String,
    /// As in a model file, such as `"0:45"`; `null` restores inheritance.
    pub value: Value,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValuesInput {
    pub path: String,
    pub values: Option<Vec<NamedValue>>,
    /// Instead of the list, a JSON file of it in your drafts folder.
    pub file: Option<String>,
    pub expected_hash: Option<String>,
}

/// set_instance_values' and set_class_values' changes, `target` naming what each value is set on.
fn values(path: &str, values: &Option<Vec<NamedValue>>, expected_hash: &Option<String>, target: fn(String) -> Target) -> Result<Asked, OperationError> {
    let items = inline("values", values)?;
    let labelled = items.iter().enumerate().map(|(place, item)| (format!("values/{place} ({}.{})", item.name, item.attribute), set_or_restore(target(item.name.clone()), item.attribute.clone(), item.value.clone()))).collect();
    Ok(Asked::new(path, expected_hash, labelled, items.len()))
}

pub struct SetInstanceValues;

impl Operation for SetInstanceValues {
    const NAME: &'static str = "set_instance_values";
    const DESCRIPTION: &'static str = "Sets values on instances, cutting their inheritance of them; `null` restores it. model_file_format gives each class's attributes.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = ValuesInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: ValuesInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetInstanceValues {
    fn asked(input: &ValuesInput) -> Result<Asked, OperationError> {
        values(&input.path, &input.values, &input.expected_hash, Target::Instance)
    }

    fn read_draft(catalogue: &Catalogue, input: &mut ValuesInput) -> Result<Option<Given<()>>, OperationError> {
        read_list(catalogue, "values", &mut input.values, &mut input.file)
    }
}

pub struct Connect;

/// A connection, from an instance to its successor.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewConnection {
    pub from: String,
    pub to: String,
    /// `from`'s exit, 1 first, the order MUs are offered on: its last if left out.
    pub exit: Option<u64>,
    /// `to`'s entrance: its last if left out.
    pub entrance: Option<u64>,
    pub description: Option<String>,
    /// For a cross conveyor at that end: `front`, `back`, `left` or `right`.
    pub from_side: Option<String>,
    pub to_side: Option<String>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectInput {
    pub path: String,
    pub connections: Option<Vec<NewConnection>>,
    /// Instead of the list, a JSON file of it in your drafts folder.
    pub file: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for Connect {
    const NAME: &'static str = "connect";
    const DESCRIPTION: &'static str = "Connects instances, the other connections at both ends moving up to make room.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = ConnectInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: ConnectInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for Connect {
    fn asked(input: &ConnectInput) -> Result<Asked, OperationError> {
        let items = inline("connections", &input.connections)?;
        let labelled = items
            .iter()
            .enumerate()
            .map(|(place, item)| {
                let change = Change::Connect { from: item.from.clone(), to: item.to.clone(), exit: item.exit, entrance: item.entrance, description: item.description.clone(), from_side: item.from_side.clone(), to_side: item.to_side.clone() };
                (format!("connections/{place} ({} > {})", item.from, item.to), change)
            })
            .collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, items.len()))
    }

    fn read_draft(catalogue: &Catalogue, input: &mut ConnectInput) -> Result<Option<Given<()>>, OperationError> {
        read_list(catalogue, "connections", &mut input.connections, &mut input.file)
    }
}

pub struct Disconnect;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ends {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DisconnectInput {
    pub path: String,
    pub connections: Vec<Ends>,
    pub expected_hash: Option<String>,
}

impl Operation for Disconnect {
    const NAME: &'static str = "disconnect";
    const DESCRIPTION: &'static str = "Removes connections, the others at both ends closing up.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = DisconnectInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: DisconnectInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for Disconnect {
    fn asked(input: &DisconnectInput) -> Result<Asked, OperationError> {
        let labelled = input.connections.iter().enumerate().map(|(place, item)| (format!("connections/{place} ({} > {})", item.from, item.to), Change::Disconnect { from: item.from.clone(), to: item.to.clone() })).collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.connections.len()))
    }
}

pub struct SetConnection;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetConnectionInput {
    pub path: String,
    pub from: String,
    pub to: String,
    /// Moves it to this exit of `from`, the others making room.
    pub exit: Option<u64>,
    /// Moves it to this entrance of `to`.
    pub entrance: Option<u64>,
    /// `""` removes it.
    pub description: Option<String>,
    pub from_side: Option<String>,
    pub to_side: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for SetConnection {
    const NAME: &'static str = "set_connection";
    const DESCRIPTION: &'static str = "Changes a connection: its exit, entrance, description, or a cross conveyor's side.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SetConnectionInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetConnectionInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetConnection {
    fn asked(input: &SetConnectionInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::SetConnection { from: input.from.clone(), to: input.to.clone(), exit: input.exit, entrance: input.entrance, description: input.description.clone(), from_side: input.from_side.clone(), to_side: input.to_side.clone() }))
    }
}

pub struct SetModelDescription;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetModelDescriptionInput {
    pub path: String,
    /// `""` removes it.
    pub description: String,
    pub expected_hash: Option<String>,
}

impl Operation for SetModelDescription {
    const NAME: &'static str = "set_model_description";
    const DESCRIPTION: &'static str = "Sets the model's own description: what it is for, in a sentence or two.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SetModelDescriptionInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetModelDescriptionInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetModelDescription {
    fn asked(input: &SetModelDescriptionInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::SetModelDescription { description: (!input.description.is_empty()).then(|| input.description.clone()) }))
    }
}

pub struct UseLayout;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseLayoutInput {
    pub path: String,
    /// The layout's name, such as `hall 3`. `""` for none.
    pub layout: String,
    /// Where the layout's zero lies in the model, in metres. Left out, it stays, or is 0 for
    /// another layout, as is its turn.
    pub position: Option<PlanPoint>,
    /// Counter-clockwise.
    pub rotation_degrees: Option<f64>,
    pub expected_hash: Option<String>,
}

impl Operation for UseLayout {
    const NAME: &'static str = "use_layout";
    const DESCRIPTION: &'static str = "Has the model stand in a layout (get_layouts), its objects staying where they are.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = UseLayoutInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: UseLayoutInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for UseLayout {
    fn asked(input: &UseLayoutInput) -> Result<Asked, OperationError> {
        if input.layout.is_empty() && (input.position.is_some() || input.rotation_degrees.is_some()) {
            return Err(OperationError::invalid_input("a model that stands in no layout has no place in one: leave `position` and `rotation_degrees` out"));
        }
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::UseLayout { layout: (!input.layout.is_empty()).then(|| input.layout.clone()), position: input.position, rotation_degrees: input.rotation_degrees }))
    }
}

// --- Classes and MU classes ---

pub struct AddClasses;

/// A class to add.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewClass {
    /// Its path, such as `Welding/Robot cell`.
    pub name: String,
    /// A built-in class, one of the model's, any of this call's or a library's; or else `copy_of`.
    pub parent: Option<String>,
    /// A class to copy, unlinked: the model's own with its parent and values, or a library's
    /// with the classes of that library it derives from.
    pub copy_of: Option<String>,
    /// Values it changes from its parent, as in a model file.
    pub attributes: Option<Map<String, Value>>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddClassesInput {
    pub path: String,
    pub classes: Option<Vec<NewClass>>,
    /// Instead of the list, a JSON file of it in your drafts folder.
    pub file: Option<String>,
    /// The model's draft of this library instead, classes by their paths in it.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for AddClasses {
    const NAME: &'static str = "add_classes";
    const DESCRIPTION: &'static str = "Adds classes, MU classes among them, to a model, each derived from a parent or a copy of a class.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = AddClassesInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddClassesInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddClasses {
    fn asked(input: &AddClassesInput) -> Result<Asked, OperationError> {
        let items = inline("classes", &input.classes)?;
        // A parent or an original added in the same call comes first, whatever the order given.
        let mut order: Vec<usize> = Vec::with_capacity(items.len());
        while order.len() < items.len() {
            let waits = |place: usize, on: &Option<String>| on.as_ref().is_some_and(|on| items.iter().enumerate().any(|(other, earlier)| other != place && earlier.name == *on && !order.contains(&other)));
            let ready: Vec<usize> = (0..items.len())
                .filter(|place| !order.contains(place))
                .filter(|&place| !waits(place, &items[place].parent) && !waits(place, &items[place].copy_of))
                .collect();
            match ready.is_empty() {
                // A circle: the rest in the order given, the core refusing what names a class
                // that isn't there yet.
                true => {
                    let rest: Vec<usize> = (0..items.len()).filter(|place| !order.contains(place)).collect();
                    order.extend(rest);
                }
                false => order.extend(ready),
            }
        }
        let (mut labelled, mut bad) = (Vec::new(), Vec::new());
        for place in order {
            let item = &items[place];
            let label = format!("classes/{place} ({})", item.name);
            match (&item.parent, &item.copy_of) {
                (Some(parent), None) => labelled.push((label, Change::AddClass { name: item.name.clone(), parent: parent.clone(), attributes: item.attributes.clone() })),
                (None, Some(original)) => {
                    labelled.push((label.clone(), Change::CopyClass { name: item.name.clone(), copy_of: original.clone() }));
                    for (attribute, value) in item.attributes.clone().unwrap_or_default() {
                        labelled.push((label.clone(), set_or_restore(Target::Class(item.name.clone()), attribute, value)));
                    }
                }
                _ => bad.push(format!("{label}: give `parent` or `copy_of`, one of them")),
            }
        }
        refuse_bad(bad)?;
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, items.len()).in_library(&input.library))
    }

    fn read_draft(catalogue: &Catalogue, input: &mut AddClassesInput) -> Result<Option<Given<()>>, OperationError> {
        read_list(catalogue, "classes", &mut input.classes, &mut input.file)
    }
}

pub struct RemoveClasses;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveClassesInput {
    pub path: String,
    /// Classes and folders, by their paths.
    pub names: Vec<String>,
    /// Also removes what derives from them, their instances and what folders hold.
    #[serde(default)]
    pub delete_dependents: bool,
    /// The model's draft of this library instead, classes by their paths in it.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for RemoveClasses {
    const NAME: &'static str = "remove_classes";
    const DESCRIPTION: &'static str = "Removes classes or folders, refused while something depends on them, listing it, unless `delete_dependents`. On a built-in's name it removes the model's own values for it.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = RemoveClassesInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RemoveClassesInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RemoveClasses {
    fn asked(input: &RemoveClassesInput) -> Result<Asked, OperationError> {
        let labelled = by_name(&input.names, |name| Change::RemovePath { name: name.to_string(), delete_dependents: input.delete_dependents });
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.names.len()).in_library(&input.library))
    }
}

pub struct RenameClass;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameClassInput {
    pub path: String,
    pub name: String,
    pub to: String,
    /// The model's draft of this library instead, classes by their paths in it.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for RenameClass {
    const NAME: &'static str = "rename_class";
    const DESCRIPTION: &'static str = "Renames a class or a folder, by its path, in everything naming it; a folder's classes with it. A new path moves it.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = RenameClassInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RenameClassInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RenameClass {
    fn asked(input: &RenameClassInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::RenamePath { name: input.name.clone(), to: input.to.clone() }).in_library(&input.library))
    }
}

pub struct SetParent;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassParent {
    pub name: String,
    pub parent: String,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParentInput {
    pub path: String,
    pub classes: Vec<ClassParent>,
    /// The model's draft of this library instead, classes by their paths in it.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for SetParent {
    const NAME: &'static str = "set_parent";
    const DESCRIPTION: &'static str = "Makes classes derive from other parents, inheriting their values.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SetParentInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetParentInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetParent {
    fn asked(input: &SetParentInput) -> Result<Asked, OperationError> {
        let labelled = input.classes.iter().enumerate().map(|(place, item)| (format!("classes/{place} ({})", item.name), Change::SetParent { name: item.name.clone(), parent: item.parent.clone() })).collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.classes.len()).in_library(&input.library))
    }
}

pub struct SetClassValues;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassValuesInput {
    pub path: String,
    pub values: Option<Vec<NamedValue>>,
    /// Instead of the list, a JSON file of it in your drafts folder.
    pub file: Option<String>,
    /// The model's draft of this library instead, classes by their paths in it.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for SetClassValues {
    const NAME: &'static str = "set_class_values";
    const DESCRIPTION: &'static str = "Sets values on classes, which what derives from them inherits; `null` restores the parent's. On a built-in's name (`Station`), the model's own values for it.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = ClassValuesInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: ClassValuesInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetClassValues {
    fn asked(input: &ClassValuesInput) -> Result<Asked, OperationError> {
        Ok(values(&input.path, &input.values, &input.expected_hash, Target::Class)?.in_library(&input.library))
    }

    fn read_draft(catalogue: &Catalogue, input: &mut ClassValuesInput) -> Result<Option<Given<()>>, OperationError> {
        read_list(catalogue, "values", &mut input.values, &mut input.file)
    }
}

pub struct SetEnums;

// An enum of the user's own, a type for MU attributes.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnumWords {
    pub name: String,
    /// All its words, the first the default. `[]` removes it.
    pub words: Vec<String>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetEnumsInput {
    pub path: String,
    pub enums: Vec<EnumWords>,
    /// The model's draft of this library instead.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for SetEnums {
    const NAME: &'static str = "set_enums";
    const DESCRIPTION: &'static str = "Defines enums, fixed lists of words an MU attribute can have as its type, or gives one other words.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SetEnumsInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetEnumsInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetEnums {
    fn asked(input: &SetEnumsInput) -> Result<Asked, OperationError> {
        let labelled = input.enums.iter().enumerate().map(|(place, item)| (format!("enums/{place} ({})", item.name), Change::SetEnum { name: item.name.clone(), words: item.words.clone() })).collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.enums.len()).in_library(&input.library))
    }
}

pub struct RenameEnum;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameEnumInput {
    pub path: String,
    pub name: String,
    /// The word of it to rename, rather than the enum.
    pub word: Option<String>,
    pub to: String,
    pub expected_hash: Option<String>,
}

impl Operation for RenameEnum {
    const NAME: &'static str = "rename_enum";
    const DESCRIPTION: &'static str = "Renames one of the model's enums, or a word of it, in every value and line using it.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = RenameEnumInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RenameEnumInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RenameEnum {
    fn asked(input: &RenameEnumInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::RenameEnum { name: input.name.clone(), word: input.word.clone(), to: input.to.clone() }))
    }
}

pub struct AddFolder;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddFolderInput {
    pub path: String,
    /// Its path, such as `Welding/Cells`.
    pub folder: String,
    /// The model's draft of this library instead, classes by their paths in it.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for AddFolder {
    const NAME: &'static str = "add_folder";
    const DESCRIPTION: &'static str = "Adds an empty folder for the model's classes. A class's path names its folders already.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = AddFolderInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddFolderInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddFolder {
    fn asked(input: &AddFolderInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::AddFolder { folder: input.folder.clone() }).in_library(&input.library))
    }
}

pub struct MoveToFolder;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveToFolderInput {
    pub path: String,
    /// Classes and folders, by their paths.
    pub names: Vec<String>,
    /// `""` for the top.
    pub folder: String,
    /// The model's draft of this library instead, classes by their paths in it.
    pub library: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for MoveToFolder {
    const NAME: &'static str = "move_to_folder";
    const DESCRIPTION: &'static str = "Moves classes and folders into a folder, keeping their own names.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = MoveToFolderInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: MoveToFolderInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for MoveToFolder {
    fn asked(input: &MoveToFolderInput) -> Result<Asked, OperationError> {
        let labelled = by_name(&input.names, |name| Change::MoveToFolder { name: name.to_string(), folder: input.folder.clone() });
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.names.len()).in_library(&input.library))
    }
}

// --- Requests ---

pub struct AddRequest;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRequestInput {
    pub path: String,
    /// Left out: the first free of `r1`, `r2`…
    pub id: Option<String>,
    /// The user's exact words; or else `reason`, for your own suggestion.
    pub words: Option<String>,
    pub reason: Option<String>,
    /// Your precise restatement.
    pub restatement: Option<String>,
    /// The lines proposed; syntax gives their form.
    pub drafts: Option<Vec<DraftInput>>,
    /// The scenarios proposed; syntax gives their form.
    pub scenarios: Option<Vec<ScenarioDraftInput>>,
    /// An own module, or your draft of `library`, as its next version.
    pub publish: Option<PublishInput>,
    /// A library to use, or a later version (get_library).
    pub use_library: Option<UseLibraryInput>,
    /// A library to edit, in its draft, while you hold the claim.
    pub grant: Option<String>,
    /// A `.crablib` or folder beside the crabsim file to install.
    pub import_library: Option<ImportLibraryInput>,
    /// A library whose draft to throw away.
    pub discard_library_draft: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for AddRequest {
    const NAME: &'static str = "add_request";
    const DESCRIPTION: &'static str = "Proposes a request, the only way an agent proposes lines the model must meet, scenarios they count in, a library to use, publish or import, or a grant: it waits for the user, who accepts it whole, asks for changes or declines it. Accepted, its scenarios become the model's and its drafts agreed lines, judged in each scenario they count in.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = AddRequestInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddRequestInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddRequest {
    fn asked(input: &AddRequestInput) -> Result<Asked, OperationError> {
        let change = Change::AddRequest {
            id: input.id.clone(),
            words: input.words.clone(),
            reason: input.reason.clone(),
            restatement: input.restatement.clone(),
            drafts: input.drafts.clone(),
            scenarios: input.scenarios.clone(),
            publish: input.publish.clone(),
            use_library: input.use_library.clone(),
            grant: input.grant.clone(),
            import_library: input.import_library.clone(),
            discard_library_draft: input.discard_library_draft.clone(),
        };
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, change))
    }
}

pub struct ReviseRequest;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviseRequestInput {
    pub path: String,
    pub id: String,
    /// Giving `words` drops a `reason`, and the other way round.
    pub words: Option<String>,
    pub reason: Option<String>,
    /// `""` removes it.
    pub restatement: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for ReviseRequest {
    const NAME: &'static str = "revise_request";
    const DESCRIPTION: &'static str = "Changes a waiting request's words, reason or restatement: only its agent's, or the user's.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = ReviseRequestInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: ReviseRequestInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for ReviseRequest {
    fn asked(input: &ReviseRequestInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::SetRequest { id: input.id.clone(), words: input.words.clone(), reason: input.reason.clone(), restatement: input.restatement.clone() }))
    }
}

pub struct WithdrawRequest;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdInput {
    pub path: String,
    pub id: String,
    pub expected_hash: Option<String>,
}

impl Operation for WithdrawRequest {
    const NAME: &'static str = "withdraw_request";
    const DESCRIPTION: &'static str = "Removes a request: an agent only its own waiting one the user hasn't answered yet, since an answered one stays as the record.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = IdInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: IdInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for WithdrawRequest {
    fn asked(input: &IdInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::RemoveRequest { id: input.id.clone() }))
    }
}

pub struct AddDraft;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddDraftInput {
    pub path: String,
    /// The waiting request's id.
    pub request: String,
    /// The line, as add_request's `drafts` take it, whose schema gives its fields.
    #[schemars(with = "Option<Map<String, Value>>")]
    pub draft: Option<DraftInput>,
    /// Or the scenario, as its `scenarios` take it.
    #[schemars(with = "Option<Map<String, Value>>")]
    pub scenario: Option<ScenarioDraftInput>,
    pub expected_hash: Option<String>,
}

impl Operation for AddDraft {
    const NAME: &'static str = "add_draft";
    const DESCRIPTION: &'static str = "Adds a draft line or scenario to a request still waiting for the user's answer.";
    const EFFECT: Effect = Effect::Additive;
    const CHANGES_MODELS: bool = true;
    type Input = AddDraftInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddDraftInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddDraft {
    fn asked(input: &AddDraftInput) -> Result<Asked, OperationError> {
        let request = input.request.clone();
        let change = match (input.draft.clone(), input.scenario.clone()) {
            (Some(draft), None) => Change::AddDraft {
                request,
                id: draft.id,
                text: draft.text,
                scenarios: draft.scenarios,
                assumptions: draft.assumptions,
                source: draft.source,
                replaces: draft.replaces,
                removes: draft.removes,
            },
            (None, Some(scenario)) => Change::AddScenarioDraft { request, scenario },
            _ => return Err(OperationError::invalid_input("give the line as `draft`, or the scenario as `scenario`: one of them")),
        };
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, change))
    }
}

pub struct SetDraft;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetDraftInput {
    pub path: String,
    pub request: String,
    /// The draft line's id, or for a removal the line it removes; or else a proposed scenario's
    /// name.
    pub id: String,
    /// What changes of the line, of the fields add_request's `drafts` take, `""` removing its
    /// assumptions, source or `replaces`.
    #[schemars(with = "Option<Map<String, Value>>")]
    pub draft: Option<DraftInput>,
    /// Or what changes of the scenario, of the fields its `scenarios` take, a `name` renaming it.
    #[schemars(with = "Option<Map<String, Value>>")]
    pub scenario: Option<ScenarioDraftInput>,
    /// The line's text as you read it: refused as a conflict if it reads otherwise now.
    pub was: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for SetDraft {
    const NAME: &'static str = "set_draft";
    const DESCRIPTION: &'static str = "Changes a draft line or scenario of a waiting request: only its agent, or the user, whose change its thread notes.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = SetDraftInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetDraftInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetDraft {
    fn asked(input: &SetDraftInput) -> Result<Asked, OperationError> {
        let request = input.request.clone();
        let change = match (input.draft.clone(), input.scenario.clone()) {
            (Some(draft), None) => {
                if draft.removes.is_some() {
                    return Err(OperationError::invalid_input("a draft's `removes` doesn't change: remove the draft and add another"));
                }
                Change::SetDraft {
                    request,
                    id: input.id.clone(),
                    text: draft.text,
                    scenarios: draft.scenarios,
                    assumptions: draft.assumptions,
                    source: draft.source,
                    replaces: draft.replaces,
                    was: input.was.clone(),
                }
            }
            (None, Some(scenario)) => {
                if scenario.removes.is_some() {
                    return Err(OperationError::invalid_input("a proposed scenario's `removes` doesn't change: remove it with remove_draft and add another"));
                }
                Change::SetScenarioDraft {
                    request,
                    to: scenario.name,
                    replaces: scenario.replaces,
                    scenario: ScenarioInput {
                        name: input.id.clone(),
                        length: scenario.length,
                        warm_up: scenario.warm_up,
                        observations: scenario.observations,
                        runs_by_itself: scenario.runs_by_itself,
                        changes: scenario.changes,
                    },
                }
            }
            _ => return Err(OperationError::invalid_input("give what changes of the line as `draft`, or of the scenario as `scenario`: one of them")),
        };
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, change))
    }
}

pub struct RemoveDraft;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveDraftInput {
    pub path: String,
    pub request: String,
    /// The draft line's id, or for a removal the line it removes.
    pub id: Option<String>,
    /// Or the proposed scenario's name, or for a removal the one it removes.
    pub scenario: Option<String>,
    /// As for set_draft.
    pub was: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for RemoveDraft {
    const NAME: &'static str = "remove_draft";
    const DESCRIPTION: &'static str = "Removes a draft line or scenario of a request still waiting for the user's answer.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = RemoveDraftInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RemoveDraftInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RemoveDraft {
    fn asked(input: &RemoveDraftInput) -> Result<Asked, OperationError> {
        let request = input.request.clone();
        let change = match (&input.id, &input.scenario) {
            (Some(id), None) => Change::RemoveDraft { request, id: id.clone(), was: input.was.clone() },
            (None, Some(name)) => Change::RemoveScenarioDraft { request, name: name.clone() },
            _ => return Err(OperationError::invalid_input("give the line's `id`, or the `scenario`'s name: one of them")),
        };
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, change))
    }
}

// --- Agreed lines: the user's, and an agent's whose profile names them ---

pub struct AddExpectations;

/// An agreed line.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewExpectation {
    /// Left out: the first free of `e1`, `e2`…
    pub id: Option<String>,
    /// Such as `every Press.working_share since start >= 60%`: syntax gives the form.
    pub text: String,
    /// The scenarios it counts in, by name, at least one; none for a layout rule.
    pub scenarios: Option<Vec<String>>,
    pub assumptions: Option<String>,
    pub source: Option<String>,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddExpectationsInput {
    pub path: String,
    pub expectations: Option<Vec<NewExpectation>>,
    /// Instead of the list, a JSON file of it in your drafts folder.
    pub file: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for AddExpectations {
    const NAME: &'static str = "add_expectations";
    const DESCRIPTION: &'static str = "For the user: adds expectations (ADR 0030), agreed at once, each a line crabsim judges in each scenario it counts in.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::Profile;
    const CHANGES_MODELS: bool = true;
    type Input = AddExpectationsInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddExpectationsInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddExpectations {
    fn asked(input: &AddExpectationsInput) -> Result<Asked, OperationError> {
        let items = inline("expectations", &input.expectations)?;
        let labelled = items
            .iter()
            .enumerate()
            .map(|(place, line)| {
                let label = format!("expectations/{place} ({})", line.id.as_deref().unwrap_or(&line.text));
                let change = Change::AddExpectation {
                    id: line.id.clone(),
                    text: line.text.clone(),
                    scenarios: line.scenarios.clone(),
                    assumptions: line.assumptions.clone(),
                    source: line.source.clone(),
                };
                (label, change)
            })
            .collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, items.len()))
    }

    fn read_draft(catalogue: &Catalogue, input: &mut AddExpectationsInput) -> Result<Option<Given<()>>, OperationError> {
        read_list(catalogue, "expectations", &mut input.expectations, &mut input.file)
    }

    fn for_user(catalogue: &Catalogue) -> bool {
        catalogue.given(Self::NAME)
    }
}

pub struct SetExpectation;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetExpectationInput {
    pub path: String,
    pub id: String,
    /// What changes, `""` removing its assumptions or source.
    pub text: Option<String>,
    /// Every scenario it counts in.
    pub scenarios: Option<Vec<String>>,
    pub assumptions: Option<String>,
    pub source: Option<String>,
    pub expected_hash: Option<String>,
}

impl Operation for SetExpectation {
    const NAME: &'static str = "set_expectation";
    const DESCRIPTION: &'static str = "For the user: changes an agreed expectation.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::Profile;
    const CHANGES_MODELS: bool = true;
    type Input = SetExpectationInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetExpectationInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetExpectation {
    fn asked(input: &SetExpectationInput) -> Result<Asked, OperationError> {
        let change = Change::SetExpectation {
            id: input.id.clone(),
            text: input.text.clone(),
            scenarios: input.scenarios.clone(),
            assumptions: input.assumptions.clone(),
            source: input.source.clone(),
        };
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, change))
    }

    fn for_user(catalogue: &Catalogue) -> bool {
        catalogue.given(Self::NAME)
    }
}

pub struct RemoveExpectations;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveExpectationsInput {
    pub path: String,
    pub ids: Vec<String>,
    pub expected_hash: Option<String>,
}

impl Operation for RemoveExpectations {
    const NAME: &'static str = "remove_expectations";
    const DESCRIPTION: &'static str = "For the user: removes agreed expectations.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::Profile;
    const CHANGES_MODELS: bool = true;
    type Input = RemoveExpectationsInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RemoveExpectationsInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RemoveExpectations {
    fn asked(input: &RemoveExpectationsInput) -> Result<Asked, OperationError> {
        let labelled = input.ids.iter().enumerate().map(|(place, id)| (format!("ids/{place} ({id})"), Change::RemoveExpectation { id: id.clone() })).collect();
        Ok(Asked::new(&input.path, &input.expected_hash, labelled, input.ids.len()))
    }

    fn for_user(catalogue: &Catalogue) -> bool {
        catalogue.given(Self::NAME)
    }
}

// --- Scenarios: the user's too (ADR 0043) ---

pub struct AddScenario;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddScenarioInput {
    pub path: String,
    pub name: String,
    /// After the warm-up, a day by default.
    pub length: Option<String>,
    pub warm_up: Option<String>,
    /// Its number of runs: 10, or 1 where nothing is random, by default.
    pub observations: Option<u32>,
    /// By default only where nothing is random.
    pub runs_by_itself: Option<bool>,
    /// Its changed values, a row each, as syntax gives them with `kind` scenario.
    #[schemars(with = "Option<Vec<Map<String, Value>>>")]
    pub changes: Option<Vec<ChangedValueInput>>,
    pub expected_hash: Option<String>,
}

impl Operation for AddScenario {
    const NAME: &'static str = "add_scenario";
    const DESCRIPTION: &'static str = "For the user: adds a scenario (ADR 0043), conditions the model is checked under: its length, warm-up and number of runs, and the values that differ from the model's.";
    const EFFECT: Effect = Effect::Additive;
    const AUDIENCE: Audience = Audience::Profile;
    const CHANGES_MODELS: bool = true;
    type Input = AddScenarioInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: AddScenarioInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for AddScenario {
    fn asked(input: &AddScenarioInput) -> Result<Asked, OperationError> {
        let scenario = ScenarioInput {
            name: input.name.clone(),
            length: input.length.clone(),
            warm_up: input.warm_up.clone(),
            observations: input.observations,
            runs_by_itself: input.runs_by_itself,
            changes: input.changes.clone(),
        };
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::AddScenario(scenario)))
    }

    fn for_user(catalogue: &Catalogue) -> bool {
        catalogue.given(Self::NAME)
    }
}

pub struct SetScenario;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetScenarioInput {
    pub path: String,
    pub name: String,
    /// A new name, which the lines counting in it follow.
    pub to: Option<String>,
    /// What changes: `""`, or `0` runs, goes back to the default.
    pub length: Option<String>,
    pub warm_up: Option<String>,
    pub observations: Option<u32>,
    pub runs_by_itself: Option<bool>,
    /// Every row, replacing those it had.
    #[schemars(with = "Option<Vec<Map<String, Value>>>")]
    pub changes: Option<Vec<ChangedValueInput>>,
    pub expected_hash: Option<String>,
}

impl Operation for SetScenario {
    const NAME: &'static str = "set_scenario";
    const DESCRIPTION: &'static str = "For the user: changes a scenario, or renames it.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::Profile;
    const CHANGES_MODELS: bool = true;
    type Input = SetScenarioInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetScenarioInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetScenario {
    fn asked(input: &SetScenarioInput) -> Result<Asked, OperationError> {
        let scenario = ScenarioInput {
            name: input.name.clone(),
            length: input.length.clone(),
            warm_up: input.warm_up.clone(),
            observations: input.observations,
            runs_by_itself: input.runs_by_itself,
            changes: input.changes.clone(),
        };
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::SetScenario { to: input.to.clone(), scenario }))
    }

    fn for_user(catalogue: &Catalogue) -> bool {
        catalogue.given(Self::NAME)
    }
}

pub struct RemoveScenario;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveScenarioInput {
    pub path: String,
    pub name: String,
    pub expected_hash: Option<String>,
}

impl Operation for RemoveScenario {
    const NAME: &'static str = "remove_scenario";
    const DESCRIPTION: &'static str = "For the user: removes a scenario, refused while an expectation counts in it alone.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::Profile;
    const CHANGES_MODELS: bool = true;
    type Input = RemoveScenarioInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: RemoveScenarioInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for RemoveScenario {
    fn asked(input: &RemoveScenarioInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::RemoveScenario { name: input.name.clone() }))
    }

    fn for_user(catalogue: &Catalogue) -> bool {
        catalogue.given(Self::NAME)
    }
}

pub struct SetStream;

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetStreamInput {
    pub path: String,
    pub name: String,
    pub stream: u64,
    pub expected_hash: Option<String>,
}

impl Operation for SetStream {
    const NAME: &'static str = "set_stream";
    const DESCRIPTION: &'static str = "For the user: gives an instance another stream, which ends pairing with every earlier run of it. crabsim gives each instance its stream when it's placed.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    const CHANGES_MODELS: bool = true;
    type Input = SetStreamInput;
    type Output = ChangeOutput;

    fn run(catalogue: &Catalogue, input: SetStreamInput) -> Result<ChangeOutput, OperationError> {
        perform::<Self>(catalogue, input)
    }
}

impl Asks for SetStream {
    fn asked(input: &SetStreamInput) -> Result<Asked, OperationError> {
        Ok(Asked::one(Self::NAME, &input.path, &input.expected_hash, Change::SetStream { name: input.name.clone(), stream: input.stream }))
    }
}
