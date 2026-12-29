//! What type each attribute's value has (ADR 0044), as the window shows it beside its name, and
//! the fields that fit the types: what a field shows for a value of a model file, what it reads
//! back, its unit and the words it offers. The types themselves are the model file's
//! (`crabsim_model::types`). Plain Rust with no egui types, so it is tested without a window.

use crate::pick::{Entries, Entry};
use crabsim::time::parse_time;
use crabsim_model::types::{own_enum_words, read_number, share_written, with_article};
use crabsim_model::{own_name, Attribute, Type, ValueType, Way};
use serde_json::{json, Value};
use std::sync::Arc;

/// An attribute's type as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TypeLabel {
    /// Beside the attribute's name, such as `Time` or `List<Side>`. Empty for a group of fields,
    /// each of which has its own.
    pub name: String,
    /// For hovering: a group's fields, an enum's words, or the ways it may be given.
    pub about: String,
    /// The ways it may be given besides a value.
    pub ways: Vec<Way>,
}

/// The type of `attribute` on an object, class or MU class of `built_in`.
pub fn type_label(attribute: &str, built_in: &str) -> TypeLabel {
    let Some(kind) = Attribute::ALL.iter().find(|known| known.name() == attribute).map(|known| known.value_type(built_in)) else { return TypeLabel::default() };
    let name = match &kind.gives {
        gives if gives.single().is_some() => gives.to_string(),
        ValueType::List(of) if of.single().is_some() => kind.gives.to_string(),
        ValueType::List(_) => "List".to_string(),
        _ => String::new(),
    };
    let ways: Vec<&str> = kind
        .ways
        .iter()
        .map(|way| match way {
            Way::Lines => "when/then lines",
            Way::Table => "a table",
            Way::Function => "a function",
            Way::Strategy => "a strategy",
        })
        .collect();
    let about = match (kind.gives.single().and_then(enum_words), ways.is_empty()) {
        (Some(words), _) => format!("One of {}", words.join(", ")),
        (None, false) => format!("Its type is {}, given by {}", kind.gives, listed(&ways)),
        (None, true) => format!("Its type is {}", short(&kind.gives)),
    };
    TypeLabel { name, about, ways: kind.ways.to_vec() }
}

/// The type of an attribute of one's own (ADR 0044).
pub fn own_label(own: &crate::entry_rows::OwnField) -> TypeLabel {
    let words = match own.kind {
        Type::Enum(_) => format!(", one of {}", own.offers.iter().map(|word| word.value.as_str()).collect::<Vec<_>>().join(", ")),
        _ => String::new(),
    };
    TypeLabel { name: own.kind.to_string(), about: format!("Declared by the class {}{words}", own_name(&own.declared_by)), ways: Vec::new() }
}

fn listed(ways: &[&str]) -> String {
    match ways {
        [] => String::new(),
        [only] => format!("a value or by {only}"),
        [others @ .., last] => format!("{} or {last}", others.join(", ")),
    }
}

/// A type said whole where that is short, else a group of fields by their names, as
/// `get_attributes` does.
fn short(kind: &ValueType) -> String {
    const WHOLE: usize = 100;
    fn names(kind: &ValueType) -> String {
        match kind {
            ValueType::List(of) => format!("List<{}>", names(of)),
            ValueType::Fields(known, None) => format!("{{{}}}", known.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")),
            ValueType::Fields(known, Some(each)) if known.is_empty() => format!("{{<name>: {}}}", names(each)),
            kind => kind.to_string(),
        }
    }
    let whole = kind.to_string();
    if whole.len() <= WHOLE { whole } else { names(kind) }
}

/// The words of one of crabsim's own enums, for a type that is one.
fn enum_words(kind: &Type) -> Option<Vec<&'static str>> {
    match kind {
        Type::Enum(name) => own_enum_words(name),
        _ => None,
    }
}

