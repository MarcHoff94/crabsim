//! An observer's fields (ADR 0038): `on_change` on an object or an MU class, the code it calls and
//! the entries of its `when`, one row each: the value it watches, chosen from what the object or
//! MU class has, how it is compared and what with. Each row's number is the `entry` the code is
//! told, counted from 0. Plain Rust with no egui types, so it is tested without a window; each
//! entry is checked by `Workspace::observer_entry_problem`, given in by the window as the rows
//! change. The model file reads only the table now (issue 338, PR 2): this form of the first form
//! is the window's until it becomes the table (PR 4), and saving it is refused meanwhile.

use crate::attributes::{CodeFunction, HookForm};
use crabsim::AttributeType;
use crabsim_model::expect::Comparison;
use crabsim_model::State;
use serde_json::{json, Map, Value};

/// A value an observer can watch, by its name as `when` writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Watchable {
    pub name: String,
    pub kind: Watch,
}

/// What kind of value it is, which says how it is compared.
#[derive(Debug, Clone, PartialEq)]
pub enum Watch {
    /// An object's state, with the states it can be in.
    State(Vec<State>),
    /// The MUs an object holds, a whole number.
    Mus,
    /// A Station's process time.
    ProcessTime,
    /// An MU class's attribute, of its type, with the texts it can hold if it is text.
    Attribute { kind: AttributeType, texts: Vec<String> },
}

impl Watch {
    /// The ways a value of this kind is compared, in a menu's order.
    pub fn hows(&self) -> Vec<How> {
        let comparisons: &[Comparison] = match self {
            Watch::State(_) => return vec![How::Every, How::OneOf, How::NoneOf],
            Watch::Attribute { kind: AttributeType::Bool | AttributeType::Text, .. } => &COMPARISONS[..2],
            _ => &COMPARISONS,
        };
        std::iter::once(How::Every).chain(comparisons.iter().map(|&comparison| How::Compare(comparison))).collect()
    }

    /// The hint in an empty field for what a value is compared with.
    pub fn hint(&self) -> &'static str {
        match self {
            Watch::State(_) => "",
            Watch::Mus => "whole number",
            Watch::ProcessTime => "time, such as 90s",
            Watch::Attribute { kind, .. } => match kind {
                AttributeType::Int => "whole number",
                AttributeType::Float => "number",
                AttributeType::Time => "time, such as 90s",
                AttributeType::Bool => "true or false",
                AttributeType::Text => "text",
            },
        }
    }

    /// The values to choose from rather than type, for true or false and for texts.
    pub fn choices(&self) -> Vec<String> {
        match self {
            Watch::Attribute { kind: AttributeType::Bool, .. } => vec!["true".into(), "false".into()],
            Watch::Attribute { kind: AttributeType::Text, texts } => texts.clone(),
            _ => Vec::new(),
        }
    }
}

/// The comparisons of a number, a count or a time, in a menu's order.
pub const COMPARISONS: [Comparison; 6] = [Comparison::Equal, Comparison::NotEqual, Comparison::Below, Comparison::AtMost, Comparison::Above, Comparison::AtLeast];

/// How a row compares its value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum How {
    /// Every change of it calls, the value written bare.
    Every,
    /// A state among those ticked: `state = <state>`, or `state in` a list.
    OneOf,
    /// A state among none of those ticked: `state != <state>`, or `state not in` a list.
    NoneOf,
    /// Compared with what is typed.
    Compare(Comparison),
}

impl How {
    /// Its words in the row's menu.
    pub fn label(self) -> &'static str {
        match self {
            How::Every => "every change",
            How::OneOf => "is one of",
            How::NoneOf => "is none of",
            How::Compare(comparison) => written(comparison),
        }
    }
}

fn written(comparison: Comparison) -> &'static str {
    match comparison {
        Comparison::AtLeast => ">=",
        Comparison::AtMost => "<=",
        Comparison::Above => ">",
        Comparison::Below => "<",
        Comparison::Equal => "=",
        Comparison::NotEqual => "!=",
        Comparison::In => "in",
        Comparison::NotIn => "not in",
    }
}

