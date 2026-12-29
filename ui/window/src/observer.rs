//! An observer's table (ADR 0038, amended by issue 327): `on_change` on an object, a class or an
//! MU class, one row per observed attribute with the function it calls and that function's `with`.
//! Every row that applies shows, its classes' too, each saying where it comes from: its own, a
//! class's as it is, its own in place of a class's, or a class's switched off. Each row changes on
//! its own, through set_instance_values or set_class_values on `on_change.<attribute>`, so a change
//! to one never rewrites the others. Plain Rust with no egui types, so it is tested without a
//! window.

use crate::attributes::{CodeFunction, HookForm};
use crate::inspector::AttributeChange;
use crate::pick::Entries;
use crabsim_model::{Applies, CodeUse};
use serde_json::{json, Value};

/// An attribute a row can observe on what the table is on, with the `Change<T>` it gives, such as
/// `failed` with `Change<Bool>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Observable {
    pub attribute: String,
    pub change: String,
}

/// One row as it applies: the attribute, where the row comes from, what the file has there and
/// the fields of its call.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub attribute: String,
    pub applies: Applies,
    /// The row as the file has it where it applies: `{"function": …, "with": {…}}`, or "off".
    pub given: Value,
    /// The function and its `with`, as typed: for a class's row, what replacing it would save.
    pub code: HookForm,
    /// Why its attribute doesn't fit what the table is on, as the model file's reading says.
    pub problem: Option<String>,
}

impl TableRow {
    /// A row as `get_attributes` gives it: `{attribute, value, applies, class}`.
    pub fn read(row: &Value) -> TableRow {
        let attribute = row["attribute"].as_str().unwrap_or_default().to_string();
        let class = row["class"].as_str().unwrap_or_default().to_string();
        let applies = match row["applies"].as_str() {
            Some("inherited") => Applies::Inherited(class),
            Some("replaces") => Applies::Replaces(class),
            Some("off") => Applies::Off(class),
            _ => Applies::Own,
        };
        let given = row.get("value").cloned().unwrap_or(Value::Null);
        let mut code = HookForm::observer(given.as_object().map(|_| &given));
        code.optional = false;
        TableRow { attribute, applies, given, code, problem: None }
    }

    /// The path a change operation names this row by, `on_change.failed`.
    pub fn path(&self) -> String {
        format!("on_change.{}", self.attribute)
    }

    /// Whether it calls code: not a class's row switched off.
    pub fn calls(&self) -> bool {
        !matches!(self.applies, Applies::Off(_))
    }

    /// The class it comes from, inherits, replaces or switches off: none for its own.
    pub fn class(&self) -> Option<&str> {
        match &self.applies {
            Applies::Own => None,
            Applies::Inherited(class) | Applies::Replaces(class) | Applies::Off(class) => Some(class),
        }
    }

    /// Where it comes from in a few words, for beside the row.
    pub fn source(&self) -> String {
        match &self.applies {
            Applies::Own => "set here".to_string(),
            Applies::Inherited(class) => format!("from class {class}"),
            Applies::Replaces(class) => format!("replaces class {class}'s"),
            Applies::Off(class) => format!("class {class}'s, switched off"),
        }
    }

    /// Whether the fields hold something other than what the file has, which Apply would save.
    pub fn waiting(&self) -> bool {
        if !self.calls() {
            return false;
        }
        let given = self.given.as_object().map(|_| crate::attributes::loosely(self.given.clone()));
        self.code.call().ok().map(crate::attributes::loosely) != given
    }

    /// Saves what the fields hold as its own row: on a class's row, in place of it. Refused with
    /// what is wrong with a parameter, or with no function chosen.
    pub fn apply(&self) -> Result<AttributeChange, String> {
        if !self.code.is_set() {
            return Err("Choose the function it calls.".into());
        }
        Ok(AttributeChange::Set(self.path(), self.code.call()?))
    }

    /// Switches a class's row off for this one, which still gets the rows its classes add later.
    /// None for a row that isn't a class's as it is.
    pub fn switch_off(&self) -> Option<AttributeChange> {
        matches!(self.applies, Applies::Inherited(_)).then(|| AttributeChange::Set(self.path(), json!("off")))
    }

    /// Takes its own row away: a replaced or switched-off class's row comes back, and a row on an
    /// attribute no class observes goes. None for a class's row as it is, which isn't its to take.
    pub fn restore(&self) -> Option<AttributeChange> {
        (!matches!(self.applies, Applies::Inherited(_))).then(|| AttributeChange::Restore(self.path()))
    }

    /// The fields back to what the file has, such as after a change was refused.
    pub fn reset(&mut self) {
        let before = std::mem::replace(&mut self.code, HookForm::observer(self.given.as_object().map(|_| &self.given)));
        self.code.optional = false;
        self.code.offer(&before);
    }
}

/// A row being added: the attribute chosen, then its function.
#[derive(Debug, Clone, PartialEq)]
pub struct NewRow {
    pub attribute: String,
    pub code: HookForm,
}

impl NewRow {
    /// Saves it as a row, once a function is chosen and its parameters read.
    pub fn apply(&self) -> Result<AttributeChange, String> {
        if !self.code.is_set() {
            return Err("Choose the function it calls.".into());
        }
        Ok(AttributeChange::Set(format!("on_change.{}", self.attribute), self.code.call()?))
    }
}

/// An observer's table: every row that applies, and what a new row can observe and call.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ObserverTable {
    pub rows: Vec<TableRow>,
    /// What a row can observe on what the table is on, in the format table's order, given by the
    /// window from the model (`Workspace::observe`).
    pub observable: Vec<Observable>,
    /// The functions the models folder's modules declare, each row offered those that observe
    /// its attribute's type.
    pub functions: Vec<CodeFunction>,
    /// The model's instances, which a parameter of type Object names.
    pub objects: Entries,
    /// A row being added, until it is saved or given up.
    pub adding: Option<NewRow>,
}

