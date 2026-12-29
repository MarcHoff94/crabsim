//! What every value of a model file has to be (ADR 0044, spec issue 403): the type of each
//! built-in attribute in one place, [`Attribute::value_type`], with the ways it may be given; the
//! words of crabsim's own enums and the enums a model or library defines; and values with a unit
//! or a percent sign, read and written.
//!
//! A run knows none of this: types are looked at as a file is read or changed.

use crate::{Attribute, Model, OwnValue, Problem, BUILT_IN_MU_CLASS};
use crabsim::Type;
use serde_json::Value;

// ---------- Numbers with a unit ----------

/// The units a length, a speed and an angle may be given in, each as what a value in it is
/// multiplied and then divided by to be in the first one, the base unit a file saves.
const LENGTH_UNITS: [(&str, f64, f64); 4] = [("m", 1.0, 1.0), ("cm", 1.0, 100.0), ("mm", 1.0, 1000.0), ("km", 1000.0, 1.0)];
const SPEED_UNITS: [(&str, f64, f64); 5] = [("m/s", 1.0, 1.0), ("cm/s", 1.0, 100.0), ("mm/s", 1.0, 1000.0), ("m/min", 1.0, 60.0), ("km/h", 1000.0, 3600.0)];
const ANGLE_UNITS: [(&str, f64, f64); 2] = [("°", 1.0, 1.0), ("deg", 1.0, 1.0)];

fn units(kind: &Type) -> &'static [(&'static str, f64, f64)] {
    match kind {
        Type::Length => &LENGTH_UNITS,
        Type::Speed => &SPEED_UNITS,
        Type::Angle => &ANGLE_UNITS,
        _ => &[],
    }
}

/// The units a type's values may be given in, as a message lists them: `m, cm, mm or km`.
pub(crate) fn unit_names(kind: &Type) -> String {
    listed(&units(kind).iter().map(|(name, ..)| *name).collect::<Vec<_>>())
}

/// A decimal number and what follows it, trimmed: `600 mm` as `600` and `mm`. No exponent.
fn split_number(text: &str) -> (&str, &str) {
    let text = text.trim();
    let end = text.char_indices().find(|&(at, c)| !(c.is_ascii_digit() || c == '.' || (at == 0 && matches!(c, '-' | '+')))).map_or(text.len(), |(at, _)| at);
    (&text[..end], text[end..].trim())
}

/// The number a file, an operation or a person gives for a `Length`, `Speed`, `Angle`, `Share` or
/// `Float`, in metres, metres a second, degrees, or 1 for a whole. A bare number is in that base
/// unit; text has a unit of the type, `"600 mm"`, or none, and a share its percent sign, `"97%"`.
/// `None` for a value of another type, such as `"0.5 m/s"` for a length.
pub fn read_number(kind: &Type, value: &Value) -> Option<f64> {
    match value.as_str() {
        Some(text) => number_in(kind, text),
        None => value.as_f64(),
    }
}

/// The same of a text.
pub(crate) fn number_in(kind: &Type, text: &str) -> Option<f64> {
    let (number, unit) = split_number(text);
    match kind {
        // Read as one decimal number, so `97.3%` is exactly the 0.973 it is written from.
        Type::Share if unit == "%" => number.parse::<f64>().is_ok().then(|| format!("{number}e-2").parse().ok()).flatten(),
        Type::Length | Type::Speed | Type::Angle => {
            let (_, times, over) = units(kind).iter().find(|(name, ..)| unit.is_empty() || *name == unit)?;
            number.parse::<f64>().ok().map(|number| number * times / over)
        }
        _ => None,
    }
    .filter(|number| number.is_finite())
}

/// A share as a file writes it, `97%` for 0.97, which [`read_number`] reads back exactly.
pub fn share_written(share: f64) -> String {
    let shortest = share.abs().to_string();
    let (whole, part) = shortest.split_once('.').unwrap_or((&shortest, ""));
    // The point two digits on.
    let digits = format!("{whole}{part:0<2}");
    let (whole, part) = digits.split_at(whole.len() + 2);
    let whole = Some(whole.trim_start_matches('0')).filter(|whole| !whole.is_empty()).unwrap_or("0");
    let sign = if share < 0.0 { "-" } else { "" };
    if part.is_empty() { format!("{sign}{whole}%") } else { format!("{sign}{whole}.{part}%") }
}

// ---------- Enums ----------

/// An enum of the user's own (ADR 0044): one word from a fixed list, its name a type wherever a
/// type is named. Defined once, in a model's `enums` or a library's.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Enum {
    /// Letters, digits and `_`, starting with a letter; for a library's enum in a model, the
    /// library's name in the model in front, `conveyors/Colour`.
    pub name: String,
    /// Its words, in the order written, the first being what an own attribute of it has by default.
    pub words: Vec<String>,
    /// The library it comes from, by its name in the model, as [`crate::Class::library`].
    pub library: Option<String>,
}

impl Enum {
    pub fn new(name: impl Into<String>, words: &[&str]) -> Enum {
        Enum { name: name.into(), words: words.iter().map(|word| word.to_string()).collect(), library: None }
    }
}

/// crabsim's own enums, which a file can't define again.
pub const OWN_ENUMS: [&str; 14] = [
    crabsim::types::STATE,
    "StationStart",
    "AssemblyStart",
    "ExitStrategy",
    "CsvWrites",
    "PartsTime",
    "Direction",
    "Side",
    "TimeBasis",
    "TriggerPoint",
    "FailureShape",
    "WeighBy",
    "WeighOrder",
    "WeighRank",
];