/// An entry of the first form's `when`, which the model file no longer reads (issue 338, PR 2):
/// kept here only until the window's form becomes the table (PR 4).
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Every(String),
    States { states: Vec<State>, comparison: Comparison },
    Compare { name: String, comparison: Comparison, value: String },
}

const SIGNS: [(&str, Comparison); 6] =
    [(">=", Comparison::AtLeast), ("<=", Comparison::AtMost), ("!=", Comparison::NotEqual), (">", Comparison::Above), ("<", Comparison::Below), ("=", Comparison::Equal)];

impl Entry {
    /// Reads an entry as the first form wrote it, or says why it doesn't read.
    pub fn parse(text: &str) -> Result<Entry, String> {
        let text = text.trim();
        if crabsim_model::rules::is_name(text) {
            return Ok(Entry::Every(text.to_string()));
        }
        let sign = |rest: &str| SIGNS.iter().find(|(sign, _)| rest.starts_with(sign)).map(|(sign, comparison)| (*comparison, rest[sign.len()..].trim().to_string()));
        if let Some(rest) = text.strip_prefix("state").map(str::trim_start) {
            let (comparison, names) = if let Some(names) = rest.strip_prefix("not in ") {
                (Comparison::NotIn, names.to_string())
            } else if let Some(names) = rest.strip_prefix("in ") {
                (Comparison::In, names.to_string())
            } else {
                match sign(rest) {
                    Some((found @ (Comparison::Equal | Comparison::NotEqual), names)) => (found, names),
                    _ => return Err("`state` is compared with =, !=, in or not in".into()),
                }
            };
            let states = names.split(',').map(str::trim).filter(|name| !name.is_empty()).map(|name| State::from_name(name).ok_or_else(|| format!("`{name}` isn't a state"))).collect::<Result<Vec<State>, String>>()?;
            if states.is_empty() {
                return Err("it names no state".into());
            }
            return Ok(Entry::States { states, comparison });
        }
        let at = text.find(['<', '>', '=', '!']).ok_or_else(|| format!("`{text}` doesn't read"))?;
        let name = text[..at].trim();
        match sign(&text[at..]) {
            Some((comparison, value)) if crabsim_model::rules::is_name(name) && !value.is_empty() => Ok(Entry::Compare { name: name.to_string(), comparison, value }),
            _ => Err(format!("`{text}` doesn't read")),
        }
    }

    /// The value it watches.
    pub fn value(&self) -> &str {
        match self {
            Entry::Every(name) | Entry::Compare { name, .. } => name,
            Entry::States { .. } => "state",
        }
    }
}

/// One entry of `when` as a row.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryRow {
    /// The value it watches, by name.
    pub value: String,
    pub how: How,
    /// With `OneOf` or `NoneOf`, the states ticked.
    pub states: Vec<State>,
    /// With `Compare`, what it is compared with, as typed.
    pub text: String,
    /// An entry the file has that doesn't read as a row, kept as written to be typed over.
    pub written: Option<String>,
    /// What the model file's reading said of the entry last checked, and that entry.
    pub problem: Option<String>,
    pub checked: Option<String>,
}

impl EntryRow {
    /// A row calling at every change of `value`.
    pub fn every(value: &str) -> EntryRow {
        EntryRow { value: value.to_string(), how: How::Every, states: Vec::new(), text: String::new(), written: None, problem: None, checked: None }
    }

    /// The row of an entry as a file writes it.
    pub fn read(text: &str) -> EntryRow {
        let mut row = EntryRow::every("");
        match Entry::parse(text) {
            Ok(Entry::Every(name)) => row.value = name,
            Ok(Entry::States { states, comparison }) => {
                row.value = "state".into();
                row.how = if matches!(comparison, Comparison::Equal | Comparison::In) { How::OneOf } else { How::NoneOf };
                row.states = states;
            }
            Ok(Entry::Compare { name, comparison, value }) => {
                row.value = name;
                row.how = How::Compare(comparison);
                row.text = value;
            }
            Err(_) => row.written = Some(text.to_string()),
        }
        row
    }

