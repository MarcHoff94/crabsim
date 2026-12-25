//! Attributes that are a list of entries, each a few fields: an Assembly station's `parts`, a
//! Disassembly station's `unload`, a class's `own_attributes` and an Indexing table's `places`.
//! An entry's fields are named as in the model file, each fitting its type. Plain Rust with no
//! egui types, so it is tested without a window.

use crate::attributes::Names;
use crate::pick::{Entries, Entry};
use crate::value_types::Part;
use crabsim_model::types::OWN_ATTRIBUTE_TYPES;
use crabsim_model::{Type, BUILT_IN_MU_CLASS};
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// An attribute of one's own that an object, a class or an MU has (ADR 0044): its name, its type,
/// the words or objects it can be, what it is unless something says otherwise, as a field shows
/// it, and the class that declares it.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnField {
    pub name: String,
    pub kind: Type,
    /// An enum's words, or the objects one of type Object can be. Empty for the other types.
    pub offers: Entries,
    pub default: String,
    pub declared_by: String,
}

impl OwnField {
    /// A field for a value of it, showing `value`.
    pub fn part(&self, label: impl Into<String>, value: Option<&Value>) -> Part {
        of_type(label, &self.kind, &self.offers, value)
    }
}

/// A field of the type of an attribute of one's own, with the words or objects it can be.
fn of_type(label: impl Into<String>, kind: &Type, offers: &Entries, value: Option<&Value>) -> Part {
    let part = Part::new(label, kind.clone(), value);
    if offers.is_empty() { part } else { part.offering(offers) }
}

/// What an attribute of one's own is where nothing gives it a value, in words.
pub fn nothing_given(kind: &Type, first_word: Option<&str>) -> String {
    match kind {
        Type::Int | Type::Float | Type::Length | Type::Speed | Type::Angle => "0",
        Type::Share => "0%",
        Type::Object(_) => "no object",
        Type::Bool => "false",
        Type::Time => "0s",
        Type::Enum(_) => first_word.unwrap_or_default(),
        _ => "no text",
    }
    .to_string()
}

/// What a list's entries are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Parts,
    Unload,
    OwnAttributes,
    Places,
}

impl Of {
    pub fn attribute(name: &str) -> Option<Of> {
        Some(match name {
            "parts" => Of::Parts,
            "unload" => Of::Unload,
            "own_attributes" => Of::OwnAttributes,
            "places" => Of::Places,
            _ => return None,
        })
    }

    /// One entry, in words.
    pub fn entry(self) -> &'static str {
        match self {
            Of::Parts => "part",
            Of::Unload => "entry",
            Of::OwnAttributes => "attribute",
            Of::Places => "place",
        }
    }

    /// What no entries means.
    pub fn none(self) -> &'static str {
        match self {
            Of::Parts => "No parts: nothing is put on the main MU.",
            Of::Unload => "No entries: nothing is taken off.",
            Of::OwnAttributes => "None of its own.",
            Of::Places => "No places.",
        }
    }
}

/// A list of entries as rows, each with its fields.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryRows {
    pub of: Of,
    pub rows: Vec<Vec<Part>>,
    classes: Entries,
    /// Every attribute an MU of the model has.
    attributes: Arc<Vec<OwnField>>,
    attribute_names: Entries,
    /// The model's own enums, each with its words, which an attribute of one's own can be of.
    enums: Arc<Vec<(String, Entries)>>,
    /// The model's object classes, each with its objects, which one of type Object can be of.
    object_classes: Arc<Vec<(String, Entries)>>,
    objects: Entries,
}

/// What a type of an attribute of one's own is, in a few words beside it, where its name alone
/// doesn't say it.
pub fn type_says(name: &str) -> &'static str {
    match name {
        "Int" => "a whole number",
        "Float" => "a number",
        "Bool" => "true or false",
        "Share" => "a percentage",
        "String" => "any text",
        "Object" => "any object of the model",
        _ => "",
    }
}

impl EntryRows {
    /// The rows of a value as a model file writes it: none without one.
    pub fn from_value(of: Of, value: Option<&Value>, names: &Names) -> EntryRows {
        let attribute_names = names.known_attributes.iter().map(|field| Entry::new(field.name.clone(), field.kind.to_string())).collect();
        let mut rows = EntryRows { of, rows: Vec::new(), classes: names.mu_classes.clone(), attributes: names.known_attributes.clone(), attribute_names: Arc::new(attribute_names), enums: names.enums.clone(), object_classes: names.object_classes.clone(), objects: names.instances.clone() };
        rows.rows = match value {
            Some(Value::Array(entries)) => entries.iter().map(|entry| rows.row(entry)).collect(),
            Some(Value::Object(declared)) if of == Of::OwnAttributes => declared.iter().map(|(name, declared)| rows.declared(name, declared)).collect(),
            _ => Vec::new(),
        };
        rows
    }

