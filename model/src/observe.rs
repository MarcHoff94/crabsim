//! Observers in a model file (ADR 0038): `on_change` on an object or an MU class, the code it
//! calls and the entries of its `when`, each a value written bare or a condition written as rules
//! write them, read here, checked against what it observes and built as the engine's `Observer`.
//!
//! An object's values are `state`, `mus` and `process_time` (a Station's); an MU class's are its
//! attributes, by name. `state` is compared with `=` or `!=` and a state, or `in` and `not in` a
//! list of them, a stop by hand reading as failed; a number of MUs with a whole number; a process
//! time with a time and its unit; an attribute by its type, as `mu.<attribute>` in a rule.

use crate::expect::Comparison;
use crate::rules::{comparison, is_name, written};
use crate::{AttributeTable, State};
use crabsim::hooks::{Observation, Observed, Watching};

/// An object's values, as an observer names them.
pub const OBJECT_VALUES: [&str; 3] = ["state", "mus", "process_time"];

/// One entry of an observer's `when`, as written.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    /// A value written bare, which calls at every change of it.
    Every(String),
    /// `state = <state>`, `!=`, or `in` and `not in` a list of states.
    States { states: Vec<State>, comparison: Comparison },
    /// A value compared with another, as written, read by what it observes once checked.
    Compare { name: String, comparison: Comparison, value: String },
}

const FORM: &str = "an entry of `when` is a value, such as `state` or `mus`, or a condition on one, such as `state in failed, blocked`, `mus >= 3` or `process_time > 90s`";

impl Entry {
    /// Reads an entry, or says why it doesn't read.
    pub fn parse(text: &str) -> Result<Entry, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(format!("an entry is empty: {FORM}"));
        }
        if is_name(text) {
            return Ok(Entry::Every(text.to_string()));
        }
        if let Some(rest) = text.strip_prefix("state") {
            let rest = rest.trim_start();
            let (listed, rest) = if let Some(rest) = rest.strip_prefix("not in ") {
                (Some(Comparison::NotIn), rest)
            } else if let Some(rest) = rest.strip_prefix("in ") {
                (Some(Comparison::In), rest)
            } else {
                (None, rest)
            };
            let (comparison, names) = match listed {
                Some(comparison) => (comparison, rest),
                None => match comparison(rest) {
                    Some((found @ (Comparison::Equal | Comparison::NotEqual), names)) => (found, names),
                    _ => return Err("`state` is compared with =, !=, in or not in, such as `state = failed` or `state in failed, blocked`".into()),
                },
            };
            let names: Vec<&str> = names.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
            if names.is_empty() {
                return Err(format!("`state {}` names no state", comparison_text(comparison)));
            }
            if names.len() > 1 && matches!(comparison, Comparison::Equal | Comparison::NotEqual) {
                return Err(format!("`state {}` takes one state; a list goes with `in` or `not in`", comparison_text(comparison)));
            }
            let states = names
                .iter()
                .map(|name| State::from_name(name).ok_or_else(|| format!("`{name}` isn't a state{}", crate::suggest::did_you_mean(name, State::ALL.iter().map(|state| state.name())))))
                .collect::<Result<Vec<State>, String>>()?;
            return Ok(Entry::States { states, comparison });
        }
        let Some(at) = text.find(['<', '>', '=', '!']) else {
            return Err(format!("`{text}` doesn't read: {FORM}"));
        };
        let name = text[..at].trim();
        if !is_name(name) {
            return Err(format!("`{name}` isn't a value: {FORM}"));
        }
        let Some((comparison, value)) = comparison(&text[at..]) else {
            return Err(format!("a comparison comes after `{name}`: >=, <=, >, <, = or !="));
        };
        if value.is_empty() {
            return Err(format!("`{name} {}` compares with nothing", written(comparison)));
        }
        Ok(Entry::Compare { name: name.to_string(), comparison, value: value.to_string() })
    }

    /// The entry as a file writes it.
    pub fn text(&self) -> String {
        match self {
            Entry::Every(name) => name.clone(),
            Entry::States { states, comparison } => {
                format!("state {} {}", comparison_text(*comparison), states.iter().map(|state| state.name()).collect::<Vec<_>>().join(", "))
            }
            Entry::Compare { name, comparison, value } => format!("{name} {} {value}", written(*comparison)),
        }
    }

    /// The value it observes.
    pub fn value(&self) -> &str {
        match self {
            Entry::Every(name) | Entry::Compare { name, .. } => name,
            Entry::States { .. } => "state",
        }
    }
}

