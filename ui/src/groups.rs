//! The groups an object window or a class window splits its attributes into, each folded until
//! opened, its header saying in a line what is set in it (Marcus's seat line trial, 2026-12-15).
//! A Station's fourteen attributes in one list were too much to read; folded in groups by what
//! they are about, a window opens short and says enough on each header to know where to look.
//! Plain Rust, tested without a window.

use crate::workspace::{AttributeView, ValueFrom};
use crabsim_model::Attribute;
use serde_json::Value;
use std::collections::HashSet;

/// What a group of attributes is about, in the order a window shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// What the object does to its MUs: a Station's process time, a Source's interval, a
    /// Buffer's dwelling time, a conveyor's speed, an MU class's capacity.
    Work,
    /// An Assembly station's main MU and the parts loaded onto it.
    Parts,
    /// What a Disassembly station takes off and where each goes.
    TakingOff,
    /// An Indexing table's places.
    Places,
    /// Where MUs go next: the distribution, a detour, a cross conveyor's exits, a work plan.
    Routing,
    Failures,
    /// User code's hooks.
    Code,
    /// Dimensions, a conveyor's path and its limits.
    Size,
    /// The description, state notes and the histogram's bars.
    Notes,
    /// The user's own attributes (ADR 0044): what a class declares, and each value.
    Own,
    /// Anything a newer model file has that no group names yet.
    Other,
}

impl Group {
    pub const ALL: [Group; 11] =
        [Group::Work, Group::Parts, Group::TakingOff, Group::Places, Group::Routing, Group::Failures, Group::Code, Group::Size, Group::Notes, Group::Own, Group::Other];

    /// Its title in a window on an object or class of the built-in class `built_in`.
    pub fn title(self, built_in: &str) -> &'static str {
        match self {
            Group::Work => match built_in {
                "Source" => "Creating MUs",
                "Buffer" => "Holding",
                "Conveyor" | "CrossConveyor" => "Moving",
                crabsim_model::BUILT_IN_MU_CLASS => "Carrying",
                "Table" | "List" | "Order list" => "Rows",
                _ => "Process",
            },
            Group::Parts => "Parts",
            Group::TakingOff => "Taking off",
            Group::Places => "Places",
            Group::Routing => "Routing",
            Group::Failures => "Failures",
            Group::Code => "Code",
            Group::Size => if built_in == "Conveyor" { "Path and size" } else { "Size" },
            Group::Notes => "Notes",
            Group::Own => "Your own attributes",
            Group::Other => "More",
        }
    }

    /// The hover text of its header, one sentence.
    pub fn about(self) -> &'static str {
        match self {
            Group::Work => "What it does with its MUs and how long that takes",
            Group::Parts => "The main MU and the parts loaded onto it, and when work begins",
            Group::TakingOff => "What it takes off each carrier and the exit each leaves by",
            Group::Places => "Its places, where it loads and unloads, and how long it takes to index",
            Group::Routing => "Where its MUs go next",
            Group::Failures => "How often it fails and how long its repairs take",
            Group::Code => "The model's own code called at this object",
            Group::Size => "How big it is and where its path runs",
            Group::Notes => "Words for people, and how its statistics are drawn",
            Group::Own => "Attributes its classes declare, which rules, code and expectations can read and code can change",
            Group::Other => "Attributes no other group covers",
        }
    }
}

/// The group an attribute is in, on an object or class of the built-in class `built_in`.
pub fn group_of(attribute: &str, built_in: &str) -> Group {
    match attribute {
        "main" | "parts" | "parts_time" => Group::Parts,
        "start" if built_in == "AssemblyStation" => Group::Parts,
        "unload" => Group::TakingOff,
        "places" | "load_place" | "unload_place" | "index_time" => Group::Places,
        "process_time" | "capacity" | "start" | "load_time" | "unload_time" | "starting_mus" | "interval" | "limit" | "orders" | "repeat_orders" | "mu_class" | "mu_values" | "dwelling_time"
        | "exit_strategy" | "stop_freezes_dwelling" | "speed" | "gap" | "accumulating" | "direction" | "switch_time" | "release_time" | "turns" | "turn_time"
        | "columns" | "value_type" | "row_index" | "rows" | "csv_file" | "csv_writes" | "reset_to_default" | "row_limit" => Group::Work,
        "distribution" | "detour" | "exits" | "work_plan" => Group::Routing,
        "failures" => Group::Failures,
        "path" | "width" | "length" | "dimensions" | "min_radius" | "max_incline" | "booking_point" => Group::Size,
        "description" | "state_notes" | "histogram_bar_width" => Group::Notes,
        "on_entry" | "on_exit" | "on_change" => Group::Code,
        "own_attributes" => Group::Own,
        known if is_built_in(known) => Group::Other,
        _ => Group::Own,
    }
}

