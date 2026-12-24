//! The inspector's fields for an instance's attributes: a model file's value as text to edit, and
//! the text back as the value a model file writes, checked as far as the field can say. Whatever
//! the field lets through, the model file's own rules check when a change operation saves it. Plain
//! Rust with no egui types, so it is tested without a window. See spec issue 63.

use crabsim::time::parse_time;
use crabsim::Side;
use crabsim_model::types::{read_number, share_written};
use crabsim_model::{Bend, Segment, State};
use serde_json::{json, Map, Value};

/// An attribute's name as people read it.
pub fn label(attribute: &str) -> &str {
    match attribute {
        "interval" => "Interval",
        "process_time" => "Process time",
        "failures" => "Failures",
        "starting_mus" => "Starting MUs",
        "capacity" => "Capacity",
        "dwelling_time" => "Dwelling time",
        "exit_strategy" => "Exit strategy",
        "histogram_bar_width" => "Histogram bar width",
        "stop_freezes_dwelling" => "Dwelling in a stop",
        "start" => "Start",
        "load_time" => "Load time",
        "unload_time" => "Unload time",
        "places" => "Places",
        "load_place" => "Load place",
        "unload_place" => "Unload place",
        "index_time" => "Index time",
        "dimensions" => "Dimensions",
        "description" => "Description",
        "state_notes" => "State notes",
        "distribution" => "Distribution",
        "mu_class" => "MU class",
        "mu_values" => "Own MU values",
        "length" => "Length m",
        "width" => "Width m",
        "booking_point" => "Booking point",
        "path" => "Path",
        "speed" => "Speed m/s",
        "gap" => "Gap m",
        "accumulating" => "Accumulation",
        "direction" => "Direction",
        "min_radius" => "Min. radius m",
        "max_incline" => "Max. incline °",
        "work_plan" => "Work plan",
        "detour" => "Detour",
        "switch_time" => "Switch time",
        "release_time" => "Release time",
        "turns" => "Turns at",
        "turn_time" => "Turn time",
        "exits" => "Exits",
        "limit" => "Limit",
        "main" => "Main MU",
        "parts" => "Parts",
        "parts_time" => "Parts time",
        "unload" => "Takes off",
        "mu_attributes" => "MU attributes",
        "on_entry" => "On entry",
        "on_exit" => "On exit",
        "on_change" => "On change",
        other => other,
    }
}

/// A model file's value as one short line, such as "2 × 1.5 × 1.5 m" or "95 % available, repair
/// 00:01:00", for showing a class's values without fields.
pub fn summary(value: &Value) -> String {
    let number = |value: &Value| value.as_f64().map_or_else(|| value.to_string(), |n| format!("{n}"));
    let text = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_string);
    if value == "round_robin" {
        return "round robin".to_string();
    }
    // User code (ADR 0029): a distribution by code, with its default, or a hook on entry or exit.
    // A hook's own trigger points follow its call, a distribution's default after `else`.
    if let Some(code) = value.get("code") {
        let mut line = format!("code: {}", summary(code));
        if let Some(points) = value.get("at").and_then(Value::as_array) {
            let points: Vec<&str> = points.iter().filter_map(Value::as_str).map(|point| TRIGGER_POINTS.iter().find(|(name, _)| *name == point).map_or(point, |(_, label)| label)).collect();
            line += &format!(", at {}", points.join(", ").to_lowercase());
        }
        if let Some(point) = value.get("asked_on_entry").and_then(Value::as_str) {
            line += &format!(", asked on entry at {}", point.replace('_', " "));
        }
        if let Some(then) = value.get("default") {
            line += &format!("; else {}", summary(then));
        }
        return line;
    }
    if let Some(function) = value.get("function").and_then(Value::as_str) {
        let with = value.get("with").and_then(Value::as_object).map_or(String::new(), |with| {
            with.iter().map(|(name, value)| format!("{name} {}", text(value))).collect::<Vec<_>>().join(", ")
        });
        return if with.is_empty() { function.to_string() } else { format!("{function} with {with}") };
    }
    if let Some(by_destination) = value.get("by_destination") {
        let then = by_destination.get("then").map_or_else(|| "round robin".to_string(), summary);
        return format!("by destination, then {then}");
    }
    if let Some(lines) = value.get("rules").and_then(Value::as_array) {
        let then = value.get("default").map_or_else(|| "round robin".to_string(), |default| if default.is_string() { format!("its own {}", text(default)) } else { summary(default) });
        let first = lines.first().map(text).unwrap_or_default();
        let more = if lines.len() > 1 { format!(" and {} more", lines.len() - 1) } else { String::new() };
        return format!("rules: {first}{more}; else {then}");
    }
    if let Some(weighted) = value.get("weighted") {
        let by = WEIGHABLE.iter().find(|(name, _)| weighted["by"] == *name).map_or("?", |(_, label)| label).to_lowercase();
        let order = if weighted["order"] == "largest" { "largest" } else { "smallest" };
        let what = if weighted["rank"] == "successor" { "successor" } else { "route" };
        let drains = weighted["drains"].as_array().map_or(String::new(), |names| {
            format!(", to {}", names.iter().map(&text).collect::<Vec<_>>().join(", "))
        });
        return format!("weighted: {what} by {by}, {order} first{drains}");
    }
    if let Some((_, label)) = EXIT_STRATEGIES.iter().chain(&STARTS).chain(&DIRECTIONS).find(|(name, _)| value == *name) {
        return label.to_lowercase();
    }
    if let Value::Bool(freezes) = value {
        return if *freezes { "freezes" } else { "runs on" }.to_string();
    }
    // A conveyor's path, in its short form, such as "4, arc 1.5 90".
    if let Some(path) = crabsim_model::path::from_json(value).filter(|path| !path.is_empty()) {
        return crabsim_model::path::short_form(&path);
    }
    // A work plan, each step with its time, such as "Saw 0:40, Mill, Out".
    if let Value::Array(steps) = value
        && !steps.is_empty()
        && steps.iter().all(|step| step.get("at").is_some())
    {
        return work_plan_summary(steps);
    }
    // An Indexing table's places, each its time, such as "0, 0:10, 0:05, 0".
    if let Some(times) = place_times(value) {
        return times;
    }
    // A cross conveyor's sides that turn, such as "left, right".
    if let Value::Array(sides) = value
        && sides.iter().all(Value::is_string)
    {
        return if sides.is_empty() { "none".to_string() } else { sides.iter().map(&text).collect::<Vec<_>>().join(", ") };
    }
    // Failure profiles, each by name.
    if let Value::Array(profiles) = value
        && profiles.iter().all(|profile| profile.get("repair_time").is_some())
    {
        if profiles.is_empty() {
            return "none".to_string();
        }
        return profiles
            .iter()
            .map(|profile| {
                let mut fields = profile.as_object().cloned().unwrap_or_default();
                fields.retain(|key, _| ["availability", "repair_time", "time_between_failures"].contains(&key.as_str()));
                let line = summary(&Value::Object(fields));
                match profile["name"].as_str() {
                    Some(name) => format!("{name}: {line}"),
                    None => line,
                }
            })
            .collect::<Vec<_>>()
            .join("; ");
    }
    let Value::Object(fields) = value else {
        return text(value);
    };
    if let (Some(length), Some(width), Some(height)) = (fields.get("length"), fields.get("width"), fields.get("height")) {
        let mut line = format!("{} × {} × {} m", number(length), number(width), number(height));
        if let Some(turned) = fields.get("rotation_degrees").and_then(Value::as_f64).filter(|&turned| turned != 0.0) {
            line += &format!(", turned {turned}°");
        }
        return line;
    }
    if let Some(repair) = fields.get("repair_time") {
        // A distribution of times in words, after what it is the time of.
        let spread = |noun: &str, value: &Value| {
            if let Some(time) = value.get("constant") {
                format!("{noun} {}", text(time))
            } else if let Some(spread) = value.get("uniform") {
                format!("{noun} {} to {}", text(&spread["min"]), text(&spread["max"]))
            } else if let Some(spread) = value.get("normal") {
                format!("{noun} mean {} (normal, sd {})", text(&spread["mean"]), text(&spread["std"]))
            } else if let Some(spread) = value.get("erlang") {
                format!("{noun} mean {} (Erlang, k {})", text(&spread["mean"]), number(&spread["k"]))
            } else if let Some(spread) = value.get("exponential") {
                format!("{noun} mean {} (exponential)", text(&spread["mean"]))
            } else {
                value.to_string()
            }
        };
        let repair = spread("repair", repair);
        let between = fields.get("time_between_failures");
        if let Some(availability) = fields.get("availability").and_then(share) {
            let shape = match between {
                Some(Value::String(shape)) if shape == "constant" => ", a constant time between failures".to_string(),
                Some(shape) if shape.pointer("/erlang/k").is_some() => format!(", an Erlang time between failures, k {}", number(&shape["erlang"]["k"])),
                _ => String::new(),
            };
            return format!("{} % available, {repair}{shape}", (availability * 1000.0).round() / 10.0);
        }
        if let Some(given) = between {
            return format!("{}, {repair}", spread("between failures", given));
        }
    }
    // A Source's own MU values.
    if !fields.is_empty() && fields.keys().all(|key| ["length", "width", "booking_point", "work_plan"].contains(&key.as_str())) {
        let mut parts = Vec::new();
        for (key, label, unit) in [("length", "length", " m"), ("width", "width", " m")] {
            if let Some(value) = fields.get(key) {
                parts.push(format!("{label} {}{unit}", number(value)));
            }
        }
        if let Some(point) = fields.get("booking_point") {
            parts.push(format!("booking point {}", share(point).map_or_else(|| text(point), share_written)));
        }
        if let Some(steps) = fields.get("work_plan").and_then(Value::as_array) {
            parts.push(if steps.is_empty() { "no work plan".to_string() } else { format!("work plan {}", work_plan_summary(steps)) });
        }
        return parts.join(", ");
    }
    // A cross conveyor's exits, by side, such as "left: Mill; right: Rework, Out".
    if fields.keys().all(|key| Side::from_name(key).is_some()) {
        if fields.is_empty() {
            return "none".to_string();
        }
        return Side::ALL
            .into_iter()
            .filter_map(|side| Some(format!("{}: {}", side.name(), fields.get(side.name())?.as_array()?.iter().map(&text).collect::<Vec<_>>().join(", "))))
            .collect::<Vec<_>>()
            .join("; ");
    }
    // State notes, by state.
    format!("notes on {}", fields.keys().cloned().collect::<Vec<_>>().join(", "))
}