fn comparison_text(comparison: Comparison) -> &'static str {
    match comparison {
        Comparison::In => "in",
        Comparison::NotIn => "not in",
        other => written(other),
    }
}

/// What an observer observes: an object of a built-in class, or each MU of an MU class with its
/// attributes.
pub(crate) enum Observes<'a> {
    Object { built_in: &'a str },
    Mus { attributes: Vec<String> },
}

/// The entry as the engine watches it, or why it doesn't fit what it observes.
pub(crate) fn observation(entry: &Entry, observes: &Observes<'_>, table: &AttributeTable, text_problem: &dyn Fn(&str, &str) -> Option<String>) -> Result<Observation, String> {
    let value = entry.value();
    let observed = match observes {
        Observes::Object { built_in } => match value {
            "state" => Observed::State,
            "mus" => Observed::Mus,
            "process_time" if crate::Attribute::ProcessTime.applies_to(built_in) => Observed::ProcessTime,
            "process_time" => return Err(format!("{} {built_in} has no process time", crate::article(built_in))),
            _ => {
                let observed = if *built_in == crate::BUILT_IN_MU_CLASS { "an MU class" } else { "an object" };
                return Err(format!("`{value}` isn't a value of {observed}: it observes state, mus and process_time{}", crate::suggest::did_you_mean(value, OBJECT_VALUES.into_iter())));
            }
        },
        Observes::Mus { attributes } => {
            if !attributes.iter().any(|attribute| attribute == value) {
                let declared = if attributes.is_empty() { "it declares none".to_string() } else { format!("it has {}", attributes.join(", ")) };
                return Err(format!("the MU class has no attribute `{value}`: an MU class's observer watches its attributes, and {declared}{}", crate::suggest::did_you_mean(value, attributes.iter().map(String::as_str))));
            }
            Observed::Attribute(table.id(value).expect("a declared attribute has an id"))
        }
    };
    let when = match entry {
        Entry::Every(_) => Watching::Every,
        Entry::States { states, comparison } => {
            let Observes::Object { built_in } = observes else { unreachable!("an MU class has no state: `state` fails above") };
            let can_be = State::of(built_in);
            let mut bits = 0;
            for state in states {
                if !can_be.contains(state) {
                    return Err(format!("{} {built_in} is never {}", crate::article(built_in), state.never()));
                }
                bits |= crate::rules::state_name(*state).expect("every state has a name").bit();
            }
            Watching::States { states: bits, inside: matches!(comparison, Comparison::Equal | Comparison::In) }
        }
        Entry::Compare { name, comparison, value: written_value } => {
            let compare = crate::rules::compare(*comparison);
            let number = match observed {
                Observed::State => return Err("`state` is compared with =, !=, in or not in, such as `state = failed`".into()),
                Observed::Mus => written_value
                    .parse::<u32>()
                    .map(f64::from)
                    .map_err(|_| format!("`mus` is compared with a whole number of MUs, such as `mus >= 3`, not `{written_value}`"))?,
                Observed::ProcessTime => {
                    let time = crabsim::time::parse_time(written_value).filter(|_| written_value.parse::<f64>().is_err());
                    time.map(|time| time.as_millis() as f64)
                        .ok_or_else(|| format!("`process_time` is compared with a time and its unit, such as `process_time > 90s` or `1:30`, not `{written_value}`"))?
                }
                Observed::Attribute(_) => {
                    let kind = table.kind(name).expect("a declared attribute has a type");
                    if kind == crate::AttributeType::Text
                        && let Some(problem) = text_problem(name, written_value)
                    {
                        return Err(problem);
                    }
                    crate::rules::attribute_value("", name, kind, *comparison, written_value, table)?
                }
            };
            Watching::Compare { compare, value: number }
        }
    };
    Ok(Observation { value: observed, when })
}