impl ObserverTable {
    /// The table of rows as `get_attributes` gives them in `on_change`.
    pub fn from_rows(rows: &[Value]) -> ObserverTable {
        let mut table = ObserverTable::default();
        table.set_rows(rows.iter().map(TableRow::read).collect());
        table
    }

    /// Gives the functions to choose from and the instances a parameter names.
    pub fn declare(&mut self, functions: &[CodeFunction], objects: &Entries) {
        self.functions = functions.to_vec();
        self.objects = objects.clone();
        let rows = std::mem::take(&mut self.rows);
        self.set_rows(rows);
    }

    /// Sets the rows, each offered the functions that fit its attribute.
    pub fn set_rows(&mut self, rows: Vec<TableRow>) {
        self.rows = rows;
        for place in 0..self.rows.len() {
            let taking = self.taking(&self.rows[place].attribute);
            self.rows[place].code.declare(&taking, &self.objects);
        }
    }

    /// The `Change<T>` a row on `attribute` gives its function, if it can be observed here.
    pub fn change_of(&self, attribute: &str) -> Option<&str> {
        self.observable.iter().find(|observable| observable.attribute == attribute).map(|observable| observable.change.as_str())
    }

    /// The functions a row on `attribute` can call: those taking its `Change<T>` that give back
    /// nothing. Without what can be observed known, every such function that observes something.
    pub fn fitting(&self, attribute: &str) -> Vec<CodeFunction> {
        self.taking(attribute).into_iter().filter(|function| function.fits(CodeUse::OnChange)).collect()
    }

    /// Those taking its `Change<T>`, whatever they give back: its fields offer the ones that fit
    /// and say why another named there doesn't.
    fn taking(&self, attribute: &str) -> Vec<CodeFunction> {
        let change = self.change_of(attribute);
        self.functions.iter().filter(|function| function.observes.is_some() && (change.is_none() || function.observes.as_deref() == change)).cloned().collect()
    }

    /// The attributes a new row can observe: those no row is on yet, a class's included, since
    /// an object or class observes each attribute once and a class's row is changed in its place.
    pub fn addable(&self) -> Vec<&Observable> {
        self.observable.iter().filter(|observable| !self.rows.iter().any(|row| row.attribute == observable.attribute)).collect()
    }

    /// Begins a row on `attribute`, offered the functions that fit it, the only one chosen at
    /// once.
    pub fn add(&mut self, attribute: &str) {
        let mut code = HookForm::observer(None);
        code.optional = false;
        code.declare(&self.taking(attribute), &self.objects);
        if let [only] = self.fitting(attribute).as_slice() {
            code.choose(&only.function);
        }
        self.adding = Some(NewRow { attribute: attribute.to_string(), code });
    }

    /// Takes over what was `typed` into the table before its rows were read again: what waits in
    /// a row the file still has as it was, and a row being added that no other has taken. Gives
    /// what a change in the file replaced, in words, but for the row on `applied`, which the
    /// window changed itself.
    pub fn keep_typed(&mut self, typed: ObserverTable, applied: Option<&str>) -> Vec<String> {
        let mut lost = Vec::new();
        for old in typed.rows.into_iter().filter(TableRow::waiting) {
            match self.rows.iter_mut().find(|row| row.attribute == old.attribute && row.applies == old.applies && row.given == old.given) {
                Some(row) => {
                    let fresh = std::mem::replace(&mut row.code, old.code);
                    row.code.offer(&fresh);
                }
                None => lost.push((old.attribute, old.code)),
            }
        }
        if let Some(mut adding) = typed.adding {
            if self.addable().iter().any(|observable| observable.attribute == adding.attribute) {
                adding.code.declare(&self.taking(&adding.attribute), &self.objects);
                self.adding = Some(adding);
            } else {
                lost.push((adding.attribute, adding.code));
            }
        }
        lost.retain(|(attribute, code)| {
            let call = code.call().ok().map(crate::attributes::loosely);
            applied != Some(attribute.as_str()) && !self.rows.iter().any(|row| row.attribute == *attribute && call == Some(crate::attributes::loosely(row.given.clone())))
        });
        let words = |(attribute, code): (String, HookForm)| match code.call() {
            Ok(call) if code.is_set() => format!("{attribute}: {}", row_words(&call)),
            _ => attribute,
        };
        lost.into_iter().map(words).collect()
    }

    /// Whether any row calls code, which a breakpoint can stop at.
    pub fn calls(&self) -> bool {
        self.rows.iter().any(TableRow::calls)
    }
}

/// An observer in a few words, for a folded header and the read-only line during a run: each row
/// that calls, its attribute and function, from the table as a model file writes it, such as
/// "failed: lines.down_or_up; mus: lines.count".
pub fn summary(value: &Value) -> String {
    let Some(rows) = value.as_object() else { return String::new() };
    rows.iter()
        .map(|(attribute, row)| match row {
            Value::String(off) => format!("{attribute}: {off}"),
            _ => format!("{attribute}: {}", row.get("function").and_then(Value::as_str).unwrap_or("no function")),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// A row's call in words, as the file has it: its function, then its `with`, such as
/// "lines.down_or_up, group F03", or "off".
pub fn row_words(given: &Value) -> String {
    let Some(function) = given.get("function").and_then(Value::as_str) else { return given.as_str().unwrap_or("off").to_string() };
    let with: Vec<String> = given
        .get("with")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, value)| format!("{name} {}", value.as_str().map_or_else(|| value.to_string(), str::to_string)))
        .collect();
    if with.is_empty() { function.to_string() } else { format!("{function}, {}", with.join(", ")) }
}