/// What the window of a Table or List shows as its grid and its columns' form rather than among its
/// attributes.
pub const IN_THE_GRID: [&str; 4] = ["columns", "value_type", "row_index", "rows"];

/// Whether crabsim has the attribute, rather than a class of the model declaring it.
pub fn is_built_in(attribute: &str) -> bool {
    Attribute::ALL.iter().any(|known| known.name() == attribute)
}

/// The groups `attributes` fall into, in the window's order, each with its attributes in the order
/// given. Groups with none are left out, but for one's own attributes, where one is added.
pub fn grouped<'a>(attributes: &'a [AttributeView], built_in: &str) -> Vec<(Group, Vec<&'a AttributeView>)> {
    Group::ALL
        .iter()
        .map(|&group| (group, attributes.iter().filter(|view| group_of(&view.attribute, built_in) == group && !(crabsim_model::is_table(built_in) && IN_THE_GRID.contains(&view.attribute.as_str()))).collect::<Vec<_>>()))
        .filter(|(group, views)| !views.is_empty() || *group == Group::Own)
        .collect()
}

/// The longest a folded header's summary gets, in characters, before it is cut with an ellipsis.
pub const SUMMARY_LENGTH: usize = 48;

/// What a folded group's header says after its title: each value it has, as `name value`, or
/// "not set" when none has one.
pub fn summary(views: &[&AttributeView]) -> String {
    let parts: Vec<String> = views
        .iter()
        .filter_map(|view| {
            let value = view.value.as_ref()?;
            let words = value_words(&view.attribute, value);
            // Each declared one is said by its own name.
            Some(if view.attribute == "own_attributes" { words } else { format!("{} {words}", view.attribute) })
        })
        .collect();
    if parts.is_empty() {
        let own = views.iter().all(|view| group_of(&view.attribute, "") == Group::Own);
        return if own { "none" } else { "not set" }.to_string();
    }
    let line = parts.join(", ");
    if line.chars().count() <= SUMMARY_LENGTH {
        return line;
    }
    let cut: String = line.chars().take(SUMMARY_LENGTH - 1).collect();
    format!("{}\u{2026}", cut.trim_end().trim_end_matches(','))
}

/// A value in a few words for a folded header: an Assembly station's main MU and parts and a
/// Disassembly station's entries in words, such as "2 Trim set" or "Part to exit 1", rather than
/// as the file writes them, and every other as the window's read-only line gives it.
pub fn value_words(attribute: &str, value: &Value) -> String {
    let chosen = |entry: &Value| match (entry.get("class").and_then(Value::as_str), entry.get("entrance").and_then(Value::as_u64)) {
        (Some(class), _) => class.to_string(),
        (None, Some(entrance)) => format!("by entrance {entrance}"),
        (None, None) => "any".to_string(),
    };
    let count = |entry: &Value, default: &str| match entry.get("count") {
        Some(Value::String(text)) => text.clone(),
        Some(count) => count.to_string(),
        None => default.to_string(),
    };
    let entries = |words: &dyn Fn(&Value) -> String| value.as_array().map(|entries| entries.iter().map(words).collect::<Vec<_>>().join(", "));
    let words = match attribute {
        "main" => Some(chosen(value)),
        "parts" => entries(&|entry| format!("{} {}", count(entry, "1"), chosen(entry))),
        "unload" => entries(&|entry| {
            let what = match entry.get("where") {
                Some(condition) => format!("where {} is {}", condition["attribute"].as_str().unwrap_or("?"), crate::attributes::summary(&condition["equals"])),
                None => chosen(entry),
            };
            format!("{} {what} to exit {}", count(entry, "all"), entry["exit"])
        }),
        // An observer by its function and what it watches (ADR 0038).
        "on_change" => Some(crate::observer::summary(value)),
        "mu_values" => Some(crate::attributes::mu_values_summary(value)),
        "own_attributes" => value.as_object().map(|declared| {
            let words = |(name, declared): (&String, &Value)| match declared.get("default") {
                Some(Value::Array(rows)) => format!("{name} {} {}", declared["type"].as_str().unwrap_or("?"), crate::tables::count_words(rows.len(), declared["type"] != "Table")),
                Some(default) => format!("{name} {} {}", declared["type"].as_str().unwrap_or("?"), crate::attributes::summary(default)),
                None => format!("{name} {}", declared["type"].as_str().unwrap_or("?")),
            };
            declared.iter().map(words).collect::<Vec<_>>().join(", ")
        }),
        // The rows of a table or the values of a list of one's own.
        _ if value.is_array() && crabsim_model::Attribute::ALL.iter().all(|built_in| built_in.name() != attribute) => value.as_array().map(|rows| match rows.first() {
            Some(first) => crate::tables::count_words(rows.len(), !first.is_array()),
            None => "empty".to_string(),
        }),
        // No text or no object of one's own.
        _ if value.as_str() == Some("") => Some("none".to_string()),
        // A length or a speed in its unit.
        _ => value.as_f64().and_then(|_| {
            let unit = crate::value_types::unit_of(attribute)?;
            Some(format!("{} {unit}", crate::attributes::summary(value)))
        }),
    };
    words.unwrap_or_else(|| crate::attributes::summary(value))
}