/// The words of one of crabsim's own enums, as a file writes them.
pub fn own_enum_words(name: &str) -> Option<Vec<&'static str>> {
    use crate::{Direction, ExitStrategy, StartMode, State, TimeBasis};
    Some(match name {
        crabsim::types::STATE => State::ALL.map(State::name).to_vec(),
        "StationStart" => [StartMode::Individual, StartMode::Batch].map(crate::start_name).to_vec(),
        "AssemblyStart" => [crabsim::Start::AllParts, crabsim::Start::EachPart].map(crate::join_start_name).to_vec(),
        "ExitStrategy" => [ExitStrategy::FirstInFirstOut, ExitStrategy::LastInFirstOut].map(crate::exit_strategy_name).to_vec(),
        "CsvWrites" => crate::CSV_WRITES.map(crate::csv_writes_name).to_vec(),
        "PartsTime" => [crabsim::PartsTime::Station, crabsim::PartsTime::Sum].map(crate::parts_time_name).to_vec(),
        "Direction" => [Direction::Forward, Direction::Backward].map(Direction::name).to_vec(),
        "Side" => crabsim::Side::ALL.map(crabsim::Side::name).to_vec(),
        "TimeBasis" => [TimeBasis::Simulation, TimeBasis::Working, TimeBasis::Processing].map(crate::time_basis_name).to_vec(),
        "TriggerPoint" => crabsim::TriggerPoint::ALL.map(crate::trigger_point_name).to_vec(),
        "FailureShape" => vec!["exponential", "constant"],
        "WeighBy" => crate::WEIGHABLE.map(Attribute::name).to_vec(),
        "WeighOrder" => vec!["smallest", "largest"],
        "WeighRank" => vec!["route", "successor"],
        _ => return None,
    })
}

/// What is wrong with the enums a model or library defines itself, each at `/enums/<name>`, but
/// for those in `broken`, whose words couldn't be read.
pub(crate) fn enum_problems(enums: &[Enum], broken: &std::collections::HashSet<String>) -> Vec<Problem> {
    let mut problems = Vec::new();
    let own: Vec<&Enum> = enums.iter().filter(|own| own.library.is_none()).collect();
    for (index, found) in own.iter().enumerate() {
        let pointer = format!("/enums/{}", crate::escape(&found.name));
        let mut problem = |at: String, message: String| problems.push(Problem { pointer: format!("{pointer}{at}"), name: None, message });
        let name = &found.name;
        if let Some(message) = enum_name_problem(name) {
            problem(String::new(), message);
        } else if let Some(other) = own[..index].iter().find(|other| other.name.eq_ignore_ascii_case(name)) {
            problem(String::new(), format!("`{}` is this name already but for its capitals: give the enum another name", other.name));
        }
        if broken.contains(name) {
            continue;
        }
        if found.words.is_empty() {
            problem(String::new(), "an enum has at least one word, such as [\"red\", \"blue\"]".into());
        }
        for (place, word) in found.words.iter().enumerate() {
            let twice = || found.words[..place].contains(word).then(|| format!("`{word}` is listed twice"));
            if let Some(message) = enum_word_problem(word).or_else(twice) {
                problem(format!("/{place}"), message);
            }
        }
    }
    problems
}

/// Why `name` can't be the name of a user's enum, whatever other enums there are.
pub fn enum_name_problem(name: &str) -> Option<String> {
    if !crate::rules::is_name(name) {
        Some(format!("`{name}` can't be an enum's name: use letters, digits and _, starting with a letter"))
    } else if Type::read(name, &|_| None).is_some() || OWN_ENUMS.iter().any(|own| own.eq_ignore_ascii_case(name)) {
        Some(format!("`{name}` is one of crabsim's own types: give the enum another name"))
    } else {
        None
    }
}

/// Why `word` can't be a word of an enum, whatever its other words.
pub fn enum_word_problem(word: &str) -> Option<String> {
    if word.is_empty() || word.trim() != word {
        Some("an enum's word can't be empty or start or end with spaces".to_string())
    } else if !fits_a_line(word) {
        Some(format!("`{word}` can't be an enum's word: a line such as `when mu.colour = {word} then …` wouldn't read back, so leave out commas and words such as `and` and `then`"))
    } else {
        None
    }
}

/// Whether a when/then line comparing an attribute with `word` reads back with that word.
fn fits_a_line(word: &str) -> bool {
    use crate::rules::{Cond, TimeLine};
    let line = format!("when mu.colour = {word} then 1s");
    !word.contains([',', '\n', '\r'])
        && TimeLine::parse(&line).is_ok_and(|line| matches!(&line.when[..], [group] if matches!(&group[..], [Cond::Attribute { value, .. }] if value == word)))
}

/// The type's name in messages with its article: `an Int`, `a Colour`.
pub fn with_article(kind: &Type) -> String {
    let name = kind.to_string();
    let article = if name.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" };
    format!("{article} {name}")
}

/// Words as a person reads a choice: `red, blue or green`.
fn listed(words: &[impl AsRef<str>]) -> String {
    match words {
        [] => String::new(),
        [only] => only.as_ref().to_string(),
        [first @ .., last] => format!("{} or {}", first.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(", "), last.as_ref()),
    }
}

impl Model {
    /// The enum of the user's own called `name`, the model's or, as `conveyors/Colour`, a used
    /// library's.
    pub fn enum_named(&self, name: &str) -> Option<&Enum> {
        self.enums.iter().find(|found| found.name == name)
    }

    /// The words of the enum called `name`, one of crabsim's own or the user's.
    pub fn enum_words(&self, name: &str) -> Option<Vec<String>> {
        match own_enum_words(name) {
            Some(words) => Some(words.into_iter().map(str::to_string).collect()),
            None => self.enum_named(name).map(|found| found.words.clone()),
        }
    }

