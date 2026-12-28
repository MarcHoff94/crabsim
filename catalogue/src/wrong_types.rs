//! Values of the wrong type, which no change saves (ADR 0044, spec issue 403, T3): an attribute's
//! type is the same in every model, or for one of the user's own the one its class declares, so a
//! value of another one can never be right, unlike an object
//! that isn't there yet or a number out of range, which are problems a model may have between two
//! changes (ADR 0041). A file changed outside crabsim opens with its wrong values as problems, and
//! may be changed while it has them: a change is refused only for those it adds.

use crate::{ErrorKind, ModelProblem, OperationError};
use crabsim_model::{Attribute, Changeable, Model, RequestState, ValueType, BUILT_IN_CLASSES};
use serde_json::Value;
use std::collections::HashMap;

/// A value of the wrong type in a model file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WrongValue {
    /// A JSON Pointer to it.
    pub pointer: String,
    /// The instance, class or scenario it is on.
    pub name: Option<String>,
    pub message: String,
    /// What it is told by once names and places changed: the attribute, the field and the value.
    key: (String, String, String),
}

/// Every value of the wrong type in the model file `json`, which reads as `model`: attributes of
/// instances and classes, and what scenarios set. The parameters of code aren't among them: they
/// are the module's to declare, and it may be built again (`Model::code_problems`).
pub(crate) fn wrong_values(json: &Value, model: &Model) -> Vec<WrongValue> {
    let mut found = Vec::new();
    for (list, above) in [("instances", "class"), ("classes", "parent")] {
        for (place, owner) in items(json, list) {
            let name = owner.get("name").and_then(Value::as_str);
            // The built-in class it is of, by which some attributes' types differ. With no sound
            // chain of classes a value is wrong only if it is for every class it could be of.
            let of_class = |class: Option<&str>| class.and_then(|class| model.chain(class)).map(|(_, built_in)| built_in);
            let own = if list == "classes" { of_class(name) } else { None };
            let built_ins = match own.or_else(|| of_class(owner.get(above).and_then(Value::as_str))) {
                Some(built_in) => vec![built_in],
                None => BUILT_IN_CLASSES.to_vec(),
            };
            for (written, value) in owner.get("attributes").and_then(Value::as_object).into_iter().flatten() {
                let Some(attribute) = Attribute::ALL.into_iter().find(|attribute| attribute.name() == written) else {
                    // An attribute of the user's own, whose type its declaration gives.
                    found.extend(model.wrong_own_value(written, value).into_iter().map(|(below, message)| WrongValue {
                        key: key(written, &below, value.pointer(&below)),
                        pointer: format!("/{list}/{place}/attributes/{}{below}", written.replace('~', "~0").replace('/', "~1")),
                        name: name.map(str::to_owned),
                        message,
                    }));
                    continue;
                };
                let mut wrong = built_ins.iter().filter(|built_in| attribute.applies_to(built_in)).map(|built_in| model.wrong_types(attribute, built_in, value));
                let Some(mut least) = wrong.next() else { continue };
                for other in wrong {
                    if other.len() < least.len() {
                        least = other;
                    }
                }
                found.extend(least.into_iter().map(|wrong| WrongValue {
                    key: key(written, &wrong.pointer, value.pointer(&wrong.pointer)),
                    pointer: format!("/{list}/{place}/attributes/{written}{}", wrong.pointer),
                    name: name.map(str::to_owned),
                    message: wrong.message,
                }));
                if attribute == Attribute::Rows && let Some(name) = name {
                    found.extend(cells(model, list == "classes", name).into_iter().map(|(below, message)| WrongValue {
                        key: key(written, &below, value.pointer(&below)),
                        pointer: format!("/{list}/{place}/attributes/rows{below}"),
                        name: Some(name.to_string()),
                        message,
                    }));
                }
            }
        }
    }
    scenarios(json, "", &mut found);
    for (place, request) in items(json, "requests").filter(|(_, request)| !matches!(request.get("state").and_then(Value::as_str), Some("accepted" | "declined"))) {
        scenarios(request, &format!("/requests/{place}"), &mut found);
    }
    found
}

