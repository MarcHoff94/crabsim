//! An object's own attributes (ADR 0044) while the model runs: what each is now, read from the
//! run's full state, and what the user sets one to from outside, as an intervention. A run holds
//! every value as a number, and a text or an object as its place in the model's; what those mean
//! is the model's attribute table (`Workspace::attribute_table`). Plain Rust with no egui types,
//! so it is tested without a window.

use crate::value_types::Part;
use crabsim::{AttributeId, RunState, SetTo};
use crabsim_model::{AttributeTable, OwnValue, Type};
use serde_json::Value;

/// One of an object's own attributes as the run has it.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnNow {
    pub name: String,
    pub kind: Type,
    /// What it is now, in words: "40%", "0:01:30", "Press 2", "no object".
    pub now: String,
}

/// The own attributes the object `object` has in `state`, in the order its classes declare them.
/// Empty before Init, and for an object without any.
pub fn now(table: &AttributeTable, state: &RunState, object: u32) -> Vec<OwnNow> {
    let Ok(at) = state.object_attributes.binary_search_by_key(&object, |attributes| attributes.object) else { return Vec::new() };
    state.object_attributes[at]
        .values
        .iter()
        .filter_map(|&(id, value)| {
            let kind = table.kinds.get(usize::from(id))?.clone();
            Some(OwnNow { name: table.names[usize::from(id)].clone(), now: words(table, state, id, value), kind })
        })
        .collect()
}

/// A value as the run holds it, in words, a text the run added included.
fn words(table: &AttributeTable, state: &RunState, id: AttributeId, value: f64) -> String {
    let added = || state.added_texts.get((value as usize).checked_sub(table.texts.len())?);
    // Code adds up shares and lengths, whose last digits say nothing: 41.000000000000003%.
    let rounded = |value: f64| (value * 1e6).round() / 1e6;
    match (table.value(id, value), table.kinds.get(usize::from(id))) {
        (Some(OwnValue::Share(value)), Some(kind)) => value_words(&OwnValue::Share(rounded(value)), kind),
        (Some(OwnValue::Number(value)), Some(kind)) => value_words(&OwnValue::Number(rounded(value)), kind),
        (Some(value), Some(kind)) => value_words(&value, kind),
        (None, Some(Type::String | Type::Enum(_))) if value >= 0.0 => added().cloned().unwrap_or_else(|| table.word(id, value)),
        _ => table.word(id, value),
    }
}

/// A value of an own attribute in words, with its unit.
pub fn value_words(value: &OwnValue, kind: &Type) -> String {
    match (value, kind) {
        (OwnValue::Text(text), Type::Object(_)) if text.is_empty() => "no object".to_string(),
        (OwnValue::Text(text), _) if text.is_empty() => "no text".to_string(),
        (OwnValue::Time(time), _) => crabsim::time::format_time_exact(*time),
        (value, kind) => match crate::value_types::unit(kind) {
            "" | "%" => value.written(),
            unit => format!("{} {unit}", value.written()),
        },
    }
}

/// An own attribute set during a run.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnSet {
    pub name: String,
    pub id: AttributeId,
    /// As the engine takes it.
    pub to: SetTo,
    /// As the model file writes it, for keeping it.
    pub written: Value,
    /// In words, for its mark.
    pub words: String,
    /// Whether that is what the model gives it, so that Reset has nothing to keep.
    pub as_configured: bool,
}

/// The own attribute `name` set to what was typed into `field`, or what is wrong with it.
/// `configured` is what the model gives it on this object.
pub fn set(table: &AttributeTable, name: &str, field: &Part, configured: Option<&OwnValue>) -> Result<OwnSet, String> {
    let kind = &field.kind;
    // No text and no object are values too.
    let written = match kind {
        Type::String | Type::Object(_) if field.is_empty() => Value::from(""),
        _ => field.read()?.ok_or("give it a value")?,
    };
    set_to(table, name, &written, configured)
}

/// The same for a value as a model file writes it, such as a line of commands gives.
pub fn set_to(table: &AttributeTable, name: &str, written: &Value, configured: Option<&OwnValue>) -> Result<OwnSet, String> {
    let (id, kind) = table.id(name).zip(table.kind(name)).ok_or_else(|| format!("the run has no attribute `{name}`"))?;
    let given = match written {
        Value::Bool(value) => OwnValue::Bool(*value),
        Value::Number(number) => OwnValue::Number(number.as_f64().unwrap_or_default()),
        Value::String(text) => OwnValue::Text(text.clone()),
        _ => return Err(format!("`{name}` takes one value")),
    };
    let not = || format!("`{}` isn't {}", crate::attributes::summary(written), crabsim_model::types::with_article(kind));
    let value = crabsim_model::coerce(&given, kind).ok_or_else(not)?;
    let to = match (&value, kind) {
        (OwnValue::Text(text), Type::String) => SetTo::from(text.as_str()),
        (OwnValue::Text(text), Type::Enum(_)) if table.texts.contains(text) => SetTo::from(text.as_str()),
        (OwnValue::Text(_), Type::Enum(_)) => return Err(not()),
        (OwnValue::Text(object), Type::Object(_)) if !object.is_empty() && !table.objects.contains(object) => return Err(format!("the model has no object `{object}`")),
        (value, kind) => SetTo::Number(table.engine_value(value, kind)),
    };
    let as_configured = configured == Some(&value);
    Ok(OwnSet { name: name.to_string(), id, to, written: written.clone(), words: value_words(&value, kind), as_configured })
}