    /// The value an attribute of the user's own starts with unless an instance, a Source or code gives
    /// another: its `default`, or its type's: 0, false, 0 s, no text, no object or an enum's first
    /// word.
    pub fn default_of(&self, attribute: &crate::OwnAttribute) -> OwnValue {
        let given = attribute.default.as_ref().and_then(|value| crate::coerce(value, &attribute.kind));
        given.unwrap_or_else(|| match &attribute.kind {
            Type::Enum(name) => OwnValue::Text(self.enum_named(name).and_then(|found| found.words.first().cloned()).unwrap_or_default()),
            kind => OwnValue::default_of(kind),
        })
    }

    /// Why `value` isn't a value of type `kind`, `None` when it is: `"green" is not a Colour
    /// (red or blue)`. An enum the model doesn't have, which is a problem of its own, takes any word.
    pub fn own_value_problem(&self, value: &OwnValue, kind: &Type) -> Option<String> {
        if let (Type::List(of), OwnValue::List(values)) = (kind, value) {
            let wrong = |(place, value): (usize, &Option<OwnValue>)| Some(format!("value {} of the list: {}", place + 1, self.own_value_problem(value.as_ref()?, of)?));
            return values.iter().enumerate().find_map(wrong);
        }
        // A table's cells are held against its columns (`Model::rows_problems`).
        if value.fits(kind) && *kind == Type::Table {
            return None;
        }
        let written = crate::write::own_value(value);
        if let Type::Enum(name) = kind {
            let words = &self.enum_named(name)?.words;
            return match value {
                OwnValue::Text(word) if words.is_empty() || words.contains(word) => None,
                OwnValue::Text(word) => Some(format!("{written} is not {} ({}){}", with_article(kind), listed(words), crate::suggest::did_you_mean(word, words.iter().map(String::as_str)))),
                _ => Some(format!("{written} is not {} ({})", with_article(kind), listed(words))),
            };
        }
        crate::coerce(value, kind).is_none().then(|| not_a(kind, &written))
    }

    /// What to say of a value that isn't one of type `kind`, with an enum's words.
    pub(crate) fn own_not_a(&self, kind: &Type, value: &Value) -> String {
        match kind {
            Type::Enum(name) => match self.enum_named(name) {
                Some(found) => format!("{value} is not {} ({})", with_article(kind), listed(&found.words)),
                None => not_a(kind, value),
            },
            _ => not_a(kind, value),
        }
    }

    /// Everything of the wrong type in `value`, given for `attribute` of a class or instance of
    /// the built-in class `built_in`, each below the value. Empty for a value of the right type,
    /// also one that doesn't fit yet: an object that isn't there, a number out of range (ADR 0041).
    /// Values the model declares the type of, an own attribute's, are held against that; the
    /// parameters of code are checked with the code (`Model::code_problems`).
    pub fn wrong_types(&self, attribute: Attribute, built_in: &str, value: &Value) -> Vec<WrongType> {
        let mut wrong = attribute.value_type(built_in).written.wrong(value);
        let table = self.attribute_table();
        let mut own = |pointer: String, kind: Option<&Type>, value: &Value| {
            let message = match (kind, own_value(value)) {
                (None, _) => None,
                (Some(kind), Some(given)) => self.own_value_problem(&given, kind),
                (Some(kind), None) => Some(self.own_not_a(kind, value)),
            };
            wrong.extend(message.map(|message| WrongType { pointer, message }));
        };
        match attribute {
            Attribute::MuValues => {
                for (name, value) in value.as_object().into_iter().flatten().filter(|(name, value)| !crate::form::MU_VALUES.contains(&name.as_str()) && value.get("from").is_none()) {
                    own(format!("/{}", crate::escape(name)), table.kind(name), value);
                }
            }
            Attribute::OwnAttributes => {
                for (name, declared) in value.as_object().into_iter().flatten() {
                    let kind = declared.get("type").and_then(Value::as_str).and_then(|name| self.own_attribute_type(name).ok());
                    if let Some(default) = declared.get("default") {
                        // Rows are held against the columns declared beside them as the file is read.
                        if kind == Some(Type::Table) && default.is_array() {
                            continue;
                        }
                        own(format!("/{}/default", crate::escape(name)), kind.as_ref(), default);
                    }
                }
            }
            Attribute::Unload => {
                for (place, line) in value.as_array().into_iter().flatten().enumerate() {
                    let condition = line.get("where");
                    let kind = condition.and_then(|condition| condition.get("attribute")).and_then(Value::as_str).and_then(|name| table.kind(name));
                    if let Some(equals) = condition.and_then(|condition| condition.get("equals")) {
                        own(format!("/{place}/where/equals"), kind, equals);
                    }
                }
            }
            _ => {}
        }
        wrong
    }

    /// What is wrong with the type of `value`, given for the attribute of the user's own `name`, as
    /// [`Model::wrong_types`] says it for a built-in one: nothing for one no class declares, which is
    /// a problem of its own, or an object that isn't there yet. Each with the pointer below it, which
    /// is a cell's of a table's or list's.
    pub fn wrong_own_value(&self, name: &str, value: &Value) -> Vec<(String, String)> {
        let table = self.attribute_table();
        let Some(kind) = table.kind(name) else { return Vec::new() };
        if let (Type::Table | Type::List(_), Some(given)) = (kind, own_value(value)) {
            return self.wrong_rows_of(name, &given);
        }
        let wrong = match own_value(value) {
            Some(given) => self.own_value_problem(&given, kind),
            None => Some(self.own_not_a(kind, value)),
        };
        wrong.map(|message| (String::new(), message)).into_iter().collect()
    }