/// A time as short as it reads back the same, so a step's time fits its narrow field: under an
/// hour as minutes and seconds, such as "0:20" for a file's "00:00:20". Anything else, or a
/// fraction of a second, stays as written.
fn short_time(text: &str) -> String {
    match parse_time(text) {
        Some(time) if time.as_millis() % 1_000 == 0 && time.as_secs() < 3_600 => format!("{}:{:02}", time.as_secs() / 60, time.as_secs() % 60),
        _ => text.to_string(),
    }
}

/// A work plan's steps on one line, each with its time where it has one.
fn work_plan_summary(steps: &[Value]) -> String {
    steps
        .iter()
        .map(|step| {
            let at = step["at"].as_str().unwrap_or("?");
            match step.get("process_time").and_then(Value::as_str) {
                Some(time) => format!("{at} {time}"),
                None => at.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// How a repair time is spread, as a model file names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepairKind {
    Constant,
    Uniform,
    Normal,
    Erlang,
    Exponential,
}

impl RepairKind {
    pub const ALL: [RepairKind; 5] = [RepairKind::Constant, RepairKind::Exponential, RepairKind::Uniform, RepairKind::Normal, RepairKind::Erlang];

    /// Its name in a model file.
    pub fn name(self) -> &'static str {
        match self {
            RepairKind::Constant => "constant",
            RepairKind::Uniform => "uniform",
            RepairKind::Normal => "normal",
            RepairKind::Erlang => "erlang",
            RepairKind::Exponential => "exponential",
        }
    }

    /// The labels of its fields after the availability.
    fn labels(self) -> [&'static str; 2] {
        match self {
            RepairKind::Constant => ["repair time", ""],
            RepairKind::Uniform => ["repair min", "repair max"],
            RepairKind::Normal => ["repair mean", "repair std"],
            RepairKind::Erlang => ["repair mean", "k"],
            RepairKind::Exponential => ["repair mean", ""],
        }
    }

    /// The labels of its fields as the time between failures given whole.
    fn between_labels(self) -> [&'static str; 2] {
        match self {
            RepairKind::Constant => ["between time", ""],
            RepairKind::Uniform => ["between min", "between max"],
            RepairKind::Normal => ["between mean", "between std"],
            RepairKind::Erlang => ["between mean", "between k"],
            RepairKind::Exponential => ["between mean", ""],
        }
    }

    /// The kind a model file's distribution of times is, with the texts of its two fields.
    fn read(value: &Value) -> Option<(RepairKind, String, String)> {
        let (name, spread) = value.as_object()?.iter().next()?;
        Some(match name.as_str() {
            "uniform" => (RepairKind::Uniform, text_of(spread.get("min")), text_of(spread.get("max"))),
            "normal" => (RepairKind::Normal, text_of(spread.get("mean")), text_of(spread.get("std"))),
            "erlang" => (RepairKind::Erlang, text_of(spread.get("mean")), text_of(spread.get("k"))),
            "exponential" => (RepairKind::Exponential, text_of(spread.get("mean")), String::new()),
            _ => (RepairKind::Constant, text_of(Some(spread)), String::new()),
        })
    }
}

/// How a failure profile's time between failures is drawn, as the window offers it: a shape whose
/// mean follows from the availability, or a distribution given whole in place of the availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BetweenKind {
    Exponential,
    Constant,
    Erlang,
    Given(RepairKind),
}

impl BetweenKind {
    pub const ALL: [BetweenKind; 8] = [
        BetweenKind::Exponential,
        BetweenKind::Constant,
        BetweenKind::Erlang,
        BetweenKind::Given(RepairKind::Exponential),
        BetweenKind::Given(RepairKind::Constant),
        BetweenKind::Given(RepairKind::Uniform),
        BetweenKind::Given(RepairKind::Normal),
        BetweenKind::Given(RepairKind::Erlang),
    ];

    /// Its name in the window's menu.
    pub fn label(self) -> &'static str {
        match self {
            BetweenKind::Exponential => "exponential",
            BetweenKind::Constant => "constant",
            BetweenKind::Erlang => "erlang",
            BetweenKind::Given(RepairKind::Exponential) => "given: exponential",
            BetweenKind::Given(RepairKind::Constant) => "given: constant",
            BetweenKind::Given(RepairKind::Uniform) => "given: uniform",
            BetweenKind::Given(RepairKind::Normal) => "given: normal",
            BetweenKind::Given(RepairKind::Erlang) => "given: erlang",
        }
    }

    /// The labels of its two fields after the repair time's.
    fn labels(self) -> [&'static str; 2] {
        match self {
            BetweenKind::Exponential | BetweenKind::Constant => ["", ""],
            BetweenKind::Erlang => ["between k", ""],
            BetweenKind::Given(kind) => kind.between_labels(),
        }
    }
}

/// One text field of a form.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub label: &'static str,
    pub text: String,
}

/// The fields for one attribute, as the inspector shows them.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub attribute: String,
    pub parts: Vec<Part>,
    /// For failures: how the repair time is spread.
    pub repair: Option<RepairKind>,
    /// For failures: how the time between failures is drawn.
    pub between: Option<BetweenKind>,
    /// For a distribution strategy: its choices, which aren't text.
    pub distribution: Option<DistributionChoice>,
    /// For a value that is one of a few: each as a model file writes it, with its label. The
    /// one chosen is the first part's text.
    pub options: &'static [(&'static str, &'static str)],
    /// For failures: each named profile, in the object's order.
    pub profiles: Option<Vec<ProfileForm>>,
    /// For a value that is one of the model's names, such as a Source's MU class: each name. The
    /// one chosen is the first part's text.
    pub choices: Vec<String>,
    /// How each of `choices` shows where that isn't the name itself: a class by its own name, or
    /// as much of its path as tells it apart (ADR 0040).
    pub choice_labels: Vec<String>,
    /// For a conveyor's path: its segments as rows of fields.
    pub path: Option<PathRows>,
    /// For a work plan, or a Source's own MU values: its steps as rows of fields.
    pub plan: Option<PlanRows>,
    /// For a cross conveyor's exits: each side's destinations.
    pub exits: Option<ExitLists>,
    /// For a Station's process time by MU (ADR 0030): its when/then lines, one a line, the first
    /// part being its own time. `None` for one time for every MU.
    pub time_rules: Option<String>,
    /// For a hook on entry or exit (ADR 0029): its function, parameters and trigger points.
    pub hook: Option<HookForm>,
    /// For an observer (ADR 0038 amended): its table, each row changed on its own.
    pub observer: Option<crate::observer::ObserverTable>,
}

/// The names of the open model that forms offer to choose from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Names {
    /// Its Drains, which a weighted distribution counts.
    pub drains: Vec<String>,
    /// Its MU classes, which a Source makes.
    pub mu_classes: Vec<String>,
    /// How each of `mu_classes` shows in a menu of them (`libraries::names_apart`).
    pub mu_class_labels: Vec<String>,
    /// Every name a destination can be (ADR 0025): its object classes, then its instances.
    pub destinations: Vec<String>,
    /// The hook functions the models folder's code modules declare (spec issue 156, PR 4b).
    pub functions: Vec<CodeFunction>,
    /// Its instances, which a code parameter of type object names.
    pub instances: Vec<String>,
}

/// One step of a work plan: where, and its process time as typed, empty for the Station's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanRow {
    pub at: String,
    pub time: String,
}

/// A work plan as rows of fields, one per step (spec issue 148).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanRows {
    pub rows: Vec<PlanRow>,
}

impl PlanRows {
    /// The rows of a work plan as a model file writes it: none without one.
    pub fn from_value(value: Option<&Value>) -> PlanRows {
        let rows = value
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|step| PlanRow { at: text_of(step.get("at")), time: short_time(&text_of(step.get("process_time"))) })
            .collect();
        PlanRows { rows }
    }

    /// The steps as a model file writes them, or what is wrong with the first that can't be read.
    /// Whether each place can be a destination is the model file's check.
    pub fn value(&self) -> Result<Value, String> {
        let mut steps = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            let at = row.at.trim();
            if at.is_empty() {
                return Err(format!("step {} needs a place: choose one", index + 1));
            }
            let mut step = Map::new();
            step.insert("at".into(), json!(at));
            let time = row.time.trim();
            if !time.is_empty() {
                if parse_time(time).is_none() {
                    return Err(format!("step {}: `{time}` isn't a time: type one such as 45s, 2min or 1:30, or leave it empty for the Station's own", index + 1));
                }
                step.insert("process_time".into(), json!(time));
            }
            steps.push(Value::Object(step));
        }
        Ok(Value::Array(steps))
    }

    /// Adds a step at `at`, with the Station's own time, after the last.
    pub fn add(&mut self, at: &str) {
        self.rows.push(PlanRow { at: at.to_string(), time: String::new() });
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.rows.len() {
            self.rows.remove(index);
        }
    }

    /// Swaps the step at `index` with the one after it.
    pub fn swap_with_next(&mut self, index: usize) {
        if index + 1 < self.rows.len() {
            self.rows.swap(index, index + 1);
        }
    }
}

/// A cross conveyor's exits (spec issue 148): for each side, the destinations it lists, in order,
/// and a name being typed to add to it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExitLists {
    /// In `Side::ALL`'s order.
    pub sides: Vec<(Side, Vec<String>)>,
    /// For each side, in the same order, what has been typed to add.
    pub typed: Vec<String>,
}