/// Whether the instance sets a value of its own in the group, rather than taking its class's.
pub fn set_here(views: &[&AttributeView]) -> bool {
    views.iter().any(|view| view.from == ValueFrom::Instance)
}

/// Which groups of a window are open: none when it opens, so a window opens short.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Folds {
    open: HashSet<Group>,
    /// The group opened last, which stepping moves on from.
    current: Option<Group>,
    /// The group whose header takes the keyboard when next drawn, after a step.
    focus: Option<Group>,
    /// The attributes that have had something to apply since the window opened.
    applies: HashSet<String>,
}

impl Folds {
    pub fn is_open(&self, group: Group) -> bool {
        self.open.contains(&group)
    }

    /// Opens or folds a group, as its header's click does.
    pub fn toggle(&mut self, group: Group) {
        if self.open.remove(&group) {
            if self.current == Some(group) {
                self.current = None;
            }
        } else {
            self.open.insert(group);
            self.current = Some(group);
        }
    }

    /// Opens a group, as going to one of its fields does.
    pub fn open(&mut self, group: Group) {
        self.open.insert(group);
        self.current = Some(group);
    }

    /// Folds the group opened last and opens the next of `present` after it, or the first when
    /// none was, or with `back` the one before, its header taking the keyboard. Past either end
    /// everything is left folded, the keyboard on the last group's header, and the step after
    /// begins again. Returns the group opened.
    pub fn step(&mut self, present: &[Group], back: bool) -> Option<Group> {
        let at = self.current.and_then(|current| present.iter().position(|&group| group == current));
        if let Some(current) = self.current.take() {
            self.open.remove(&current);
            self.focus = Some(current);
        }
        let next = match (at, back) {
            (None, false) => present.first().copied(),
            (None, true) => present.last().copied(),
            (Some(at), false) => present.get(at + 1).copied(),
            (Some(at), true) => at.checked_sub(1).and_then(|before| present.get(before).copied()),
        }?;
        self.open(next);
        self.focus = Some(next);
        Some(next)
    }

    /// The same groups open for other objects, with nothing applied yet.
    pub fn for_others(&self) -> Folds {
        Folds { applies: HashSet::new(), ..self.clone() }
    }

    /// Notes that `attribute` has something to apply, so its Apply shows from now on.
    pub fn show_apply(&mut self, attribute: &str) {
        if !self.applies.contains(attribute) {
            self.applies.insert(attribute.to_string());
        }
    }

    /// Whether `attribute`'s Apply shows, greyed out while nothing waits. Leaving a field applies
    /// it, and an Apply that went then would move every button near it under the pointer, so the
    /// next click would land on another (issue 389).
    pub fn shows_apply(&self, attribute: &str) -> bool {
        self.applies.contains(attribute)
    }

    /// Whether `group`'s header is to take the keyboard now, which it is once.
    pub fn take_focus(&mut self, group: Group) -> bool {
        if self.focus == Some(group) {
            self.focus = None;
            return true;
        }
        false
    }
}