/// What a word of one of crabsim's own enums means, in a few words beside it. Empty where the word
/// says it itself.
fn word_says(name: &str, word: &str) -> &'static str {
    match (name, word) {
        ("StationStart", "individual") => "each MU on entry",
        ("StationStart", "batch") => "all together, when full",
        ("AssemblyStart", "all_parts") => "once every part is there",
        ("AssemblyStart", "each_part") => "with the main MU, then each part's work as it is loaded",
        ("ExitStrategy", "first_in_first_out") => "the one that came first",
        ("ExitStrategy", "last_in_first_out") => "the one that came last",
        ("PartsTime", "station") => "its process time only",
        ("PartsTime", "sum") => "its process time and each part's",
        ("Direction", "forward") => "along its path",
        ("Direction", "backward") => "against its path",
        ("CsvWrites", "per_run") => "the file itself in a run here, one for each observation in an experiment or a check",
        ("CsvWrites", "always") => "the file itself, by an experiment's first observation too",
        ("CsvWrites", "never") => "no file, and the code goes on as if it had",
        ("TimeBasis", "simulation") => "all time",
        ("TimeBasis", "working") => "all time but paused",
        ("TimeBasis", "processing") => "only time busy",
        _ => "",
    }
}

/// The unit a field of this type shows after it, in which a bare number is read.
pub fn unit(kind: &Type) -> &'static str {
    match kind {
        Type::Length => "m",
        Type::Speed => "m/s",
        Type::Angle => "°",
        Type::Share => "%",
        _ => "",
    }
}

/// The unit of an attribute that is a number with one, whatever has it.
pub fn unit_of(attribute: &str) -> Option<&'static str> {
    let kind = Attribute::ALL.iter().find(|known| known.name() == attribute)?.value_type("").gives.single().cloned()?;
    Some(unit(&kind)).filter(|unit| !unit.is_empty())
}

/// How a value of this type is typed, for hovering over its field.
pub fn how_typed(kind: &Type) -> &'static str {
    match kind {
        Type::Int => "A whole number",
        Type::Float => "A number",
        Type::Time => "A time, such as 45s, 2min, 1:30 or 8h",
        Type::Length => "Metres, or with a unit, such as 600 mm",
        Type::Speed => "Metres a second, or with a unit, such as 30 m/min",
        Type::Angle => "Degrees",
        Type::Share => "A percentage, such as 97",
        _ => "",
    }
}

/// A number as a person types it, without a trailing `.0`.
pub fn number(x: f64) -> String {
    let rounded = (x * 1e6).round() / 1e6;
    format!("{rounded}")
}

/// What a field of type `kind` shows for a value of a model file.
pub fn shown(kind: &Type, value: &Value) -> String {
    match (kind, value) {
        (_, Value::Null) => String::new(),
        // As it is written, but for its sign: 99.9 % isn't quite 0.999 of 100.
        (Type::Share, value) => read_number(kind, value).map_or_else(|| text(value), |share| share_written(share).trim_end_matches('%').to_string()),
        (Type::Length | Type::Speed | Type::Angle | Type::Float, value) => read_number(kind, value).map_or_else(|| text(value), number),
        (_, value) => text(value),
    }
}

fn text(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_string)
}