    /// The type an own attribute's `type` names, or why it can't have it.
    pub fn own_attribute_type(&self, name: &str) -> Result<Type, String> {
        let enums: Vec<&str> = self.enums.iter().map(|found| found.name.as_str()).collect();
        let kind = own_attribute_type(name, &enums)?;
        self.unknown_type(&kind).map_or(Ok(kind), Err)
    }

    /// Why an own attribute or a table's column can't be of this type, when it is an enum or names a
    /// class the model doesn't have.
    pub(crate) fn unknown_type(&self, kind: &Type) -> Option<String> {
        if let Type::List(of) = kind {
            return self.unknown_type(of);
        }
        if let Type::Class(Some(class)) = kind {
            let known = || crate::BUILT_IN_CLASSES.into_iter().chain(self.classes.iter().map(|class| class.name.as_str()));
            return (!known().any(|known| known == class)).then(|| format!("there is no class `{class}`{}", crate::suggest::did_you_mean(class, known())));
        }
        if let Type::Object(Some(class)) = kind {
            let known = || crate::BUILT_IN_OBJECT_CLASSES.into_iter().chain(crate::BUILT_IN_TABLE_CLASSES).chain(self.classes.iter().map(|class| class.name.as_str()).filter(|class| !self.is_mu_class(class)));
            return if self.is_mu_class(class) {
                Some(format!("`{class}` is an MU class, not a class of objects"))
            } else {
                (!known().any(|known| known == class)).then(|| format!("there is no class `{class}`{}", crate::suggest::did_you_mean(class, known())))
            };
        }
        let Type::Enum(name) = kind else { return None };
        if self.enum_named(name).is_some() {
            return None;
        }
        let known: Vec<&str> = OWN_ATTRIBUTE_TYPES.into_iter().chain(self.enums.iter().map(|found| found.name.as_str())).collect();
        let guess = crate::suggest::did_you_mean(name, known.iter().copied());
        if !guess.is_empty() {
            return Some(format!("there is no type `{name}`{guess}"));
        }
        Some(format!("there is no type `{name}`: an attribute of your own is an {}, or an enum defined in `enums`, such as \"enums\": {{\"Colour\": [\"red\", \"blue\"]}}", listed(&OWN_ATTRIBUTE_TYPES)))
    }

    /// Gives an enum another name in the model, and every own attribute and table's column of it.
    pub(crate) fn rename_enum(&mut self, from: &str, to: &str) {
        for found in self.enums.iter_mut().filter(|found| found.name == from) {
            found.name = to.to_string();
        }
        let mut rename = |kind: &mut Type| in_type(kind, &mut |kind| {
            if matches!(kind, Type::Enum(name) if name == from) {
                *kind = Type::Enum(to.to_string());
            }
        });
        for attributes in self.classes.iter_mut().map(|class| &mut class.attributes).chain(self.instances.iter_mut().map(|instance| &mut instance.attributes)) {
            attributes.each_type(&mut rename);
        }
    }
}

/// The types an attribute of the user's own can have besides the user's enums, and `Object<...>` of
/// one class: every type that is a single value, but for a function or a class.
pub const OWN_ATTRIBUTE_TYPES: [&str; 10] = ["Int", "Float", "Bool", "Time", "Length", "Speed", "Share", "Angle", "String", "Object"];

/// The types that hold more than one value, which an attribute of the user's own on objects and a
/// table's column can have too: a list's values are of one of [`OWN_ATTRIBUTE_TYPES`], an enum or
/// `Class`, `List<Time>`.
pub const COLLECTION_TYPES: [&str; 2] = ["Table", "List"];

/// Gives `change` the type itself, or of a list that of its values.
pub(crate) fn in_type(kind: &mut Type, change: &mut dyn FnMut(&mut Type)) {
    match kind {
        Type::List(of) => in_type(of, change),
        kind => change(kind),
    }
}

/// The type a table's column names, or a `List`'s values: what an attribute of the user's own may
/// have, and a class.
pub(crate) fn cell_type(name: &str, enums: &[&str]) -> Result<Type, String> {
    match read_type(name, enums) {
        Some(kind @ Type::Class(_)) => Ok(kind),
        _ => own_attribute_type(name, enums),
    }
}

/// The type an own attribute's `type` names, in any case, a name that is no type taken as an enum
/// of that name, or as the one of `enums` it is in another case: whether the model has it is
/// checked once its libraries are linked.
pub(crate) fn own_attribute_type(name: &str, enums: &[&str]) -> Result<Type, String> {
    let one = |kind: &Type| match kind {
        Type::Int | Type::Float | Type::Bool | Type::Time | Type::Length | Type::Speed | Type::Share | Type::Angle | Type::String | Type::Object(_) => true,
        Type::Enum(own) => own_enum_words(own).is_none(),
        _ => false,
    };
    match read_type(name, enums) {
        Some(Type::Table) => Ok(Type::Table),
        Some(Type::List(of)) if one(&of) || matches!(*of, Type::Class(_)) => Ok(Type::List(of)),
        Some(Type::List(of)) => Err(format!("a list can't hold {}: its values are each {} or of an enum of your own", with_article(&of), listed(&OWN_ATTRIBUTE_TYPES))),
        Some(kind) if one(&kind) => Ok(kind),
        Some(kind) => Err(format!("an attribute of your own can't be {} yet: use {} or an enum of your own", with_article(&kind), listed(&OWN_ATTRIBUTE_TYPES))),
        None if name.trim().eq_ignore_ascii_case("list") => Err("a List says what its values are, such as `List<Time>`".into()),
        None => Err(format!("`{name}` is not a type: use {} or the name of an enum in `enums`", listed(&OWN_ATTRIBUTE_TYPES))),
    }
}