    /// The entry as a file writes it.
    pub fn entry(&self) -> String {
        if let Some(written) = &self.written {
            return written.trim().to_string();
        }
        let states = || self.states.iter().map(|state| state.name()).collect::<Vec<_>>().join(", ");
        match self.how {
            How::Every => self.value.clone(),
            How::OneOf if self.states.len() == 1 => format!("state = {}", states()),
            How::OneOf => format!("state in {}", states()),
            How::NoneOf if self.states.len() == 1 => format!("state != {}", states()),
            How::NoneOf => format!("state not in {}", states()),
            How::Compare(comparison) => format!("{} {} {}", self.value, written(comparison), self.text.trim()),
        }
    }

    /// What is wrong with the row before the model file reads it: no state ticked, or nothing
    /// to compare with.
    pub fn own_problem(&self) -> Option<String> {
        match self.how {
            _ if self.written.is_some() => None,
            How::OneOf | How::NoneOf if self.states.is_empty() => Some("Tick at least one state.".into()),
            How::Compare(_) if self.text.trim().is_empty() => Some(format!("Give what `{}` is compared with.", self.value)),
            _ => None,
        }
    }

    /// Watches `value` instead, keeping how it compares where that fits the new value's kind.
    pub fn watch(&mut self, value: &Watchable) {
        if self.value == value.name && self.written.is_none() {
            return;
        }
        self.value = value.name.clone();
        self.written = None;
        if !value.kind.hows().contains(&self.how) {
            self.how = How::Every;
        }
        self.states.retain(|state| matches!(&value.kind, Watch::State(can_be) if can_be.contains(state)));
        if !value.kind.choices().is_empty() && !value.kind.choices().contains(&self.text) {
            self.text.clear();
        }
    }
}

/// An observer's fields: the code it calls, and either every change of every value or the rows
/// of its `when`.
#[derive(Debug, Clone, PartialEq)]
pub struct ObserverForm {
    pub code: HookForm,
    /// `None` for an observer of every change of every value, which a file says by leaving `when`
    /// out.
    pub when: Option<Vec<EntryRow>>,
    /// What it can watch, given by the window from the model (`Workspace::watchable`): with
    /// several objects selected, what all of them can.
    pub watchable: Vec<Watchable>,
    /// The classes whose observers the entries are checked as: the instance's class, the class
    /// of the class window, or each selected object's.
    pub classes: Vec<String>,
    /// The row whose removal waits for a yes, as rows after it would take other numbers.
    pub removing: Option<usize>,
}

impl ObserverForm {
    /// The fields of an observer as a file writes it, `{"code": {…}, "when": [...]}`, or of none.
    pub fn from_value(value: Option<&Value>) -> ObserverForm {
        let code = HookForm::observer(value.and_then(|value| value.get("code")));
        let when = value.and_then(|value| value.get("when")).and_then(Value::as_array).map(|entries| entries.iter().map(|entry| EntryRow::read(entry.as_str().unwrap_or_default())).collect());
        ObserverForm { code, when, watchable: Vec::new(), classes: Vec::new(), removing: None }
    }

    /// Gives the functions to choose from, as a hook's fields have.
    pub fn declare(&mut self, functions: &[CodeFunction], objects: &[String]) {
        self.code.declare(functions, objects);
    }

    /// What it watches by name.
    pub fn watchable(&self, name: &str) -> Option<&Watchable> {
        self.watchable.iter().find(|value| value.name == name)
    }