/// The value a model file writes for what was typed into a field of type `kind`, or what is wrong
/// with it. Whether it fits, such as an object that isn't there, is the model file's check.
pub fn read(kind: &Type, typed: &str) -> Result<Value, String> {
    let typed = typed.trim();
    let not = |how: &str| format!("`{typed}` isn't {}: {how}", with_article(kind));
    let found = match kind {
        Type::Int => typed.parse::<i64>().ok().map(|n| json!(n)),
        Type::Float => typed.parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| json!(x)),
        Type::Bool => match typed {
            "true" | "yes" => Some(json!(true)),
            "false" | "no" => Some(json!(false)),
            _ => None,
        },
        Type::Time => parse_time(typed).map(|_| json!(typed)),
        Type::Length | Type::Speed | Type::Angle => read_number(kind, &json!(typed)).map(|x| json!(x)),
        Type::Share => read_number(kind, &json!(format!("{}%", typed.trim_end_matches('%').trim_end()))).map(|share| json!(share_written(share))),
        _ => Some(json!(typed)),
    };
    found.ok_or_else(|| match kind {
        Type::Int => format!("`{typed}` isn't a whole number"),
        Type::Float => format!("`{typed}` isn't a number"),
        Type::Bool => format!("`{typed}` isn't true or false"),
        Type::Time => format!("`{typed}` isn't a time: type one such as 45s, 2min, 0:45 or 1:30:00"),
        Type::Length => not("type metres, or a length with its unit, such as 600 mm"),
        Type::Speed => not("type metres a second, or a speed with its unit, such as 30 m/min"),
        Type::Angle => not("type degrees"),
        _ => not("type a percentage, such as 97"),
    })
}

/// One field of a form: its name in the model file, its type and what is typed into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Empty for an attribute that is one field, or one not used now.
    pub label: String,
    pub text: String,
    /// What it holds, which decides how it is drawn: a tick box, a menu, a list or a text field.
    pub kind: Type,
    /// What it offers: an enum's words, or the names it is one of.
    pub offers: Entries,
    /// What leaving it empty means, where it may be, such as "no limit".
    pub empty: Option<String>,
}

/// The most words a menu has before they are picked from a list that typing narrows down.
const MENU: usize = 12;

/// How a field is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawn {
    Tick,
    /// A menu of a few words.
    Menu,
    /// The list one picks from or types in.
    List,
    Text,
}

impl Part {
    /// A field of type `kind` showing `value`, one of crabsim's enums with its words.
    pub fn new(label: impl Into<String>, kind: Type, value: Option<&Value>) -> Part {
        let offers = match &kind {
            Type::Enum(name) => own_enum_words(name).unwrap_or_default().into_iter().map(|word| Entry::new(word, word_says(name, word))).collect(),
            _ => Vec::new(),
        };
        Part { label: label.into(), text: value.map_or(String::new(), |value| shown(&kind, value)), kind, offers: Arc::new(offers), empty: None }
    }

    /// The same field where it may be left empty, with what that means.
    pub fn or_empty(self, says: impl Into<String>) -> Part {
        Part { empty: Some(says.into()), ..self }
    }

    /// The same field, one of these names or words.
    pub fn offering(self, offers: &Entries) -> Part {
        Part { offers: offers.clone(), ..self }
    }

    /// Showing this where the model file gives nothing.
    pub fn or_shown(self, text: &str) -> Part {
        if self.text.is_empty() { Part { text: text.to_string(), ..self } } else { self }
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// How it is drawn. A Bool that may be left empty has three choices, so it is a menu.
    pub fn drawn(&self) -> Drawn {
        match &self.kind {
            Type::Bool if self.empty.is_none() => Drawn::Tick,
            // Many words are found faster by typing.
            Type::Enum(_) if self.offers.len() > MENU => Drawn::List,
            Type::Bool | Type::Enum(_) => Drawn::Menu,
            _ if !self.offers.is_empty() => Drawn::List,
            Type::Object(_) | Type::Class(_) | Type::Function => Drawn::List,
            _ => Drawn::Text,
        }
    }

    /// The value a model file writes for it, none for one left empty that may be, or what is
    /// wrong with it.
    pub fn read(&self) -> Result<Option<Value>, String> {
        if self.is_empty() {
            return match (&self.empty, self.label.as_str()) {
                (Some(_), _) => Ok(None),
                (None, "") => Err("give it a value".to_string()),
                (None, label) => Err(format!("give `{label}` a value")),
            };
        }
        read(&self.kind, &self.text).map(Some)
    }
}