/// A type as a file names it, `Type::read`, an enum's name in the case `enums` has it.
fn read_type(name: &str, enums: &[&str]) -> Option<Type> {
    let known = |name: &str| enums.iter().find(|known| **known == name).or_else(|| enums.iter().find(|known| known.eq_ignore_ascii_case(name))).map(|known| known.to_string());
    // An enum's name, with its library's in front when it is one's.
    let is_enum = |name: &str| crate::rules::is_name(name.rsplit(crate::PATH_SEPARATOR).next().unwrap_or(name));
    Type::read(name, &|name| known(name).or_else(|| is_enum(name).then(|| name.to_string())))
}

/// A value of a file as one an own attribute may have, whatever its type: a number, true or false,
/// text, or a list of them, null for none, as a table's rows and cells are. None for a group of
/// fields.
pub(crate) fn own_value(value: &Value) -> Option<OwnValue> {
    match value {
        Value::Number(number) => number.as_f64().map(OwnValue::Number),
        Value::Bool(answer) => Some(OwnValue::Bool(*answer)),
        Value::String(text) => Some(OwnValue::Text(text.clone())),
        Value::Array(values) => values.iter().map(|value| if value.is_null() { Some(None) } else { own_value(value).map(Some) }).collect::<Option<_>>().map(OwnValue::List),
        _ => None,
    }
}

// ---------- The type of every attribute ----------

/// What a value of a file has to be, where that is more than one [`Type`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueType {
    /// One value of this type.
    Single(Type),
    /// This word, which an attribute allows beside its type, such as `unlimited`.
    Word(&'static str),
    /// A value of any of these.
    OneOf(Vec<ValueType>),
    /// A group of named fields, each of its own type. Which of them it needs is the reader's to
    /// say. The second is what a field of a name of the model's own holds, where it may have some.
    Fields(Vec<(&'static str, ValueType)>, Option<Box<ValueType>>),
    /// Values of one kind, in order.
    List(Box<ValueType>),
    /// A value whose type is declared elsewhere, by what this names, such as an MU class.
    Declared(&'static str),
}

/// A way to give an attribute its value besides a fixed one (ADR 0044): the type says what comes
/// out whichever way it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// When/then lines, read for each MU.
    Lines,
    /// A table's cell, read for each MU.
    Table,
    /// A function of a code module, called for each MU.
    Function,
    /// One of crabsim's own strategies, such as round robin.
    Strategy,
}

/// The type of a built-in attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeType {
    /// What comes out, whichever way it is given: its type as people and agents read it.
    pub gives: ValueType,
    /// The ways it may be given besides a fixed value of that type. A distribution has no fixed
    /// value.
    pub ways: &'static [Way],
    /// All a file may write for it, every way included.
    pub written: ValueType,
}

/// A value of the wrong type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrongType {
    /// Where it is below the value checked, as a JSON Pointer, empty for the value itself.
    pub pointer: String,
    pub message: String,
}

fn one(kind: Type) -> ValueType {
    ValueType::Single(kind)
}

fn own(name: &str) -> ValueType {
    ValueType::Single(Type::Enum(name.to_string()))
}

fn list(of: ValueType) -> ValueType {
    ValueType::List(Box::new(of))
}