    /// A new observer, its function just chosen, watches only every change of its first value,
    /// `state` on an object, rather than every change of every value, which on a busy object is
    /// several calls an MU. Switching to every change stays the user's choice.
    pub fn start(&mut self) {
        if self.when.is_none()
            && let Some(first) = self.watchable.first()
        {
            self.when = Some(vec![EntryRow::every(&first.name)]);
        }
    }

    /// Adds a row at the end, every change of the first value no row watches yet, else of the
    /// first.
    pub fn add_row(&mut self) {
        let rows = self.when.get_or_insert_with(Vec::new);
        let value = self.watchable.iter().find(|value| !rows.iter().any(|row| row.value == value.name)).or(self.watchable.first());
        rows.push(EntryRow::every(value.map_or("state", |value| value.name.as_str())));
    }

    /// Asks to take row `place` out: done at once when it is the last, since no other row moves,
    /// and otherwise waiting for `confirm_removal`. Returns whether it was taken out.
    pub fn remove_row(&mut self, place: usize) -> bool {
        let Some(rows) = self.when.as_mut() else { return false };
        if place + 1 >= rows.len() {
            rows.truncate(place);
            self.removing = None;
            return true;
        }
        self.removing = Some(place);
        false
    }

    /// Takes out the row waiting for a yes, the rows after it moving up a number.
    pub fn confirm_removal(&mut self) {
        if let (Some(place), Some(rows)) = (self.removing.take(), self.when.as_mut())
            && place < rows.len()
        {
            rows.remove(place);
        }
    }

    /// Has each row's entry checked by `problem`, the model file's reading, when it changed since
    /// it was last checked.
    pub fn check(&mut self, problem: impl Fn(&str) -> Option<String>) {
        for row in self.when.iter_mut().flatten() {
            let entry = row.entry();
            if row.checked.as_deref() != Some(entry.as_str()) {
                row.problem = if row.own_problem().is_some() { None } else { problem(&entry) };
                row.checked = Some(entry);
            }
        }
    }

    /// The observer as a model file writes it, `null` for none, or what is wrong.
    pub fn value(&self) -> Result<Value, String> {
        if !self.code.is_set() {
            return Ok(Value::Null);
        }
        let mut observer = Map::new();
        observer.insert("code".into(), self.code.call()?);
        if let Some(rows) = &self.when {
            if rows.is_empty() {
                return Err("Add an entry, or call it at every change.".into());
            }
            // Each row says its own problem; this only holds the value back.
            if rows.iter().any(|row| row.own_problem().is_some() || row.problem.is_some()) {
                return Err("Change the entries marked first.".into());
            }
            observer.insert("when".into(), json!(rows.iter().map(EntryRow::entry).collect::<Vec<_>>()));
        }
        Ok(Value::Object(observer))
    }

    /// Whether the fields hold what `value`, an observer as the file has it, would give.
    pub fn matches(&self, value: Option<&Value>) -> bool {
        let given = value.filter(|value| !value.is_null());
        let given = ObserverForm::from_value(given).value_unchecked();
        self.value_unchecked() == given
    }

    /// The value without the model's checks, for comparing.
    fn value_unchecked(&self) -> Value {
        if !self.code.is_set() {
            return Value::Null;
        }
        let mut observer = Map::new();
        observer.insert("code".into(), self.code.call().map(crate::attributes::loosely).unwrap_or_else(|problem| json!(problem)));
        if let Some(rows) = &self.when {
            observer.insert("when".into(), json!(rows.iter().map(EntryRow::entry).collect::<Vec<_>>()));
        }
        Value::Object(observer)
    }
}

/// An observer in a few words, for a folded header and the read-only line during a run: its
/// function, then what it watches, such as "lines.react when state in failed, blocked; mus >= 3".
pub fn summary(value: &Value) -> String {
    let function = value.pointer("/code/function").and_then(Value::as_str).unwrap_or("no function");
    match value.get("when").and_then(Value::as_array) {
        Some(entries) => format!("{function} when {}", entries.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; ")),
        None => format!("{function} at every change"),
    }
}