/// Every value of what an observer observes, for an observer without `when`.
pub(crate) fn every_value(observes: &Observes<'_>, table: &AttributeTable) -> Vec<Observation> {
    match observes {
        Observes::Object { built_in } => [Observed::State, Observed::Mus]
            .into_iter()
            .chain(crate::Attribute::ProcessTime.applies_to(built_in).then_some(Observed::ProcessTime))
            .map(|value| Observation { value, when: Watching::Every })
            .collect(),
        Observes::Mus { attributes } => {
            attributes.iter().filter_map(|name| table.id(name)).map(|id| Observation { value: Observed::Attribute(id), when: Watching::Every }).collect()
        }
    }
}

impl crate::Model {
    /// Every observer's entry that doesn't fit what it observes, pointing at the entry where it is
    /// written: on the instance or class, naming the instance for a class's observer of objects.
    /// Each problem once, however many instances or derived classes inherit it.
    pub(crate) fn observer_problems(&self) -> Vec<crate::Problem> {
        let table = self.mu_attribute_table();
        let text_problem = |name: &str, text: &str| self.text_problem(name, text);
        let mut problems: Vec<crate::Problem> = Vec::new();
        let mut check = |resolved: &crate::Resolved, own: String, observes: Observes<'_>, name: &str| {
            let Some(crate::ChangeHook { when: Some(when), .. }) = &resolved.attributes.on_change else { return };
            let at = match resolved.origin(crate::Attribute::OnChange) {
                crate::Origin::Class(class) => match self.classes.iter().position(|found| &found.name == class) {
                    Some(place) => format!("/classes/{place}/attributes/on_change/when"),
                    None => return,
                },
                _ => format!("{own}/attributes/on_change/when"),
            };
            // An empty entry didn't read, a problem where it was read.
            for (place, entry) in when.iter().enumerate().filter(|(_, entry)| !entry.value().is_empty()) {
                if let Err(message) = observation(entry, &observes, &table, &text_problem) {
                    let pointer = format!("{at}/{place}");
                    if !problems.iter().any(|found| found.pointer == pointer && found.message == message) {
                        problems.push(crate::Problem { pointer, name: Some(name.to_string()), message });
                    }
                }
            }
        };
        for (index, instance) in self.instances.iter().enumerate() {
            let Some(resolved) = self.resolve(index) else { continue };
            check(&resolved, format!("/instances/{index}"), Observes::Object { built_in: resolved.built_in }, &instance.name);
        }
        for (index, class) in self.classes.iter().enumerate() {
            let Some(resolved) = self.resolve_class(&class.name) else { continue };
            let observes = if resolved.built_in == crate::BUILT_IN_MU_CLASS {
                Observes::Mus { attributes: resolved.attributes.mu_attributes.iter().flatten().map(|attribute| attribute.name.clone()).collect() }
            } else {
                Observes::Object { built_in: resolved.built_in }
            };
            check(&resolved, format!("/classes/{index}"), observes, &class.name);
        }
        problems
    }

    /// Why `entry`, one entry of a `when` as a file writes it, doesn't read or doesn't fit an
    /// observer on an instance of `class` or on MU class `class`, none when it fits: what
    /// `load` would say of it, for a form that checks each entry as it is typed. A class that
    /// doesn't resolve has nothing to fit, so only the entry's form is checked.
    pub fn observer_entry_problem(&self, class: &str, entry: &str) -> Option<String> {
        let entry = match Entry::parse(entry) {
            Ok(entry) => entry,
            Err(problem) => return Some(problem),
        };
        let resolved = self.resolve_class(class)?;
        let observes = if resolved.built_in == crate::BUILT_IN_MU_CLASS {
            Observes::Mus { attributes: resolved.attributes.mu_attributes.iter().flatten().map(|attribute| attribute.name.clone()).collect() }
        } else {
            Observes::Object { built_in: resolved.built_in }
        };
        let text_problem = |name: &str, text: &str| self.text_problem(name, text);
        observation(&entry, &observes, &self.mu_attribute_table(), &text_problem).err()
    }

    /// The entry of an observer's `when` that made a call, as the file writes it: of the MU
    /// class's observer when `mu_class` is given, else of instance `object`'s.
    pub fn observer_entry(&self, object: u32, mu_class: Option<&str>, entry: u16) -> Option<String> {
        let resolved = match mu_class {
            Some(class) => self.resolve_class(class)?,
            None => self.resolve(object as usize)?,
        };
        let when = resolved.attributes.on_change.as_ref()?.when.as_ref()?;
        when.get(usize::from(entry)).map(Entry::text)
    }
}