fn fields<const N: usize>(fields: [(&'static str, ValueType); N]) -> ValueType {
    ValueType::Fields(fields.into(), None)
}

fn mu_class() -> ValueType {
    one(Type::Class(Some(BUILT_IN_MU_CLASS.to_string())))
}

fn call() -> ValueType {
    fields([("function", one(Type::Function)), ("with", ValueType::Declared("the function's parameters"))])
}

fn columns() -> ValueType {
    list(fields([
        ("name", one(Type::String)),
        ("object", one(Type::Object(None))),
        ("class", one(Type::Class(None))),
        ("type", one(Type::String)),
        ("columns", ValueType::Declared("a column of type Table")),
        ("row_index", one(Type::String)),
    ]))
}

fn work_plan() -> ValueType {
    // An object, or a class standing for any of its objects.
    list(fields([("at", one(Type::Object(None))), ("process_time", one(Type::Time))]))
}

fn failures() -> ValueType {
    let time = || one(Type::Time);
    let distribution = || {
        fields([
            ("constant", time()),
            ("uniform", fields([("min", time()), ("max", time())])),
            ("normal", fields([("mean", time()), ("std", time())])),
            ("erlang", fields([("mean", time()), ("k", one(Type::Int))])),
            ("exponential", fields([("mean", time())])),
        ])
    };
    fields([
        ("name", one(Type::String)),
        ("stream", one(Type::Int)),
        ("time_basis", own("TimeBasis")),
        ("availability", one(Type::Share)),
        ("repair_time", distribution()),
        ("time_between_failures", ValueType::OneOf(vec![own("FailureShape"), distribution()])),
    ])
}

fn path() -> ValueType {
    let length = || one(Type::Length);
    list(fields([
        ("straight", ValueType::OneOf(vec![length(), fields([("length", length()), ("rise", length())])])),
        ("arc", fields([("radius", length()), ("angle", one(Type::Angle)), ("rise", length())])),
        ("transition", fields([("length", length()), ("to_radius", ValueType::OneOf(vec![length(), ValueType::Word("straight")])), ("rise", length())])),
        ("helix", fields([("radius", length()), ("turns", one(Type::Float)), ("rise", length())])),
    ]))
}

/// A distribution as a file writes it: a built-in strategy, and by code or by lines with one as
/// their default.
fn distribution() -> ValueType {
    let round_robin = || ValueType::Word("round_robin");
    let weighted = || fields([("by", own("WeighBy")), ("order", own("WeighOrder")), ("rank", own("WeighRank")), ("drains", list(one(Type::Object(Some("Drain".into())))))]);
    let among = || ValueType::OneOf(vec![round_robin(), fields([("weighted", weighted())])]);
    let built_in = || ValueType::OneOf(vec![round_robin(), fields([("weighted", weighted()), ("by_destination", fields([("then", among())]))])]);
    ValueType::OneOf(vec![
        round_robin(),
        fields([
            ("weighted", weighted()),
            ("by_destination", fields([("then", among())])),
            ("rules", list(one(Type::String))),
            ("code", call()),
            ("default", built_in()),
            ("asked_on_entry", own("TriggerPoint")),
        ]),
    ])
}

impl Attribute {
    /// Its type, on a class or instance of the built-in class `built_in`, and the ways it may be
    /// given.
    pub fn value_type(self, built_in: &str) -> AttributeType {
        use Attribute::*;
        let time = || one(Type::Time);
        let length = || one(Type::Length);
        let written = match self {
            Interval | ProcessTime | LoadTime | UnloadTime | IndexTime | DwellingTime | SwitchTime | ReleaseTime | TurnTime => time(),
            StartingMus | Limit | LoadPlace | UnloadPlace | HistogramBarWidth => one(Type::Int),
            Capacity if built_in == BUILT_IN_MU_CLASS => fields([("x", one(Type::Int)), ("y", one(Type::Int)), ("z", one(Type::Int))]),
            Capacity if built_in == "Buffer" => self::ValueType::OneOf(vec![one(Type::Int), self::ValueType::Word("unlimited")]),
            Capacity => one(Type::Int),
            Start if built_in == "AssemblyStation" => own("AssemblyStart"),
            Start => own("StationStart"),
            PartsTime => own("PartsTime"),
            ExitStrategy => own("ExitStrategy"),
            Direction => own("Direction"),
            StopFreezesDwelling | Accumulating | RepeatOrders => one(Type::Bool),
            Orders => one(Type::Object(Some(crate::ORDER_LIST.to_string()))),
            Description => one(Type::String),
            Length | Width | Gap | MinRadius => length(),
            Speed => one(Type::Speed),
            BookingPoint => one(Type::Share),
            MaxIncline => one(Type::Angle),
            MuClass => mu_class(),
            Detour => one(Type::Object(None)),
            WorkPlan => work_plan(),
            Path => path(),
            Failures => list(failures()),
            OwnAttributes => self::ValueType::Fields(Vec::new(), Some(Box::new(fields([
                ("type", one(Type::String)),
                ("columns", columns()),
                ("row_index", one(Type::String)),
                ("csv_writes", own("CsvWrites")),
                ("reset_to_default", one(Type::Bool)),
                ("row_limit", one(Type::Int)),
                ("default", self::ValueType::Declared("its type")),
            ])))),
            Main => fields([("entrance", one(Type::Int)), ("class", mu_class())]),
            Parts => list(fields([
                ("entrance", one(Type::Int)),
                ("class", mu_class()),
                // A number, or `mu.<attribute>`.
                ("count", self::ValueType::OneOf(vec![one(Type::Int), one(Type::String)])),
                ("process_time", time()),
                ("match", one(Type::String)),
            ])),
            Unload => list(fields([
                ("class", mu_class()),
                ("where", fields([("attribute", one(Type::String)), ("equals", self::ValueType::Declared("the attribute"))])),
                // 1, `up to 3` or `all`.
                ("count", self::ValueType::OneOf(vec![one(Type::Int), one(Type::String)])),
                ("exit", one(Type::Int)),
            ])),
            Places => list(fields([("process_time", time())])),
            Dimensions => fields([("length", length()), ("width", length()), ("height", length()), ("rotation_degrees", one(Type::Angle))]),
            StateNotes => self::ValueType::Fields(crate::State::ALL.iter().map(|state| (state.name(), one(Type::String))).collect(), None),
            MuValues => self::ValueType::Fields(
                vec![("length", length()), ("width", length()), ("booking_point", one(Type::Share)), ("work_plan", work_plan())],
                Some(Box::new(self::ValueType::Declared("the MU class"))),
            ),
            Turns => list(own("Side")),
            Exits => self::ValueType::Fields(crabsim::Side::ALL.iter().map(|side| (side.name(), list(one(Type::Object(None))))).collect(), None),
            OnEntry | OnExit => fields([("code", call()), ("at", list(own("TriggerPoint")))]),
            OnChange => self::ValueType::Fields(Vec::new(), Some(Box::new(self::ValueType::OneOf(vec![call(), self::ValueType::Word("off")])))),
            Distribution => distribution(),
            Columns => columns(),
            ValueType | RowIndex | CsvFile => one(Type::String),
            Rows => list(self::ValueType::Declared("its column")),
            CsvWrites => own("CsvWrites"),
            ResetToDefault => one(Type::Bool),
            RowLimit => one(Type::Int),
        };
        match self {
            ProcessTime => {
                // By lines, from a table or by code, each with the Station's own time.
                let by_mu = fields([("rules", list(one(Type::String))), ("table", one(Type::String)), ("code", call()), ("default", time())]);
                AttributeType { gives: time(), ways: &[Way::Lines, Way::Table, Way::Function], written: self::ValueType::OneOf(vec![time(), by_mu]) }
            }
            Distribution => AttributeType { gives: one(Type::Object(None)), ways: &[Way::Strategy, Way::Lines, Way::Function], written },
            // One profile alone is read as a list of one.
            Failures => AttributeType { gives: written.clone(), ways: &[], written: self::ValueType::OneOf(vec![written, failures()]) },
            OnEntry | OnExit | OnChange => AttributeType { gives: one(Type::Function), ways: &[], written },
            _ => AttributeType { gives: written.clone(), ways: &[], written },
        }
    }
}

impl ValueType {
    /// The one type it is, a word it allows beside it aside: `Int` for a Buffer's capacity.
    pub fn single(&self) -> Option<&Type> {
        match self {
            ValueType::Single(kind) => Some(kind),
            ValueType::OneOf(ways) => match ways.iter().filter(|way| !matches!(way, ValueType::Word(_))).collect::<Vec<_>>()[..] {
                [ValueType::Single(kind)] => Some(kind),
                _ => None,
            },
            _ => None,
        }
    }

    /// The words it allows beside its type, such as `unlimited`.
    pub fn words(&self) -> Vec<&'static str> {
        match self {
            ValueType::Word(word) => vec![word],
            ValueType::OneOf(ways) => ways.iter().flat_map(ValueType::words).collect(),
            _ => Vec::new(),
        }
    }

    /// What a value of it looks like in a file, in a few words: a group by its fields' names.
    fn shape(&self) -> String {
        match self {
            ValueType::Word(word) => format!("\"{word}\""),
            ValueType::List(_) => "a list, [...]".to_string(),
            ValueType::Fields(known, _) => format!("{{{}}}", known.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")),
            kind => kind.to_string(),
        }
    }

    /// Everything in `value` that is of another type, each below it. A field it doesn't know and
    /// one missing are the reader's to report, not wrong types.
    pub fn wrong(&self, value: &Value) -> Vec<WrongType> {
        let refused = |message: String| vec![WrongType { pointer: String::new(), message }];
        let below = |at: String, wrong: Vec<WrongType>| wrong.into_iter().map(move |wrong| WrongType { pointer: format!("/{at}{}", wrong.pointer), ..wrong });
        match self {
            ValueType::Declared(_) => Vec::new(),
            ValueType::Single(kind) if is_a(kind, value) => Vec::new(),
            ValueType::Single(kind) => refused(not_a(kind, value)),
            ValueType::Word(word) if value.as_str() == Some(word) => Vec::new(),
            ValueType::Word(word) => refused(format!("{value} should be \"{word}\"")),
            ValueType::List(of) => match value.as_array() {
                Some(items) => items.iter().enumerate().flat_map(|(place, item)| below(place.to_string(), of.wrong(item))).collect(),
                None => refused(format!("{value} should be a list, [...]")),
            },
            ValueType::Fields(known, others) => match value.as_object() {
                Some(given) => given
                    .iter()
                    .filter_map(|(name, value)| Some((name, value, known.iter().find(|(known, _)| known == name).map(|(_, of)| of).or(others.as_deref())?)))
                    .flat_map(|(name, value, of)| below(crate::escape(name), of.wrong(value)))
                    .collect(),
                None => refused(format!("{value} should be an object, {{...}}")),
            },
            ValueType::OneOf(ways) => {
                let mut found = Vec::new();
                for way in ways {
                    let wrong = way.wrong(value);
                    if wrong.is_empty() {
                        return wrong;
                    }
                    found.push(wrong);
                }
                // Wrong inside a list or an object, said there; else none of its ways.
                let inside = found.iter().position(|wrong| wrong.iter().all(|wrong| !wrong.pointer.is_empty()));
                match inside {
                    Some(at) => found.swap_remove(at),
                    None => {
                        let (single, others): (Vec<_>, Vec<_>) = ways.iter().partition(|way| matches!(way, ValueType::Single(_)));
                        let others = listed(&others.into_iter().map(ValueType::shape).collect::<Vec<_>>());
                        match single[..] {
                            // How its one type is written, then what else it takes.
                            [ValueType::Single(kind)] if !others.is_empty() => refused(format!("{}, or {others}", not_a(kind, value))),
                            _ => refused(format!("{value} should be {}", listed(&ways.iter().map(ValueType::shape).collect::<Vec<_>>()))),
                        }
                    }
                }
            }
        }
    }
}

/// As people and agents read it: `Time`, `Int or unlimited`, `List<{at: Object, process_time:
/// Time}>`.
impl std::fmt::Display for ValueType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValueType::Single(kind) => write!(f, "{kind}"),
            ValueType::Word(word) => write!(f, "{word}"),
            ValueType::OneOf(ways) => write!(f, "{}", ways.iter().map(ValueType::to_string).collect::<Vec<_>>().join(" or ")),
            ValueType::List(of) => write!(f, "List<{of}>"),
            ValueType::Fields(known, others) => {
                let mut said: Vec<String> = known.iter().map(|(name, of)| format!("{name}: {of}")).collect();
                said.extend(others.iter().map(|of| format!("<name>: {of}")));
                write!(f, "{{{}}}", said.join(", "))
            }
            ValueType::Declared(by) => write!(f, "as {by} declares"),
        }
    }
}