impl ExitLists {
    /// The lists for `value`, each side's as a model file writes them.
    pub fn from_value(value: Option<&Value>) -> ExitLists {
        let sides: Vec<(Side, Vec<String>)> = Side::ALL
            .into_iter()
            .map(|side| {
                let listed = value
                    .and_then(|exits| exits.get(side.name()))
                    .and_then(Value::as_array)
                    .map(|names| names.iter().filter_map(|name| name.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default();
                (side, listed)
            })
            .collect();
        ExitLists { typed: vec![String::new(); sides.len()], sides }
    }

    /// Each side listing anything, with its names in order.
    pub fn value(&self) -> Value {
        let mut exits = Map::new();
        for (side, names) in &self.sides {
            if !names.is_empty() {
                exits.insert(side.name().into(), json!(names));
            }
        }
        Value::Object(exits)
    }

    /// Adds what was typed for the side at `place` to its list, unless it is empty or already
    /// there. Returns whether the list changed.
    pub fn add_typed(&mut self, place: usize) -> bool {
        let name = std::mem::take(&mut self.typed[place]).trim().to_string();
        let names = &mut self.sides[place].1;
        if name.is_empty() || names.contains(&name) {
            return false;
        }
        names.push(name);
        true
    }

    /// Takes the name at `index` off the side at `place`.
    pub fn remove(&mut self, place: usize, index: usize) {
        if index < self.sides[place].1.len() {
            self.sides[place].1.remove(index);
        }
    }

    /// What a side lists, such as "Mill, Rework", or "none".
    pub fn listed(&self, side: Side) -> String {
        let names: Vec<&str> = self.sides.iter().filter(|(listed, _)| *listed == side).flat_map(|(_, names)| names.iter().map(String::as_str)).collect();
        if names.is_empty() { "none".to_string() } else { names.join(", ") }
    }
}

/// The names that complete what was typed, at most `limit`, for a field that takes one of the
/// model's names: those beginning with it first, then those containing it, each in the order
/// given, ignoring case. Nothing typed offers the first names.
pub fn completions<'a>(names: &'a [String], typed: &str, limit: usize) -> Vec<&'a str> {
    let typed = typed.trim().to_lowercase();
    let lower: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let starting = names.iter().zip(&lower).filter(|(_, low)| low.starts_with(&typed));
    let containing = names.iter().zip(&lower).filter(|(_, low)| !low.starts_with(&typed) && low.contains(&typed));
    starting.chain(containing).map(|(name, _)| name.as_str()).take(limit).collect()
}

/// The kinds of segment, as the path editor's menu offers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    Straight,
    Arc,
    Transition,
    Helix,
}

impl SegmentKind {
    pub const ALL: [SegmentKind; 4] = [SegmentKind::Straight, SegmentKind::Arc, SegmentKind::Transition, SegmentKind::Helix];

    pub fn label(self) -> &'static str {
        match self {
            SegmentKind::Straight => "Straight",
            SegmentKind::Arc => "Arc",
            SegmentKind::Transition => "Transition",
            SegmentKind::Helix => "Helix",
        }
    }

    /// Its two fields' labels, the second empty for a straight.
    pub fn fields(self) -> [&'static str; 2] {
        match self {
            SegmentKind::Straight => ["length m", ""],
            SegmentKind::Arc => ["radius m", "angle °"],
            SegmentKind::Transition => ["length m", "to radius m"],
            SegmentKind::Helix => ["radius m", "turns"],
        }
    }

    /// What it is, for hover text.
    pub fn hint(self) -> &'static str {
        match self {
            SegmentKind::Straight => "Straight on, its length in plan",
            SegmentKind::Arc => "A circular bend: its radius, and the angle it turns through, positive to the left, negative to the right",
            SegmentKind::Transition => "A bend that tightens or eases evenly, from the bend before it to the radius given, positive to the left, or to straight",
            SegmentKind::Helix => "A spiral that climbs or falls: its radius, its turns, positive to the left, and its rise, which can't be 0",
        }
    }
}

/// One segment's fields: its kind, its two values as typed and its rise.
#[derive(Debug, Clone, PartialEq)]
pub struct PathRow {
    pub kind: SegmentKind,
    pub first: String,
    pub second: String,
    pub rise: String,
}

/// A conveyor's path as rows of fields, one per segment, and the short form for typing a whole
/// path at once (spec issue 141).
#[derive(Debug, Clone, PartialEq)]
pub struct PathRows {
    pub rows: Vec<PathRow>,
    /// The path in its short form, such as "4, arc 1.5 90", which the rows follow when it is read.
    pub text: String,
    /// What is wrong with the short form last read, if anything.
    pub text_problem: Option<String>,
}

/// What a path's worked-out geometry says, for the editor to show beneath its rows.
#[derive(Debug, Clone, PartialEq)]
pub struct PathFigures {
    pub length: f64,
    pub plan_length: f64,
    /// Where its last point is from its first, in its own frame: ahead along its rotation, to the
    /// left of it, and up, in metres, and how far it has turned, in degrees.
    pub ahead: f64,
    pub left: f64,
    pub up: f64,
    pub turned: f64,
    pub tightest_radius: Option<f64>,
    pub steepest_incline: f64,
}

impl PathFigures {
    /// In words, such as "9.14 m long (8.71 m in plan). Ends 6 m ahead, 2 m to the left, 1 m up,
    /// turned 90°. Tightest bend 2 m, steepest 5.7°."
    pub fn describe(&self) -> String {
        let mut line = format!("{} m long ({} m in plan). Ends {} m ahead", number2(self.length), number2(self.plan_length), number2(self.ahead));
        if number2(self.left) != "0" {
            line += &format!(", {} m {}", number2(self.left.abs()), if self.left > 0.0 { "to the left" } else { "to the right" });
        }
        if number2(self.up) != "0" {
            line += &format!(", {} m {}", number2(self.up.abs()), if self.up > 0.0 { "up" } else { "down" });
        }
        line += &format!(", turned {}°.", number2(self.turned));
        if let Some(radius) = self.tightest_radius {
            line += &format!(" Tightest bend {} m.", number2(radius));
        }
        if self.steepest_incline > 0.0 {
            line += &format!(" Steepest {:.1}°.", self.steepest_incline);
        }
        line
    }
}

/// A number to the centimetre, without trailing zeros.
fn number2(x: f64) -> String {
    let rounded = (x * 100.0).round() / 100.0;
    format!("{}", if rounded == 0.0 { 0.0 } else { rounded })
}

impl PathRows {
    /// The rows of a path as a model file writes it, or of the default 5 m straight without one.
    pub fn from_value(value: Option<&Value>) -> PathRows {
        let path = value.and_then(crabsim_model::path::from_json).unwrap_or_else(|| crabsim_model::DEFAULT_PATH.to_vec());
        let mut rows = PathRows { rows: path.iter().map(|&segment| PathRows::row_of(segment)).collect(), text: String::new(), text_problem: None };
        rows.refresh_text();
        rows
    }

    fn row_of(segment: Segment) -> PathRow {
        let rise = if segment.rise() == 0.0 { String::new() } else { number(segment.rise()) };
        let (kind, first, second) = match segment {
            Segment::Straight { length, .. } => (SegmentKind::Straight, number(length), String::new()),
            Segment::Arc { radius, angle, .. } => (SegmentKind::Arc, number(radius), number(angle)),
            Segment::Transition { length, to, .. } => {
                let to = match to {
                    Bend::Straight => "straight".to_string(),
                    Bend::Radius(radius) => number(radius),
                };
                (SegmentKind::Transition, number(length), to)
            }
            Segment::Helix { radius, turns, .. } => (SegmentKind::Helix, number(radius), number(turns)),
        };
        PathRow { kind, first, second, rise }
    }