/// The cells not of their columns' types in the rows the table `name`, an instance or a class, gives
/// itself in the model file.
fn cells(model: &Model, class: bool, name: &str) -> Vec<(String, String)> {
    let (own, resolved) = if class {
        (model.classes.iter().find(|class| class.name == name).map(|class| &class.attributes), model.resolve_class(name))
    } else {
        let index = model.instances.iter().position(|instance| instance.name == name);
        (index.map(|index| &model.instances[index].attributes), index.and_then(|index| model.resolve(index)))
    };
    match (own.and_then(|own| own.rows.as_ref()), resolved) {
        (Some(rows), Some(resolved)) => model.wrong_cells(rows, &resolved.attributes.table_columns(resolved.built_in)),
        _ => Vec::new(),
    }
}

/// The most of a refusal's values told of: a pasted column of the wrong type has one for each row.
const MOST_TOLD: usize = 50;

/// The values of the wrong type in the `scenarios` of `owner`, the model or a request at `at`.
fn scenarios(owner: &Value, at: &str, found: &mut Vec<WrongValue>) {
    for (place, scenario) in items(owner, "scenarios") {
        let name = scenario.get("name").and_then(Value::as_str);
        let mut wrong = |inner: String, field: &str, value: &Value, message: String| {
            found.push(WrongValue { pointer: format!("{at}/scenarios/{place}{inner}"), name: name.map(str::to_owned), message, key: key("scenarios", field, Some(value)) });
        };
        let time = ValueType::Single(crabsim_model::Type::Time);
        let whole = ValueType::Single(crabsim_model::Type::Int);
        for (field, kind) in [("length", &time), ("warm_up", &time), ("observations", &whole)] {
            for (value, refused) in scenario.get(field).into_iter().flat_map(|value| kind.wrong(value).into_iter().map(move |refused| (value, refused))) {
                wrong(format!("/{field}"), field, value, refused.message);
            }
        }
        for (row, change) in items(scenario, "changes") {
            let changeable = change.get("attribute").and_then(Value::as_str).and_then(|name| Changeable::named(name).ok());
            let (Some(changeable), Some(value)) = (changeable, change.get("value")) else { continue };
            // Those of the user's own have their type from the model: see `refuse_in_scenarios`.
            let message = match &changeable {
                Changeable::Own(_) => changeable.read(value).err(),
                built_in => built_in.wrong_type(value),
            };
            if let Some(message) = message {
                wrong(format!("/changes/{row}/value"), changeable.name(), value, message);
            }
        }
    }
}

/// The values scenarios give attributes of the user's own in `model` that are of the wrong type by
/// what the classes of `declaring` declare. Such a value is a problem of its scenario, not of the
/// model, so the model reads with it.
fn own_in_scenarios(model: &Model, declaring: &Model) -> Vec<WrongValue> {
    let agreed = model.scenarios.iter().enumerate().map(|(place, scenario)| (format!("/scenarios/{place}"), scenario));
    let waiting = model.requests.iter().enumerate().filter(|(_, request)| request.state == RequestState::Waiting);
    let proposed = waiting.flat_map(|(at, request)| request.scenarios.iter().enumerate().filter_map(move |(place, draft)| Some((format!("/requests/{at}/scenarios/{place}"), draft.scenario.as_ref()?))));
    let rows = agreed.chain(proposed).flat_map(|(at, scenario)| scenario.changes.iter().enumerate().map(move |(row, change)| (format!("{at}/changes/{row}/value"), scenario, change)));
    rows.filter(|(_, _, change)| matches!(change.attribute, Changeable::Own(_)))
        .filter_map(|(pointer, scenario, change)| {
            let value = change.value.to_json();
            let message = declaring.wrong_changed_value(&change.attribute, &value)?;
            Some(WrongValue { pointer, name: Some(scenario.name.clone()), message, key: key("scenarios", change.attribute.name(), Some(&value)) })
        })
        .collect()
}