/// Whether a file's `value` is of type `kind`, whether or not it fits: an object may be missing
/// and a number out of range. An enum here is one of crabsim's own.
fn is_a(kind: &Type, value: &Value) -> bool {
    match kind {
        Type::Int => value.is_i64() || value.is_u64(),
        Type::Float => value.is_number(),
        Type::Bool => value.is_boolean(),
        Type::String | Type::Object(_) | Type::Class(_) => value.is_string(),
        Type::Function => value.as_str().is_some_and(crate::is_function_name),
        Type::Enum(name) => value.as_str().is_some_and(|word| own_enum_words(name).is_none_or(|words| words.contains(&word))),
        Type::Time => value.as_str().and_then(crabsim::time::parse_time).is_some(),
        Type::Length | Type::Speed | Type::Angle | Type::Share => read_number(kind, value).is_some(),
        Type::List(of) => value.as_array().is_some_and(|items| items.iter().all(|item| is_a(of, item))),
        Type::Table => value.as_array().is_some_and(|rows| rows.iter().all(Value::is_array)),
    }
}

/// What to say of a value that isn't of type `kind`, with how one is written.
pub fn not_a(kind: &Type, value: &Value) -> String {
    let write = match kind {
        Type::Int => "write a whole number, such as 4".to_string(),
        Type::Float => "write a number, such as 1.5".to_string(),
        Type::Bool => "write true or false".to_string(),
        Type::String => "write text".to_string(),
        Type::Enum(name) => match own_enum_words(name) {
            Some(words) => format!("write {}", listed(&words.iter().map(|word| format!("\"{word}\"")).collect::<Vec<_>>())),
            None => "write one of its words".to_string(),
        },
        Type::Time => "write it as text, such as \"300s\", \"5min\", \"2h\", \"1:30\", \"8:00:00\" or \"2d 06:00:00\"".to_string(),
        Type::Length | Type::Speed | Type::Angle => {
            let example = match kind {
                Type::Length => "0.6, in metres, or \"600 mm\"",
                Type::Speed => "0.5, in metres a second, or \"30 m/min\"",
                _ => "90, in degrees, or \"90°\"",
            };
            format!("write a number, such as {example}, its unit {}", unit_names(kind))
        }
        Type::Share => "write a percentage, such as \"97%\"".to_string(),
        Type::Object(_) => "write an object's name as text".to_string(),
        Type::Class(_) => "write a class's name as text".to_string(),
        Type::Function => "write a function as \"<module>.<function>\", such as \"routing.every_nth\"".to_string(),
        Type::List(_) => "write a list, [...]".to_string(),
        Type::Table => "write its rows, each a list of its cells, such as [[\"Frame\", \"45s\"]]".to_string(),
    };
    format!("{value} is not {}: {write}", with_article(kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_share_reads_back_exactly_as_it_was() {
        for (share, written) in [(0.97, "97%"), (0.5, "50%"), (1.0, "100%"), (0.0, "0%"), (0.005, "0.5%"), (0.973, "97.3%"), (0.1, "10%"), (12.5, "1250%"), (-0.25, "-25%"), (0.0001, "0.01%")] {
            assert_eq!(share_written(share), written);
            assert_eq!(read_number(&Type::Share, &json!(written)), Some(share), "{written}");
        }
        // Whatever numbers older files hold: every thousandth, thirds and the like.
        let odd = (1..1000).map(|n| f64::from(n) / 1000.0).chain((1..500).map(|n| 1.0 / f64::from(n))).chain((1..500).map(|n| f64::from(n).sqrt() / 23.0));
        for share in odd {
            assert_eq!(read_number(&Type::Share, &json!(share_written(share))).map(f64::to_bits), Some(share.to_bits()), "{share}");
        }
    }

    #[test]
    fn a_unit_is_read_and_checked() {
        let read = |kind: &Type, value: Value| read_number(kind, &value);
        for value in [json!(0.6), json!("0.6"), json!("0.6 m"), json!("600 mm"), json!("60cm"), json!(" 0.0006 km ")] {
            assert_eq!(read(&Type::Length, value.clone()), Some(0.6), "{value}");
        }
        assert_eq!(read(&Type::Speed, json!("30 m/min")), Some(0.5));
        assert_eq!(read(&Type::Speed, json!("1.8 km/h")), Some(0.5));
        assert_eq!(read(&Type::Angle, json!("-90°")), Some(-90.0));
        assert_eq!(read(&Type::Share, json!(0.97)), Some(0.97), "a number, as version 4 wrote it");
        for (kind, value) in [
            (Type::Length, json!("0.5 m/s")),
            (Type::Speed, json!("0.5 m")),
            (Type::Speed, json!("50%")),
            (Type::Angle, json!("1 m")),
            (Type::Length, json!("m")),
            (Type::Length, json!("1.2.3 m")),
            (Type::Length, json!("")),
            (Type::Length, json!("1e3 m")),
            (Type::Length, json!("infinity")),
            (Type::Share, json!("97")),
            (Type::Share, json!("%")),
            (Type::Length, json!(true)),
            (Type::Float, json!("1.5")),
        ] {
            assert_eq!(read(&kind, value.clone()), None, "{value} is no {kind}");
        }
    }

    #[test]
    fn every_own_enum_has_words_and_the_engine_knows_no_other() {
        for name in OWN_ENUMS {
            assert!(own_enum_words(name).is_some_and(|words| words.len() > 1), "{name}");
        }
        for built_in in crate::BUILT_IN_CLASSES {
            for attribute in Attribute::ALL {
                let said = attribute.value_type(built_in);
                assert!(!said.gives.to_string().is_empty() && !said.written.to_string().is_empty(), "{}", attribute.name());
            }
        }
    }

    #[test]
    fn a_type_is_said_as_people_read_it() {
        let said = |attribute: Attribute, built_in: &str| attribute.value_type(built_in).gives.to_string();
        assert_eq!(said(Attribute::Capacity, "Buffer"), "Int or unlimited");
        assert_eq!(said(Attribute::Capacity, "Station"), "Int");
        assert_eq!(said(Attribute::Capacity, "MU"), "{x: Int, y: Int, z: Int}");
        assert_eq!(said(Attribute::WorkPlan, "MU"), "List<{at: Object, process_time: Time}>");
        assert_eq!(said(Attribute::Start, "Station"), "StationStart");
        assert_eq!(said(Attribute::MuClass, "Source"), "Class<MU>");
        assert_eq!(said(Attribute::ProcessTime, "Station"), "Time", "whichever way it is given");
        assert_eq!(said(Attribute::Distribution, "Station"), "Object");
        assert_eq!(Attribute::Capacity.value_type("Buffer").gives.single(), Some(&Type::Int));
    }
}