    fn row(&self, entry: &Value) -> Vec<Part> {
        let field = |label: &'static str, kind: Type| Part::new(label, kind, entry.get(label));
        let class = || Type::Class(Some(BUILT_IN_MU_CLASS.to_string()));
        match self.of {
            Of::Parts => vec![
                field("entrance", Type::Int).or_empty("by class"),
                field("class", class()).offering(&self.classes).or_empty("by entrance"),
                field("count", Type::String).or_empty("1"),
                field("process_time", Type::Time).or_empty("the station's"),
                field("match", Type::String).offering(&self.attribute_names).or_empty("any"),
            ],
            Of::Unload => {
                let condition = entry.get("where").unwrap_or(&Value::Null);
                vec![
                    field("class", class()).offering(&self.classes).or_empty("by attribute"),
                    Part::new("where", Type::String, condition.get("attribute")).offering(&self.attribute_names).or_empty("by class"),
                    self.compared(condition.get("attribute").and_then(Value::as_str).unwrap_or_default(), condition.get("equals")),
                    field("count", Type::String).or_empty("all"),
                    field("exit", Type::Int),
                ]
            }
            Of::OwnAttributes => self.declared("", entry),
            Of::Places => vec![field("process_time", Type::Time)],
        }
    }

    /// The field for what the attribute `name` is compared with, of its type.
    fn compared(&self, name: &str, value: Option<&Value>) -> Part {
        let part = match self.attributes.iter().find(|field| field.name == name) {
            Some(field) => field.part("equals", value),
            None => Part::new("equals", Type::String, value),
        };
        part.or_empty("")
    }

    fn declared(&self, name: &str, declared: &Value) -> Vec<Part> {
        let words = |words: &Entries| words.iter().map(|word| word.value.as_str()).collect::<Vec<_>>().join(", ");
        let enums = self.enums.iter().map(|(name, offers)| Entry::new(name.clone(), words(offers)));
        let of_classes = self.object_classes.iter().map(|(class, _)| Entry::new(Type::Object(Some(class.clone())).to_string(), "an object of this class"));
        // One of a few in a menu, or picked by typing where the model has many enums and classes.
        let types = OWN_ATTRIBUTE_TYPES.into_iter().map(|name| Entry::new(name, type_says(name))).chain(enums).chain(of_classes);
        let mut kind = Part::new("type", Type::Enum("type".into()), declared.get("type")).offering(&Arc::new(types.collect()));
        if kind.is_empty() {
            kind.text = "String".to_string();
        }
        let default = self.default_field(&kind.text, declared.get("default"));
        vec![Part::new("name", Type::String, Some(&json!(name))), kind, default]
    }

    /// The field for what an attribute of the type called `kind` is by default.
    fn default_field(&self, kind: &str, value: Option<&Value>) -> Part {
        let own = self.enums.iter().find(|(name, _)| name == kind);
        let read = Type::read(kind, &|_| own.map(|(name, _)| name.clone())).unwrap_or(Type::String);
        let offers = match &read {
            Type::Object(None) => self.objects.clone(),
            Type::Object(Some(of)) => self.object_classes.iter().find(|(class, _)| class == of).map_or_else(Entries::default, |(_, objects)| objects.clone()),
            _ => own.map_or_else(Entries::default, |(_, words)| words.clone()),
        };
        let nothing = nothing_given(&read, own.and_then(|(_, words)| words.first()).map(|word| word.value.as_str()));
        of_type("default", &read, &offers, value).or_empty(nothing)
    }

    /// Gives a field that goes by another its type again, as when an attribute's type or the
    /// attribute an entry goes by was chosen. What was typed stays only where it still reads.
    pub fn follow(&mut self, row: usize) {
        let Some(fields) = self.rows.get(row) else { return };
        let (place, fresh) = match self.of {
            Of::Unload => (2, self.compared(fields[1].text.trim(), None)),
            Of::OwnAttributes => (2, self.default_field(&fields[1].text, None)),
            _ => return,
        };
        let field = &mut self.rows[row][place];
        if field.kind != fresh.kind || field.offers != fresh.offers {
            let typed = std::mem::replace(field, fresh).text;
            let kept = Part { text: typed, ..field.clone() };
            if kept.read().is_ok_and(|value| value.is_some_and(|value| kept.offers.is_empty() || kept.offers.iter().any(|entry| value == json!(entry.value)))) {
                *field = kept;
            }
        }
    }