    /// The segment the row at `index` says, or what is wrong with what was typed.
    pub fn segment(&self, index: usize) -> Result<Segment, String> {
        let row = &self.rows[index];
        let [first_label, second_label] = row.kind.fields();
        let read = |text: &str, label: &str| -> Result<f64, String> {
            text.trim().parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| format!("segment {}: `{}` isn't a number, the {label}", index + 1, text.trim()))
        };
        let rise = if row.rise.trim().is_empty() { 0.0 } else { read(&row.rise, "rise m")? };
        let first = read(&row.first, first_label)?;
        Ok(match row.kind {
            SegmentKind::Straight => Segment::Straight { length: first, rise },
            SegmentKind::Arc => Segment::Arc { radius: first, angle: read(&row.second, second_label)?, rise },
            SegmentKind::Transition if row.second.trim().eq_ignore_ascii_case("straight") => Segment::Transition { length: first, to: Bend::Straight, rise },
            SegmentKind::Transition => Segment::Transition { length: first, to: Bend::Radius(read(&row.second, "to radius m, or straight")?), rise },
            SegmentKind::Helix => Segment::Helix { radius: first, turns: read(&row.second, second_label)?, rise },
        })
    }

    /// Every row's segment, or what is wrong with the first that can't be read.
    pub fn segments(&self) -> Result<Vec<Segment>, String> {
        if self.rows.is_empty() {
            return Err("a path needs at least one segment: Add segment".to_string());
        }
        (0..self.rows.len()).map(|index| self.segment(index)).collect()
    }

    /// Makes the row at `index` another kind, keeping its first value and its rise, with a value
    /// to start from for the second: a quarter turn, straight, one turn. A new helix rises 1 m.
    pub fn set_kind(&mut self, index: usize, kind: SegmentKind) {
        let row = &mut self.rows[index];
        if row.kind == kind {
            return;
        }
        row.kind = kind;
        row.second = match kind {
            SegmentKind::Straight => String::new(),
            SegmentKind::Arc => "90".to_string(),
            SegmentKind::Transition => "straight".to_string(),
            SegmentKind::Helix => "1".to_string(),
        };
        if kind == SegmentKind::Helix && row.rise.trim().is_empty() {
            row.rise = "1".to_string();
        }
        self.refresh_text();
    }

    /// Adds a straight of 1 m after the last row.
    pub fn add(&mut self) {
        self.rows.push(PathRow { kind: SegmentKind::Straight, first: "1".into(), second: String::new(), rise: String::new() });
        self.refresh_text();
    }

    pub fn remove(&mut self, index: usize) {
        self.rows.remove(index);
        self.refresh_text();
    }

    /// Swaps the row at `index` with the one after it.
    pub fn swap_with_next(&mut self, index: usize) {
        if index + 1 < self.rows.len() {
            self.rows.swap(index, index + 1);
            self.refresh_text();
        }
    }

    /// Writes the short form from the rows, when they can all be read.
    pub fn refresh_text(&mut self) {
        if let Ok(path) = self.segments() {
            self.text = crabsim_model::path::short_form(&path);
            self.text_problem = None;
        }
    }

    /// Reads the short form typed into the rows, or keeps the rows and says what's wrong with it.
    pub fn read_text(&mut self) {
        match crabsim_model::path::read_short_form(&self.text) {
            Ok(path) => {
                self.rows = path.iter().map(|&segment| PathRows::row_of(segment)).collect();
                self.text_problem = None;
            }
            Err(problem) => self.text_problem = Some(problem),
        }
    }

    /// What is wrong with each row, given the conveyor's width and limits: its own values, then
    /// the limits it breaks, each in words.
    pub fn problems(&self, width: f64, min_radius: Option<f64>, max_incline: f64) -> Vec<Vec<String>> {
        let mut found = vec![Vec::new(); self.rows.len()];
        let segments: Vec<Option<Segment>> = (0..self.rows.len()).map(|index| self.segment(index).ok()).collect();
        let Some(path) = segments.iter().copied().collect::<Option<Vec<Segment>>>() else { return found };
        for problem in crabsim_model::path::value_problems(&path).into_iter().chain(crabsim_model::path::limit_problems(&path, width, min_radius, max_incline)) {
            found[problem.index].push(problem.message);
        }
        found
    }

    /// The path's worked-out figures, when every row can be read and is sound.
    pub fn figures(&self) -> Option<PathFigures> {
        let path = self.segments().ok()?;
        if !path.iter().all(|&segment| crabsim_model::path::sound(segment)) {
            return None;
        }
        let origin = crabsim_model::path::Pose { x: 0.0, y: 0.0, z: 0.0, heading_degrees: 0.0 };
        let laid = crabsim_model::path::Laid { origin, width: 0.0, direction: crabsim_model::Direction::Forward };
        let geometry = crabsim_model::path::geometry(&path, laid);
        Some(PathFigures {
            length: geometry.length,
            plan_length: geometry.plan_length,
            ahead: geometry.end.x,
            left: geometry.end.y,
            up: geometry.end.z,
            turned: geometry.end.heading_degrees,
            tightest_radius: geometry.tightest_radius,
            steepest_incline: geometry.steepest_incline_degrees,
        })
    }
}

/// One failure profile's fields: its name, the stream it keeps, and its availability and repair
/// time as a form of its own (`failure`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileForm {
    pub name: String,
    /// Its stream within the object: kept when it has one, its place in the list when it came
    /// without one, and new for one added in the window.
    pub stream: Option<u64>,
    /// What counts down to its next failure, as a model file names it.
    pub time_basis: String,
    pub form: Form,
}

/// The time bases, as a model file names them, with their labels in the window.
pub const TIME_BASES: [(&str, &str); 3] = [("simulation", "Simulation time"), ("working", "Working time"), ("processing", "Processing time")];

impl Form {
    /// Adds a failure profile, 95 % available with a constant repair of a minute, named so no
    /// other has its name, with a stream after every other's.
    pub fn add_profile(&mut self) {
        let Some(profiles) = self.profiles.as_mut() else { return };
        let taken = |name: &str| profiles.iter().any(|profile| profile.name == name);
        let name = if !taken("Failures") {
            "Failures".to_string()
        } else {
            (2..).map(|n| format!("Failures {n}")).find(|name| !taken(name)).expect("some number is free")
        };
        let stream = profiles.iter().enumerate().map(|(place, profile)| profile.stream.unwrap_or(place as u64) + 1).max().unwrap_or(0);
        let form = Form::new("failure", Some(&json!({ "availability": 0.95, "repair_time": { "constant": "00:01:00" } })));
        profiles.push(ProfileForm { name, stream: Some(stream), time_basis: "simulation".into(), form });
    }

    /// Takes the failure profile at `place` out.
    pub fn remove_profile(&mut self, place: usize) {
        if let Some(profiles) = self.profiles.as_mut().filter(|profiles| place < profiles.len()) {
            profiles.remove(place);
        }
    }

    fn failures(value: Option<&Value>) -> Form {
        // An older file's single object reads as one profile named "Failures".
        let list = match value {
            Some(Value::Array(list)) => list.clone(),
            Some(Value::Object(_)) => vec![value.cloned().expect("an object")],
            _ => Vec::new(),
        };
        let profiles = list
            .iter()
            .enumerate()
            .map(|(place, profile)| ProfileForm {
                name: profile["name"].as_str().unwrap_or("Failures").to_string(),
                stream: Some(profile["stream"].as_u64().unwrap_or(place as u64)),
                time_basis: profile["time_basis"].as_str().unwrap_or("simulation").to_string(),
                form: Form::new("failure", Some(profile)),
            })
            .collect();
        Form { attribute: "failures".into(), parts: Vec::new(), repair: None, between: None, distribution: None, options: &[], profiles: Some(profiles), choices: Vec::new(), choice_labels: Vec::new(), path: None, plan: None, exits: None, time_rules: None, hook: None, observer: None }
    }

    /// The profiles as a model file writes them, each with its stream. An empty list is none at
    /// all, even where a class gives some.
    fn failures_value(profiles: &[ProfileForm]) -> Result<Value, String> {
        let mut list = Vec::new();
        for (place, profile) in profiles.iter().enumerate() {
            let name = profile.name.trim();
            if name.is_empty() {
                return Err(format!("the {} failure profile needs a name", crate::attributes::ordinal(place + 1)));
            }
            if profiles[..place].iter().any(|earlier| earlier.name.trim() == name) {
                return Err(format!("two failure profiles are named \"{name}\": each needs its own name"));
            }
            let mut value = match profile.form.value()? {
                Value::Null => return Err(format!("\"{name}\" at 100 % never fails: remove it instead")),
                value => value,
            };
            let mut fields = Map::new();
            fields.insert("name".into(), json!(name));
            fields.insert("stream".into(), json!(profile.stream.unwrap_or(place as u64)));
            if profile.time_basis != "simulation" {
                fields.insert("time_basis".into(), json!(profile.time_basis));
            }
            for (key, field) in value.as_object_mut().into_iter().flat_map(std::mem::take) {
                fields.insert(key, field);
            }
            list.push(Value::Object(fields));
        }
        Ok(Value::Array(list))
    }
}

/// A booking point typed as a share of an MU's length from its front, or what is wrong with it.
fn booking_point(typed: &str) -> Result<f64, String> {
    share(&json!(typed))
        .or_else(|| typed.parse::<f64>().ok())
        .filter(|share| (0.0..=1.0).contains(share))
        .ok_or_else(|| format!("`{typed}` isn't a booking point: type a share of the MU's length from its front, 0 at the front to 1 at the rear"))
}