/// Refuses `what` for each value of the wrong type `after`'s scenarios give an attribute of the
/// user's own that `before` gives as wrongly, by `after`'s types. So an attribute given another type
/// leaves the values scenarios have for it as problems of theirs, as it does with expectations: an
/// agent couldn't change them. Free where no scenario changes an attribute of the user's own.
pub(crate) fn refuse_in_scenarios(before: impl FnOnce() -> Option<Model>, after: &Model, what: &str) -> Result<(), OperationError> {
    let wrong = own_in_scenarios(after, after);
    if wrong.is_empty() {
        return Ok(());
    }
    refuse(&before().map(|before| own_in_scenarios(&before, after)).unwrap_or_default(), wrong, what)
}

/// As `refuse_in_scenarios` tells them, each by its scenario and message, to find the change that
/// made one.
pub(crate) fn told_in_scenarios(model: &Model) -> Vec<(Option<String>, String)> {
    own_in_scenarios(model, model).into_iter().map(|wrong| (wrong.name, wrong.message)).collect()
}

fn key(attribute: &str, pointer: &str, value: Option<&Value>) -> (String, String, String) {
    let field = pointer.rsplit('/').find(|part| part.parse::<usize>().is_err()).unwrap_or_default();
    (attribute.to_string(), field.to_string(), value.map(Value::to_string).unwrap_or_default())
}

/// The items of the list `key` in `owner`, by place, none if it isn't one.
fn items<'v>(owner: &'v Value, key: &str) -> impl Iterator<Item = (usize, &'v Value)> {
    owner.get(key).and_then(Value::as_array).into_iter().flatten().enumerate()
}

/// Of `after`, those `before` didn't have. Counted rather than told by their names, which a change
/// may have given the object, so a renaming of what holds one isn't taken for a new one.
fn added(before: &[WrongValue], after: Vec<WrongValue>) -> Vec<WrongValue> {
    let mut had: HashMap<&(String, String, String), usize> = HashMap::new();
    for wrong in before {
        *had.entry(&wrong.key).or_default() += 1;
    }
    let mut had_here = |wrong: &WrongValue| had.get_mut(&wrong.key).filter(|left| **left > 0).map(|left| *left -= 1).is_some();
    // Those of the same object first, so what is named is what is new.
    let (same, others): (Vec<_>, Vec<_>) = after.into_iter().partition(|wrong| before.iter().any(|had| had.key == wrong.key && had.name == wrong.name));
    let mut new: Vec<WrongValue> = Vec::new();
    for wrong in same.into_iter().chain(others) {
        if !had_here(&wrong) {
            new.push(wrong);
        }
    }
    new
}

/// Refuses `what` for each value of the wrong type in `after` that `before` didn't have, each a
/// problem saying where it is and how such a value is written. Nothing was saved by then.
pub(crate) fn refuse(before: &[WrongValue], after: Vec<WrongValue>, what: &str) -> Result<(), OperationError> {
    let new = added(before, after);
    if new.is_empty() {
        return Ok(());
    }
    let pointers: Vec<&str> = new.iter().map(|wrong| wrong.pointer.as_str()).collect();
    let said = match new.len() {
        1 => "a value of the wrong type, which crabsim never saves. Nothing was changed. The problem says how to write it".to_string(),
        count => format!("{count} values of the wrong type, which crabsim never saves. Nothing was changed. The {}problems say how to write them", if count > MOST_TOLD { format!("first {MOST_TOLD} ") } else { String::new() }),
    };
    let mut error = OperationError::new(ErrorKind::InvalidInput, format!("{what} would leave {said}{}", crate::syntax::hint(&pointers)));
    error.problems = new.into_iter().take(MOST_TOLD).map(|wrong| ModelProblem { pointer: wrong.pointer, name: wrong.name, message: wrong.message, change: None, count: None, names: Vec::new() }).collect();
    Err(error)
}