    pub fn add(&mut self) {
        let mut row = self.row(&Value::Null);
        // A new attribute has a name of its own to start from.
        if self.of == Of::OwnAttributes {
            row[0].text.clear();
        }
        self.rows.push(row);
    }

    pub fn remove(&mut self, place: usize) {
        if place < self.rows.len() {
            self.rows.remove(place);
        }
    }

    /// Swaps the entry at `place` with the one after it.
    pub fn swap_with_next(&mut self, place: usize) {
        if place + 1 < self.rows.len() {
            self.rows.swap(place, place + 1);
        }
    }

    /// Whether an entry was added and isn't whole yet, so nothing is wrong, only unfinished.
    pub fn unfinished(&self) -> bool {
        let one_of = |row: &[Part]| matches!(self.of, Of::Parts | Of::Unload) && row[0].is_empty() && row[1].is_empty();
        self.rows.iter().any(|row| one_of(row) || row.iter().any(|field| field.is_empty() && field.empty.is_none()))
    }

    /// Takes the names offered from `fresh`, made for the same value.
    pub(crate) fn offer(&mut self, fresh: EntryRows) {
        let types = (self.of == Of::OwnAttributes).then(|| fresh.declared("", &Value::Null)[1].offers.clone());
        for field in self.rows.iter_mut().flatten() {
            match field.label.as_str() {
                "class" => field.offers = fresh.classes.clone(),
                "where" | "match" => field.offers = fresh.attribute_names.clone(),
                "type" => field.offers = types.clone().unwrap_or_default(),
                _ => {}
            }
        }
        let rows = std::mem::take(&mut self.rows);
        *self = EntryRows { rows, ..fresh };
    }

    /// The value a model file writes, or what is wrong with the first entry that isn't whole.
    /// `null` for no entries, which a file says by leaving the attribute out.
    pub fn value(&self) -> Result<Value, String> {
        let mut list = Vec::new();
        let mut declared = Map::new();
        for (place, row) in self.rows.iter().enumerate() {
            let wrong = |problem: String| format!("{} {}: {problem}", self.of.entry(), place + 1);
            let mut fields = Map::new();
            for field in row {
                let value = match (self.of, field.label.as_str()) {
                    // A count is a number, or in words `mu.doors`, `up to 3` or `all`.
                    (Of::Parts | Of::Unload, "count") => field.read().map(|count| count.map(|count| count.as_str().and_then(|text| text.parse::<u64>().ok()).map_or(count.clone(), |n| json!(n)))),
                    _ => field.read(),
                };
                if let Some(value) = value.map_err(wrong)? {
                    fields.insert(field.label.clone(), value);
                }
            }
            match self.of {
                Of::Parts if fields.contains_key("entrance") == fields.contains_key("class") => return Err(wrong("give its entrance or its class, one of them".to_string())),
                Of::Unload => {
                    let by = (fields.remove("where"), fields.remove("equals"));
                    match (fields.contains_key("class"), by) {
                        (true, (None, _)) => {}
                        (false, (Some(attribute), Some(equals))) => {
                            fields.insert("where".into(), json!({ "attribute": attribute, "equals": equals }));
                        }
                        (false, (Some(_), None)) => return Err(wrong("give `equals` a value".to_string())),
                        _ => return Err(wrong("give its class, or the attribute it goes by, one of them".to_string())),
                    }
                }
                Of::OwnAttributes => {
                    let name = fields.remove("name").and_then(|name| name.as_str().map(str::to_string)).unwrap_or_default();
                    if declared.contains_key(&name) {
                        return Err(format!("two attributes are named `{name}`"));
                    }
                    declared.insert(name, Value::Object(std::mem::take(&mut fields)));
                    continue;
                }
                _ => {}
            }
            list.push(Value::Object(fields));
        }
        Ok(match self.of {
            _ if self.rows.is_empty() => Value::Null,
            Of::OwnAttributes => Value::Object(declared),
            _ => Value::Array(list),
        })
    }

    /// What is typed into every field.
    pub(crate) fn texts(&self) -> Vec<Vec<String>> {
        self.rows.iter().map(|row| row.iter().map(|field| field.text.clone()).collect()).collect()
    }
}