/// "1st", "2nd", "3rd", "4th" and so on.
pub fn ordinal(place: usize) -> String {
    let suffix = match (place % 10, place % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{place}{suffix}")
}

/// A Buffer's exit strategies, by name in a model file, with their labels in the window.
pub const EXIT_STRATEGIES: [(&str, &str); 2] = [("first_in_first_out", "First in, first out"), ("last_in_first_out", "Last in, first out")];

/// When a Station with capacity begins work, by name in a model file, with its label in the window.
pub const STARTS: [(&str, &str); 2] = [("individual", "Each MU on entry"), ("batch", "Batch, when full")];

/// What an interruption does to a Buffer's dwelling time, as a model file writes it, with its
/// label in the window.
pub const DWELLING_IN_A_STOP: [(&str, &str); 2] = [("false", "Runs on"), ("true", "Freezes")];

/// What a Conveyor does with the MUs behind one that stops: close up and stop while the rest move
/// on, or stop as a whole.
pub const ACCUMULATION: [(&str, &str); 2] = [("true", "Accumulating"), ("false", "Stops as a whole")];

/// Which way a Conveyor's MUs travel along its path, by name in a model file, with its label in
/// the window.
pub const DIRECTIONS: [(&str, &str); 2] = [("forward", "Forward"), ("backward", "Backward")];

/// What can be weighed, by name in a model file, with its label in the window.
pub const WEIGHABLE: [(&str, &str); 4] = [("process_time", "Process time"), ("interval", "Interval"), ("starting_mus", "Starting MUs"), ("capacity", "Capacity")];

/// A distribution strategy's choices (ADR 0016).
#[derive(Debug, Clone, PartialEq)]
pub struct DistributionChoice {
    /// When/then rules (ADR 0030), one a line, read first, the rest being their default. `None`
    /// for no rules.
    pub rules: Option<String>,
    /// Only the successors that reach the MU's destination (ADR 0025), chosen among by the rest.
    pub by_destination: bool,
    /// Weighted rather than round robin.
    pub weighted: bool,
    /// One of `WEIGHABLE`'s names.
    pub by: String,
    pub largest: bool,
    /// Ranked by the successor's own weight rather than its route onward.
    pub successor: bool,
    /// The model's Drains, and any other names the value counts, each ticked if it counts. None
    /// ticked counts every Drain.
    pub drains: Vec<(String, bool)>,
    /// A function of a code module deciding first (ADR 0029), the rest being its default. `None`
    /// for no code.
    pub code: Option<HookForm>,
    /// The functions and instances code is chosen from, given by `Form::for_attribute`.
    pub functions: Vec<CodeFunction>,
    pub objects: Vec<String>,
}

fn part(label: &'static str, text: impl Into<String>) -> Part {
    Part { label, text: text.into() }
}

/// A share as a file gives it, `"97%"` or, before format version 5, 0.97.
fn share(value: &Value) -> Option<f64> {
    read_number(&crabsim_model::Type::Share, value)
}

/// A number as a person types it, without a trailing `.0`.
fn number(x: f64) -> String {
    let rounded = (x * 1e6).round() / 1e6;
    format!("{rounded}")
}

/// An Indexing table's places as one line, each place's time from place 1, or `None` for a value
/// that isn't a list of places.
fn place_times(value: &Value) -> Option<String> {
    let Value::Array(places) = value else { return None };
    let all_places = !places.is_empty() && places.iter().all(|place| place.as_object().is_some_and(|fields| fields.len() == 1 && fields.contains_key("process_time")));
    all_places.then(|| places.iter().map(|place| place["process_time"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>().join(", "))
}

fn text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

impl Form {
    /// The fields for `attribute`, filled from its value as a model file writes it, if it has one.
    /// Failures without a value start at 100 % available with a constant repair time: one that
    /// never fails, until the availability is lowered.
    pub fn new(attribute: &str, value: Option<&Value>) -> Form {
        if attribute == "failures" {
            return Form::failures(value);
        }
        let mut between = None;
        let (parts, repair) = match attribute {
            "failure" => {
                let failures = value.cloned().unwrap_or_else(|| json!({ "availability": 1.0, "repair_time": { "constant": "00:01:00" } }));
                let availability = share(&failures["availability"]).map_or(String::new(), |a| number(a * 100.0));
                let (kind, first, second) = RepairKind::read(&failures["repair_time"]).unwrap_or((RepairKind::Constant, String::new(), String::new()));
                let [first_label, second_label] = kind.labels();
                // Its time between failures: a shape, exponential when left out, or given whole.
                let (shape, third, fourth) = match &failures["time_between_failures"] {
                    Value::String(shape) if shape == "constant" => (BetweenKind::Constant, String::new(), String::new()),
                    Value::Object(fields) if fields.get("erlang").is_some_and(|erlang| erlang.get("mean").is_none()) => {
                        (BetweenKind::Erlang, text_of(fields["erlang"].get("k")), String::new())
                    }
                    given @ Value::Object(_) => match RepairKind::read(given) {
                        Some((kind, third, fourth)) => (BetweenKind::Given(kind), third, fourth),
                        None => (BetweenKind::Exponential, String::new(), String::new()),
                    },
                    _ => (BetweenKind::Exponential, String::new(), String::new()),
                };
                between = Some(shape);
                let [third_label, fourth_label] = shape.labels();
                let available = if matches!(shape, BetweenKind::Given(_)) { "" } else { "available %" };
                (
                    vec![part(available, availability), part(first_label, first), part(second_label, second), part(third_label, third), part(fourth_label, fourth)],
                    Some(kind),
                )
            }
            "dimensions" => {
                let size = value.cloned().unwrap_or(Value::Null);
                let field = |key: &str| size.get(key).and_then(Value::as_f64).map_or(String::new(), number);
                let rotation = size.get("rotation_degrees").and_then(Value::as_f64).map_or_else(|| "0".to_string(), number);
                (vec![part("length", field("length")), part("width", field("width")), part("height", field("height")), part("rotation °", rotation)], None)
            }
            "exit_strategy" => (vec![part("", value.and_then(Value::as_str).unwrap_or(EXIT_STRATEGIES[0].0))], None),
            "start" => (vec![part("", value.and_then(Value::as_str).unwrap_or(STARTS[0].0))], None),
            "stop_freezes_dwelling" => (vec![part("", if value.and_then(Value::as_bool) == Some(true) { "true" } else { "false" })], None),
            "accumulating" => (vec![part("", if value.and_then(Value::as_bool) == Some(false) { "false" } else { "true" })], None),
            // Each may be left empty, taking the MU class's, and its own work plan has rows.
            "mu_values" => {
                let field = |key: &str| value.and_then(|values| values.get(key)).and_then(Value::as_f64).map_or(String::new(), number);
                (vec![part("length m", field("length")), part("width m", field("width")), part("booking point", value.and_then(|values| share(values.get("booking_point")?)).map_or(String::new(), number))], None)
            }
            // Rows of steps, or ticks per side, instead of parts.
            "work_plan" | "exits" => (Vec::new(), None),
            "direction" => (vec![part("", value.and_then(Value::as_str).unwrap_or(DIRECTIONS[0].0))], None),
            "booking_point" => (vec![part("", value.and_then(share).map_or(String::new(), number))], None),
            "length" | "width" | "speed" | "gap" | "min_radius" | "max_incline" => {
                (vec![part("", value.and_then(Value::as_f64).map_or(String::new(), number))], None)
            }
            // Rows of its segments instead of parts.
            "path" => (Vec::new(), None),
            // Each place's time from place 1, separated by commas.
            "places" => (vec![part("times from place 1", value.and_then(place_times).unwrap_or_default())], None),
            "load_place" | "unload_place" => (vec![part("", value.and_then(Value::as_u64).map_or(String::new(), |place| place.to_string()))], None),
            // The exit sides that turn MUs, separated by commas.
            "turns" => {
                let sides = value.and_then(Value::as_array).map(|sides| sides.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                (vec![part("exit sides", sides)], None)
            }
            _ => (vec![part("", text_of(value))], None),
        };
        let options: &[(&str, &str)] = match attribute {
            "exit_strategy" => &EXIT_STRATEGIES,
            "start" => &STARTS,
            "stop_freezes_dwelling" => &DWELLING_IN_A_STOP,
            "accumulating" => &ACCUMULATION,
            "direction" => &DIRECTIONS,
            _ => &[],
        };
        let path = (attribute == "path").then(|| PathRows::from_value(value));
        let plan = match attribute {
            "work_plan" => Some(PlanRows::from_value(value)),
            "mu_values" => Some(PlanRows::from_value(value.and_then(|values| values.get("work_plan")))),
            _ => None,
        };
        let exits = (attribute == "exits").then(|| ExitLists::from_value(value));
        // A process time by MU: its lines, and its own time as the field.
        let time_rules = (attribute == "process_time")
            .then(|| value.and_then(|value| value.get("rules")).and_then(Value::as_array).map(|lines| lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")))
            .flatten();
        let parts = if time_rules.is_some() { vec![part("", text_of(value.and_then(|value| value.get("default"))))] } else { parts };
        // A hook on entry or exit: its function and parameters instead of parts.
        let hook = matches!(attribute, "on_entry" | "on_exit").then(|| HookForm::hook(value));
        // An observer: its table of rows instead of parts, given by `Workspace::observe`.
        let observer = (attribute == "on_change").then(crate::observer::ObserverTable::default);
        let parts = if hook.is_some() || observer.is_some() { Vec::new() } else { parts };
        Form { attribute: attribute.to_string(), parts, repair, between, distribution: None, options, profiles: None, choices: Vec::new(), choice_labels: Vec::new(), path, plan, exits, time_rules, hook, observer }
    }

    /// The fields for `attribute`, whatever it is: state notes need the `states` the object can be
    /// in, and the rest the model's `names`: a distribution its Drains, an MU class its MU classes,
    /// a detour, a work plan's steps and exits the names a destination can be, to complete what is
    /// typed.
    pub fn for_attribute(attribute: &str, value: Option<&Value>, states: &[State], names: &Names) -> Form {
        match attribute {
            "state_notes" => Form::state_notes(states, value),
            "distribution" => {
                let mut form = Form::distribution(value, &names.drains);
                if let Some(choice) = form.distribution.as_mut() {
                    choice.functions = hook_functions(&names.functions);
                    choice.objects = names.instances.clone();
                    if let Some(code) = choice.code.as_mut() {
                        code.declare(&hook_functions(&names.functions), &names.instances);
                    }
                }
                form
            }
            "on_entry" | "on_exit" => {
                let mut form = Form::new(attribute, value);
                if let Some(hook) = form.hook.as_mut() {
                    hook.declare(&hook_functions(&names.functions), &names.instances);
                }
                form
            }
            "on_change" => {
                let mut form = Form::new(attribute, value);
                if let Some(observer) = form.observer.as_mut() {
                    observer.declare(&names.functions, &names.instances);
                }
                form
            }
            "mu_class" => Form { choices: names.mu_classes.to_vec(), choice_labels: names.mu_class_labels.to_vec(), ..Form::new(attribute, value) },
            // Each step's place is chosen from them.
            "work_plan" | "mu_values" => Form { choices: names.destinations.to_vec(), ..Form::new(attribute, value) },
            // Typed, completed from the names a destination can be.
            "detour" | "exits" => Form { choices: names.destinations.to_vec(), ..Form::new(attribute, value) },
            attribute => Form::new(attribute, value),
        }
    }

    /// How the choice `name` shows: its label, or the name itself without one.
    pub fn choice_label<'a>(&'a self, name: &'a str) -> &'a str {
        self.choices.iter().position(|choice| choice == name).and_then(|at| self.choice_labels.get(at)).map_or(name, String::as_str)
    }

    /// The choices of a distribution strategy, from its value as a model file writes it: round
    /// robin without one. The Drains to tick are the model's `drains`, then any other name the
    /// value counts, so saving again never drops one silently.
    pub fn distribution(value: Option<&Value>, drains: &[String]) -> Form {
        // Code comes first, and what follows is its default.
        let code = value.filter(|value| value.get("code").is_some()).map(HookForm::distribution);
        let value = if code.is_some() { value.and_then(|value| value.get("default")) } else { value };
        // Rules come first, and what follows is their default.
        let rules = value.and_then(|value| value.get("rules")).and_then(Value::as_array).map(|lines| lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"));
        let value = if rules.is_some() { value.and_then(|value| value.get("default")) } else { value };
        let by_destination = value.and_then(|value| value.get("by_destination"));
        // By destination, what then chooses is read as a strategy of its own.
        let value = by_destination.map_or(value, |by| by.get("then"));
        let weighted = value.and_then(|value| value.get("weighted"));
        let named: Vec<String> = weighted
            .and_then(|weighted| weighted.get("drains"))
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(|name| name.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        let mut ticks: Vec<(String, bool)> = drains.iter().map(|drain| (drain.clone(), named.contains(drain))).collect();
        ticks.extend(named.iter().filter(|name| !drains.contains(name)).map(|name| (name.clone(), true)));
        let field = |key: &str| weighted.and_then(|weighted| weighted.get(key)).and_then(Value::as_str);
        let choice = DistributionChoice {
            rules,
            by_destination: by_destination.is_some(),
            weighted: weighted.is_some(),
            by: field("by").unwrap_or("process_time").to_string(),
            largest: field("order") == Some("largest"),
            successor: field("rank") == Some("successor"),
            drains: ticks,
            code,
            functions: Vec::new(),
            objects: Vec::new(),
        };
        Form { attribute: "distribution".into(), parts: Vec::new(), repair: None, between: None, distribution: Some(choice), options: &[], profiles: None, choices: Vec::new(), choice_labels: Vec::new(), path: None, plan: None, exits: None, time_rules: None, hook: None, observer: None }
    }

    /// The fields for state notes: one per state the object can be in, labelled with the state and
    /// filled from `value`, the notes as a model file writes them.
    pub fn state_notes(states: &[State], value: Option<&Value>) -> Form {
        let parts = states
            .iter()
            .map(|state| part(state.label(), value.and_then(|notes| notes.get(state.name())).and_then(Value::as_str).unwrap_or_default()))
            .collect();
        Form { attribute: "state_notes".into(), parts, repair: None, between: None, distribution: None, options: &[], profiles: None, choices: Vec::new(), choice_labels: Vec::new(), path: None, plan: None, exits: None, time_rules: None, hook: None, observer: None }
    }

    /// The states a state notes form has a field for.
    fn states(&self) -> Vec<State> {
        self.parts.iter().filter_map(|part| State::ALL.into_iter().find(|state| state.label() == part.label)).collect()
    }

    /// Chooses how the time between failures is drawn, keeping what was typed. Given whole, it
    /// takes the place of the availability, whose field goes until a shape is chosen again.
    pub fn set_between(&mut self, kind: BetweenKind) {
        self.between = Some(kind);
        let [third, fourth] = kind.labels();
        self.parts[0].label = if matches!(kind, BetweenKind::Given(_)) { "" } else { "available %" };
        self.parts[3].label = third;
        self.parts[4].label = fourth;
    }

    /// Chooses how the repair time is spread, keeping what was typed.
    pub fn set_repair(&mut self, kind: RepairKind) {
        self.repair = Some(kind);
        let [first, second] = kind.labels();
        self.parts[1].label = first;
        self.parts[2].label = second;
    }

    /// The value as a model file writes it, or what is wrong with what was typed. `null` for
    /// failures at 100 % available: none at all.
    pub fn value(&self) -> Result<Value, String> {
        let text = |index: usize| self.parts[index].text.trim();
        let time = |index: usize| -> Result<Value, String> {
            parse_time(text(index))
                .map(|_| json!(text(index)))
                .ok_or_else(|| format!("`{}` isn't a time: type one such as 45s, 2min, 0:45 or 1:30:00", text(index)))
        };
        let float = |index: usize| -> Result<f64, String> {
            text(index).parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| format!("`{}` isn't a number", text(index)))
        };
        let whole = |index: usize| -> Result<u64, String> { text(index).parse::<u64>().map_err(|_| format!("`{}` isn't a whole number of 0 or more", text(index))) };
        match self.attribute.as_str() {
            "process_time" if self.time_rules.is_some() => {
                let lines: Vec<String> = self.time_rules.as_deref().unwrap_or_default().lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect();
                if lines.is_empty() {
                    return Err("write a line a row, such as `when class = Frame then 30s`, or untick Rules".to_string());
                }
                Ok(json!({ "rules": lines, "default": time(0)? }))
            }
            "interval" | "process_time" | "dwelling_time" | "switch_time" | "release_time" | "turn_time" | "load_time" | "unload_time" | "index_time" => time(0),
            "turns" => {
                let mut sides: Vec<&str> = Vec::new();
                for side in text(0).split(',').map(str::trim).filter(|side| !side.is_empty()) {
                    let Some(side) = ["front", "back", "left", "right"].into_iter().find(|name| name.eq_ignore_ascii_case(side)) else {
                        return Err(format!("`{side}` isn't a side: type front, back, left or right, separated by commas"));
                    };
                    if sides.contains(&side) {
                        return Err(format!("the {side} side is listed twice"));
                    }
                    sides.push(side);
                }
                Ok(json!(sides))
            }
            "places" => {
                let times: Vec<&str> = text(0).split(',').map(str::trim).collect();
                if times.iter().all(|time| time.is_empty()) {
                    return Err("type each place's time from place 1, separated by commas, such as 0, 40s, 0".to_string());
                }
                times
                    .iter()
                    .map(|time| parse_time(time).map(|_| json!({ "process_time": time })).ok_or_else(|| format!("`{time}` isn't a time: type each place's time, separated by commas, such as 0, 40s, 0")))
                    .collect::<Result<Vec<Value>, String>>()
                    .map(Value::Array)
            }
            "load_place" | "unload_place" => match text(0).parse::<u64>() {
                Ok(place) if place >= 1 => Ok(json!(place)),
                _ => Err(format!("`{}` isn't a place: type its number, from 1", text(0))),
            },
            "starting_mus" => whole(0).map(|n| json!(n)),
            // Automatic is no value at all, which a model file says by leaving it out.
            "histogram_bar_width" if text(0).is_empty() || text(0).eq_ignore_ascii_case("automatic") => Ok(Value::Null),
            "histogram_bar_width" => match text(0).parse::<u64>() {
                Ok(width) if width >= 1 => Ok(json!(width)),
                _ => Err(format!("`{}` isn't a bar width: type a whole number of MUs from 1, or leave it empty for automatic", text(0))),
            },
            // No limit is -1 or the word, and a model file writes the word.
            "capacity" if text(0) == "-1" || text(0).eq_ignore_ascii_case("unlimited") => Ok(json!("unlimited")),
            "capacity" => match text(0).parse::<u64>() {
                Ok(limit) if limit >= 1 => Ok(json!(limit)),
                _ => Err(format!("`{}` isn't a capacity: type a whole number from 1, or -1 for no limit", text(0))),
            },
            "failures" => Form::failures_value(self.profiles.as_deref().unwrap_or_default()),
            "failure" => {
                // A distribution of times from two fields, the first at `at`.
                let spread = |kind: RepairKind, at: usize| -> Result<Value, String> {
                    let spread = match kind {
                        RepairKind::Constant => time(at)?,
                        RepairKind::Uniform => json!({ "min": time(at)?, "max": time(at + 1)? }),
                        RepairKind::Normal => json!({ "mean": time(at)?, "std": time(at + 1)? }),
                        RepairKind::Erlang => json!({ "mean": time(at)?, "k": whole(at + 1)? }),
                        RepairKind::Exponential => json!({ "mean": time(at)? }),
                    };
                    let mut value = Map::new();
                    value.insert(kind.name().into(), spread);
                    Ok(Value::Object(value))
                };
                let repair = spread(self.repair.unwrap_or(RepairKind::Constant), 1)?;
                let between = match self.between.unwrap_or(BetweenKind::Exponential) {
                    // Given whole, it takes the place of the availability.
                    BetweenKind::Given(kind) => return Ok(json!({ "repair_time": repair, "time_between_failures": spread(kind, 3)? })),
                    BetweenKind::Exponential => None,
                    BetweenKind::Constant => Some(json!("constant")),
                    BetweenKind::Erlang => Some(json!({ "erlang": { "k": whole(3)? } })),
                };
                let percent = float(0)?;
                // 100 % available never fails, which a model file says by leaving failures out.
                if percent == 100.0 {
                    return Ok(Value::Null);
                }
                if percent <= 0.0 || percent > 100.0 {
                    return Err("available % has to be above 0, and 100 for one that never fails".into());
                }
                // Read as a share is, since dividing by 100 would make 99.9 a 99.90000000000001%.
                let availability = share(&json!(format!("{percent}%"))).ok_or("available % has to be a number")?;
                let mut value = json!({ "availability": share_written(availability), "repair_time": repair });
                if let Some(between) = between {
                    value["time_between_failures"] = between;
                }
                Ok(value)
            }
            "distribution" => {
                let by_destination = self.distribution.as_ref().is_some_and(|choice| choice.by_destination);
                let lines: Option<Vec<String>> = self.distribution.as_ref().and_then(|choice| choice.rules.as_ref()).map(|text| text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect());
                if lines.as_ref().is_some_and(Vec::is_empty) {
                    return Err("write a rule a line, such as `when class = Frame then to Line A`, or untick Rules".to_string());
                }
                let code = match self.distribution.as_ref().and_then(|choice| choice.code.as_ref()) {
                    Some(code) if !code.is_set() => return Err("choose the function that decides, or untick Code".to_string()),
                    Some(code) => Some((code.call()?, code.asked_on_entry.clone())),
                    None => None,
                };
                let wrap = |then: Value| {
                    let then = if by_destination { json!({ "by_destination": { "then": then } }) } else { then };
                    let then = match &lines {
                        Some(lines) if then == json!("round_robin") => json!({ "rules": lines }),
                        Some(lines) => json!({ "rules": lines, "default": then }),
                        None => then,
                    };
                    match &code {
                        Some((call, asked)) => {
                            let mut fields = Map::new();
                            fields.insert("code".into(), call.clone());
                            if then != json!("round_robin") {
                                fields.insert("default".into(), then);
                            }
                            if let Some(point) = asked {
                                fields.insert("asked_on_entry".into(), json!(point));
                            }
                            Value::Object(fields)
                        }
                        None => then,
                    }
                };
                let Some(choice) = self.distribution.as_ref().filter(|choice| choice.weighted) else {
                    return Ok(wrap(json!("round_robin")));
                };
                let mut weighted = Map::new();
                weighted.insert("by".into(), json!(choice.by));
                weighted.insert("order".into(), json!(if choice.largest { "largest" } else { "smallest" }));
                weighted.insert("rank".into(), json!(if choice.successor { "successor" } else { "route" }));
                let counted: Vec<&String> = choice.drains.iter().filter(|(_, ticked)| *ticked).map(|(name, _)| name).collect();
                if !counted.is_empty() {
                    weighted.insert("drains".into(), json!(counted));
                }
                Ok(wrap(json!({ "weighted": weighted })))
            }
            "state_notes" => {
                let mut notes = Map::new();
                for (state, part) in self.states().into_iter().zip(&self.parts) {
                    if !part.text.trim().is_empty() {
                        notes.insert(state.name().into(), json!(part.text.trim()));
                    }
                }
                Ok(Value::Object(notes))
            }
            "dimensions" => {
                let mut size = Map::new();
                for (index, key) in ["length", "width", "height"].into_iter().enumerate() {
                    size.insert(key.into(), json!(float(index)?));
                }
                let rotation = float(3)?;
                if rotation != 0.0 {
                    size.insert("rotation_degrees".into(), json!(rotation));
                }
                Ok(Value::Object(size))
            }
            "stop_freezes_dwelling" => Ok(json!(text(0) == "true")),
            "accumulating" => Ok(json!(text(0) != "false")),
            "length" | "width" => match float(0)? {
                metres if metres > 0.0 => Ok(json!(metres)),
                _ => Err(format!("`{}` isn't a {}: type metres above 0", text(0), self.attribute)),
            },
            "booking_point" => booking_point(text(0)).map(|share| json!(share_written(share))),
            "speed" => match float(0)? {
                speed if speed > 0.0 => Ok(json!(speed)),
                _ => Err(format!("`{}` isn't a speed: type metres per second above 0", text(0))),
            },
            "gap" => match float(0)? {
                gap if gap >= 0.0 => Ok(json!(gap)),
                _ => Err(format!("`{}` isn't a gap: type metres, 0 or more", text(0))),
            },
            // Whether the segments make a sound path is the model file's rules to say.
            "path" => match &self.path {
                Some(path) => path.segments().map(|path| crabsim_model::path::to_json(&path)),
                None => Err("a path has rows of segments".to_string()),
            },
            "direction" => Ok(json!(text(0))),
            // Unset is only the geometric limit, which a model file says by leaving it out.
            "min_radius" if text(0).is_empty() => Ok(Value::Null),
            "min_radius" => match float(0)? {
                metres if metres > 0.0 => Ok(json!(metres)),
                _ => Err(format!("`{}` isn't a radius: type metres above 0, or leave it empty for no limit but half the width", text(0))),
            },
            "max_incline" => match float(0)? {
                degrees if degrees > 0.0 && degrees < 90.0 => Ok(json!(degrees)),
                _ => Err(format!("`{}` isn't an incline: type degrees above 0 and below 90", text(0))),
            },
            // None of them is no values of its own at all, which a model file says by leaving it out.
            "mu_values" => {
                let mut values = Map::new();
                for (index, key) in ["length", "width"].into_iter().enumerate() {
                    if !text(index).is_empty() {
                        match float(index)? {
                            metres if metres > 0.0 => values.insert(key.into(), json!(metres)),
                            _ => return Err(format!("`{}` isn't a {key}: type metres above 0, or leave it empty for the MU class's", text(index))),
                        };
                    }
                }
                if !text(2).is_empty() {
                    values.insert("booking_point".into(), json!(share_written(booking_point(text(2))?)));
                }
                // No steps of its own takes the MU class's plan.
                if let Some(plan) = self.plan.as_ref().filter(|plan| !plan.rows.is_empty()) {
                    values.insert("work_plan".into(), plan.value()?);
                }
                Ok(if values.is_empty() { Value::Null } else { Value::Object(values) })
            }
            "work_plan" => self.plan.as_ref().map_or(Ok(json!([])), PlanRows::value),
            "on_entry" | "on_exit" => self.hook.as_ref().map_or(Ok(Value::Null), HookForm::hook_value),
            // Its rows apply one at a time, never as a whole (`observer::TableRow::apply`).
            "on_change" => Err("Each row of On change is applied on its own.".into()),
            "exits" => Ok(self.exits.as_ref().map_or(json!({}), ExitLists::value)),
            // None is no detour, which a model file says by leaving it out.
            "detour" if text(0).is_empty() => Ok(Value::Null),
            _ => Ok(json!(text(0))),
        }
    }

    /// Takes over what was `typed` into this attribute's fields and waits to be applied, its value
    /// in the model file having stayed `value`, keeping what these fields offer to choose from.
    pub fn keep_typed(&mut self, typed: Form, value: Option<&Value>) {
        if typed.matches(value) {
            // A path's short form that can't be read, and a name typed to add to an exit's list,
            // are in their fields still, though nothing waits to be applied.
            if let (Some(path), Some(typed)) = (self.path.as_mut(), typed.path) {
                (path.text, path.text_problem) = (typed.text, typed.text_problem);
            }
            if let (Some(exits), Some(typed)) = (self.exits.as_mut(), typed.exits) {
                exits.typed = typed.typed;
            }
            return;
        }
        // An object given a class of another kind has other states to note.
        if self.attribute == "state_notes" && !self.parts.iter().map(|part| part.label).eq(typed.parts.iter().map(|part| part.label)) {
            return;
        }
        let fresh = std::mem::replace(self, typed);
        self.choices = fresh.choices;
        self.choice_labels = fresh.choice_labels;
        if let (Some(hook), Some(fresh)) = (self.hook.as_mut(), &fresh.hook) {
            hook.declare(&fresh.functions, &fresh.objects);
        }
        if let (Some(choice), Some(fresh)) = (self.distribution.as_mut(), fresh.distribution) {
            if let Some(code) = choice.code.as_mut() {
                code.declare(&fresh.functions, &fresh.objects);
            }
            choice.functions = fresh.functions;
            choice.objects = fresh.objects;
            // The Drains to tick are the model's now, each ticked as it was.
            let ticked = std::mem::take(&mut choice.drains);
            choice.drains = fresh.drains;
            for (name, on) in ticked {
                match choice.drains.iter_mut().find(|(drain, _)| *drain == name) {
                    Some(drain) => drain.1 = on,
                    None if on => choice.drains.push((name, on)),
                    None => {}
                }
            }
        }
    }

    /// What is typed into the fields in a few words, or as much of it as was typed where it can't
    /// be read.
    pub fn typed_words(&self) -> String {
        match self.value() {
            Ok(value) => summary(&value),
            Err(_) => {
                let rules = self.time_rules.iter().chain(self.distribution.iter().filter_map(|choice| choice.rules.as_ref()));
                let parts = self.parts.iter().map(|part| &part.text);
                rules.chain(parts).flat_map(|text| text.lines()).map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(", ")
            }
        }
    }

    /// Whether the fields hold what `value` would give, so nothing waits to be applied.
    pub fn matches(&self, value: Option<&Value>) -> bool {
        // A path matches by its rows: the short form typed and not read yet changes nothing.
        if let Some(path) = &self.path {
            return Some(&path.rows) == Form::new(&self.attribute, value).path.as_ref().map(|path| &path.rows);
        }
        if self.attribute == "state_notes" {
            return *self == Form::state_notes(&self.states(), value);
        }
        if self.attribute == "distribution" {
            // Round robin set nowhere is round robin all the same.
            // The Drains counted are a set, whatever order the file lists them in.
            let sorted = |mut value: Value| {
                for at in ["/weighted/drains", "/by_destination/then/weighted/drains"] {
                    if let Some(Value::Array(names)) = value.pointer_mut(at) {
                        names.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                    }
                }
                value
            };
            let given = value.cloned().unwrap_or_else(|| json!("round_robin"));
            let given = Form::distribution(Some(&given), &[]).value().unwrap_or_default();
            return self.value().ok().map(sorted).map(loosely) == Some(loosely(sorted(given)));
        }
        if let Some(hook) = &self.hook {
            return hook.matches_hook(value);
        }
        // Its rows say on their own what waits (`observer::TableRow::waiting`).
        if self.observer.is_some() {
            return true;
        }
        if self.attribute == "exits" {
            // Each side's names are a set, and a side listing none lists nothing.
            let sorted = |value: Value| -> Value {
                let mut exits = Map::new();
                for (side, names) in value.as_object().into_iter().flatten() {
                    let mut names: Vec<&str> = names.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    names.sort_unstable();
                    if !names.is_empty() {
                        exits.insert(side.clone(), json!(names));
                    }
                }
                Value::Object(exits)
            };
            return self.value().ok().map(sorted) == Some(sorted(value.cloned().unwrap_or_else(|| json!({}))));
        }
        if self.attribute == "failures" {
            // Compared as the file would have them, each with its stream.
            let given = Form::new("failures", value);
            return self.value().ok() == given.value().ok() && self.value().is_ok();
        }
        // A booking point typed as `50%` is the 0.5 the field shows.
        if ["booking_point", "mu_values"].contains(&self.attribute.as_str())
            && let Ok(typed) = self.value()
            && Form::new(&self.attribute, value).value().map(loosely) == Ok(loosely(typed))
        {
            return true;
        }
        // The names offered aren't part of the value.
        *self == Form { choices: self.choices.clone(), choice_labels: self.choice_labels.clone(), ..Form::new(&self.attribute, value) }
    }
}

/// A hook function a code module in the models folder declares (spec issue 156, PR 4b), as
/// `get_code` gives it: `<module>.<function>`, and its parameters, each a name and a type (`int`,
/// `float`, `bool`, `time`, `object` or `text`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CodeFunction {
    pub function: String,
    /// The parameters `with` gives, a `Change<T>` aside.
    pub parameters: Vec<(String, String)>,
    /// For a function an observer's row can call (ADR 0038 amended): the `Change<T>` it takes,
    /// such as `Change<Bool>`, as `get_code` gives it.
    pub observes: Option<String>,
}

impl CodeFunction {
    /// Reads one of `get_code`'s functions, its parameters written `name: type`, leaving out a
    /// `Change<T>`, which an observer's call gives rather than its `with`.
    pub fn from_listed(function: &str, parameters: &[String]) -> CodeFunction {
        let parameters = parameters
            .iter()
            .map(|parameter| match parameter.split_once(':') {
                Some((name, ty)) => (name.trim().to_string(), ty.trim().to_string()),
                None => (parameter.trim().to_string(), String::new()),
            })
            .filter(|(_, ty)| !ty.starts_with("Change<"))
            .collect();
        CodeFunction { function: function.to_string(), parameters, observes: None }
    }

    /// The same, for a function that takes `observes`, a `Change<T>`.
    pub fn observing(self, observes: Option<&str>) -> CodeFunction {
        CodeFunction { observes: observes.map(str::to_owned), ..self }
    }
}

/// The functions a hook on entry or exit or a distribution can call: those taking no change,
/// which only an observer's row gives.
pub fn hook_functions(functions: &[CodeFunction]) -> Vec<CodeFunction> {
    functions.iter().filter(|function| function.observes.is_none()).cloned().collect()
}

/// One parameter of a hook's function as a field: its name, its type, empty when the function
/// isn't known (its module missing, or the parameter not declared), and its value as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct HookParameter {
    pub name: String,
    pub ty: String,
    pub text: String,
    /// The value the file gave it, which an untyped field saves as it was while left as shown.
    pub given: Option<Value>,
}

/// The fields of a call of code (ADR 0029): the function, chosen from the modules' functions, a
/// field per parameter it declares, and for a hook on entry or exit its trigger points, for a
/// distribution the moment it is asked.
#[derive(Debug, Clone, PartialEq)]
pub struct HookForm {
    /// `<module>.<function>`, empty for none.
    pub function: String,
    pub parameters: Vec<HookParameter>,
    /// On entry or exit: called as the MU's front, booking point and rear cross. `None` for a
    /// distribution.
    pub at: Option<[bool; 3]>,
    /// A distribution: asked when the MU wants to leave (`None`), or as it enters, at one of
    /// `TRIGGER_POINTS`' names.
    pub asked_on_entry: Option<String>,
    /// The functions the models folder's modules declare, which the function is chosen from.
    pub functions: Vec<CodeFunction>,
    /// The model's instances, which a parameter of type object names.
    pub objects: Vec<String>,
    /// Whether none can be chosen, taking the code off: a hook's or an observer's, never a
    /// distribution's, whose Code tick does that.
    pub optional: bool,
}

/// Trigger points as a model file names them, with their labels.
pub const TRIGGER_POINTS: [(&str, &str); 3] = [("front", "Front"), ("booking_point", "Booking point"), ("rear", "Rear")];

/// A parameter's value from a file as its field shows it.
fn parameter_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Numbers compared as numbers, so `1` and `1.0` are the same value.
pub(crate) fn loosely(value: Value) -> Value {
    match value {
        Value::Number(number) => number.as_f64().map_or(Value::Number(number), |x| json!(x)),
        Value::Array(items) => Value::Array(items.into_iter().map(loosely).collect()),
        Value::Object(fields) => Value::Object(fields.into_iter().map(|(key, value)| (key, loosely(value))).collect()),
        other => other,
    }
}

impl HookForm {
    /// The fields of a call, `{"function": …, "with": {…}}`, or of none.
    fn of_call(call: Option<&Value>, at: Option<[bool; 3]>) -> HookForm {
        let function = call.and_then(|call| call.get("function")).and_then(Value::as_str).unwrap_or_default().to_string();
        let parameters = call
            .and_then(|call| call.get("with"))
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(name, value)| HookParameter { name: name.clone(), ty: String::new(), text: parameter_text(value), given: Some(value.clone()) })
            .collect();
        HookForm { function, parameters, at, asked_on_entry: None, functions: Vec::new(), objects: Vec::new(), optional: at.is_some() }
    }

    /// The fields of a hook on entry or exit, `{"code": {…}, "at": [...]}`, or of none.
    pub fn hook(value: Option<&Value>) -> HookForm {
        let points: Option<Vec<&str>> = value.and_then(|value| value.get("at")).and_then(Value::as_array).map(|points| points.iter().filter_map(Value::as_str).collect());
        let at = match points {
            Some(points) => TRIGGER_POINTS.map(|(name, _)| points.contains(&name)),
            None => [false, true, false],
        };
        HookForm::of_call(value.and_then(|value| value.get("code")), Some(at))
    }

    /// The fields of an observer's call (ADR 0038), `{"function": …, "with": {…}}`, or of none,
    /// which has no trigger points.
    pub fn observer(call: Option<&Value>) -> HookForm {
        HookForm { optional: true, ..HookForm::of_call(call, None) }
    }

    /// The fields of a distribution by code, `{"code": {…}, "asked_on_entry": …}`.
    pub fn distribution(value: &Value) -> HookForm {
        let mut form = HookForm::of_call(value.get("code"), None);
        form.asked_on_entry = value.get("asked_on_entry").and_then(Value::as_str).map(str::to_owned);
        form
    }

    /// Gives the functions to choose from, typing the parameters the chosen one declares: a field
    /// for each, in its order, filled from what the file gave, and after them any the file gives
    /// that it doesn't declare, kept so nothing is dropped silently.
    pub fn declare(&mut self, functions: &[CodeFunction], objects: &[String]) {
        self.functions = functions.to_vec();
        self.objects = objects.to_vec();
        let function = self.function.clone();
        self.choose(&function);
    }

    /// Chooses the function, empty for none, keeping what was typed for parameters of the same
    /// name.
    pub fn choose(&mut self, function: &str) {
        self.function = function.to_string();
        let Some(declared) = self.functions.iter().find(|known| known.function == function) else {
            return;
        };
        let mut before = std::mem::take(&mut self.parameters);
        for (name, ty) in &declared.parameters {
            let (text, given) = match before.iter().position(|parameter| parameter.name == *name) {
                Some(place) => {
                    let parameter = before.remove(place);
                    (parameter.text, parameter.given)
                }
                None => (String::new(), None),
            };
            self.parameters.push(HookParameter { name: name.clone(), ty: ty.clone(), text, given });
        }
        // Undeclared ones the file gave stay, untyped, for Validate to name.
        self.parameters.extend(before.into_iter().filter(|parameter| parameter.given.is_some()).map(|parameter| HookParameter { ty: String::new(), ..parameter }));
    }

    /// Whether a function is chosen.
    pub fn is_set(&self) -> bool {
        !self.function.trim().is_empty()
    }

    /// The call as a model file writes it, `{"function": …, "with": {…}}`, or what is wrong with
    /// a parameter's value.
    pub fn call(&self) -> Result<Value, String> {
        let mut with = Map::new();
        for parameter in &self.parameters {
            let text = parameter.text.trim();
            let name = &parameter.name;
            let value = match parameter.ty.as_str() {
                _ if text.is_empty() => return Err(format!("give `{name}` a value")),
                "int" => text.parse::<i64>().map(|n| json!(n)).map_err(|_| format!("`{name}` takes a whole number, not `{text}`"))?,
                "float" => text.parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| json!(x)).ok_or_else(|| format!("`{name}` takes a number, not `{text}`"))?,
                "bool" => match text {
                    "true" | "yes" => json!(true),
                    "false" | "no" => json!(false),
                    _ => return Err(format!("`{name}` takes true or false, not `{text}`")),
                },
                "time" => parse_time(text).map(|_| json!(text)).ok_or_else(|| format!("`{name}` takes a time, such as 45s, 2min or 1:30, not `{text}`"))?,
                "object" | "text" => json!(text),
                // Not declared: as the file gave it while left as shown, else read as it looks.
                _ => match &parameter.given {
                    Some(given) if parameter_text(given) == parameter.text => given.clone(),
                    _ => serde_json::from_str::<Value>(text).ok().filter(|value| !value.is_object() && !value.is_array()).unwrap_or_else(|| json!(text)),
                },
            };
            with.insert(name.clone(), value);
        }
        let mut call = Map::new();
        call.insert("function".into(), json!(self.function.trim()));
        if !with.is_empty() {
            call.insert("with".into(), Value::Object(with));
        }
        Ok(Value::Object(call))
    }

    /// A hook on entry or exit as a model file writes it, `null` for none, its trigger points
    /// left out when only the booking point, as the file writes it.
    pub fn hook_value(&self) -> Result<Value, String> {
        if !self.is_set() {
            return Ok(Value::Null);
        }
        let mut hook = Map::new();
        hook.insert("code".into(), self.call()?);
        let at = self.at.unwrap_or([false, true, false]);
        if !at.contains(&true) {
            return Err("tick at least one trigger point".to_string());
        }
        if at != [false, true, false] {
            let points: Vec<&str> = TRIGGER_POINTS.iter().zip(at).filter(|(_, ticked)| *ticked).map(|((name, _), _)| *name).collect();
            hook.insert("at".into(), json!(points));
        }
        Ok(Value::Object(hook))
    }

    /// Whether the fields hold what `value`, a hook as the file has it, would give.
    pub fn matches_hook(&self, value: Option<&Value>) -> bool {
        let given = value.filter(|value| !value.is_null()).cloned().unwrap_or(Value::Null);
        let given = HookForm::hook(Some(&given)).hook_value().map(loosely);
        let given = if value.is_none_or(Value::is_null) { Ok(Value::Null) } else { given };
        self.hook_value().map(loosely).ok() == given.ok()
    }
}
