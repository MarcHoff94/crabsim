//! The inspector's fields for an instance's attributes: a model file's value as text to edit, and
//! the text back as the value a model file writes, checked as far as the field can say. Whatever
//! the field lets through, the model file's own rules check when a change operation saves it. Plain
//! Rust with no egui types, so it is tested without a window. See spec issue 63.

use crate::entry_rows::{nothing_given, EntryRows, Of, OwnField};
use crate::pick::Entries;
use crate::rule_rows::{Gives, RuleRows};
use crate::table_lookup::{LookupForm, Offers};
use crate::value_types::{self, number, type_label, Part, TypeLabel};
use crabsim::time::parse_time;
use crabsim::Side;
use crabsim_model::crabsim_code::Gives as GivesBack;
use crabsim_model::types::read_number;
use crabsim_model::{Attribute, Bend, CodeUse, Segment, State, Type, Way, BUILT_IN_MU_CLASS};
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// A model file's value as one short line, such as "2 × 1.5 × 1.5 m" or "availability 95%, repair_time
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
            line += &format!(", at {}", points.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
        }
        if let Some(point) = value.get("asked_on_entry").and_then(Value::as_str) {
            line += &format!(", asked on entry at {point}");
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
    if let Some(lookup) = value.get("table").and_then(Value::as_str) {
        return format!("from {lookup}; else its own {}", value.get("default").map(text).unwrap_or_default());
    }
    if let Some(weighted) = value.get("weighted") {
        let by = weighted["by"].as_str().unwrap_or("?");
        let order = if weighted["order"] == "largest" { "largest" } else { "smallest" };
        let what = if weighted["rank"] == "successor" { "successor" } else { "route" };
        let drains = weighted["drains"].as_array().map_or(String::new(), |names| {
            format!(", to {}", names.iter().map(&text).collect::<Vec<_>>().join(", "))
        });
        return format!("weighted: {what} by {by}, {order} first{drains}");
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
        let repair = spread("repair_time", repair);
        let between = fields.get("time_between_failures");
        if let Some(availability) = fields.get("availability").and_then(share) {
            let shape = match between {
                Some(Value::String(shape)) if shape == "constant" => ", time_between_failures constant".to_string(),
                Some(shape) if shape.pointer("/erlang/k").is_some() => format!(", time_between_failures erlang, k {}", number(&shape["erlang"]["k"])),
                _ => String::new(),
            };
            return format!("availability {}%, {repair}{shape}", (availability * 1000.0).round() / 10.0);
        }
        if let Some(given) = between {
            return format!("{}, {repair}", spread("time_between_failures", given));
        }
    }
    // How many MUs an MU carries, along its length, across it and up.
    if let (Some(x), Some(y), Some(z)) = (fields.get("x"), fields.get("y"), fields.get("z")) {
        return format!("{x} × {y} × {z}");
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

/// A Source's own MU values on one line, each as the model file names it.
pub fn mu_values_summary(value: &Value) -> String {
    let Some(fields) = value.as_object() else { return summary(value) };
    let said = |(name, value): (&String, &Value)| match (name.as_str(), value) {
        ("length" | "width", value) => format!("{name} {} m", value_types::shown(&Type::Length, value)),
        ("work_plan", Value::Array(steps)) => format!("{name} {}", if steps.is_empty() { "none".to_string() } else { work_plan_summary(steps) }),
        (_, value) if *value == from_sequence() => format!("{name} {FROM_SEQUENCE}"),
        (_, value) => format!("{name} {}", summary(value)),
    };
    // The lengths, the booking point and the plan as the file has them, then the class's own.
    let known = ["length", "width", "booking_point", "work_plan"];
    let order = known.iter().filter_map(|name| fields.get_key_value(*name)).chain(fields.iter().filter(|(name, _)| !known.contains(&name.as_str())));
    order.map(said).collect::<Vec<_>>().join(", ")
}

/// What a Source counts, each MU one more than the one before, as a field says it.
pub const FROM_SEQUENCE: &str = "from sequence";

/// The same as a model file writes it.
fn from_sequence() -> Value {
    json!({ "from": "sequence" })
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
    /// The most steps said: a plan of thousands is a line's length and a frame's time.
    const STEPS_SAID: usize = 20;
    let mut line = steps
        .iter()
        .take(STEPS_SAID)
        .map(|step| {
            let at = step["at"].as_str().unwrap_or("?");
            match step.get("process_time").and_then(Value::as_str) {
                Some(time) => format!("{at} {time}"),
                None => at.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if steps.len() > STEPS_SAID {
        line += &format!(" and {} more", steps.len() - STEPS_SAID);
    }
    line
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

    /// Its fields, each with its name in a model file and its type, an empty name for none.
    fn fields(self) -> [(&'static str, Type); 2] {
        match self {
            RepairKind::Constant => [("time", Type::Time), ("", Type::Time)],
            RepairKind::Uniform => [("min", Type::Time), ("max", Type::Time)],
            RepairKind::Normal => [("mean", Type::Time), ("std", Type::Time)],
            RepairKind::Erlang => [("mean", Type::Time), ("k", Type::Int)],
            RepairKind::Exponential => [("mean", Type::Time), ("", Type::Time)],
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

    /// Its two fields after the repair time's.
    fn fields(self) -> [(&'static str, Type); 2] {
        match self {
            BetweenKind::Exponential | BetweenKind::Constant => [("", Type::Time), ("", Type::Time)],
            BetweenKind::Erlang => [("k", Type::Int), ("", Type::Time)],
            BetweenKind::Given(kind) => kind.fields(),
        }
    }
}

/// The fields for one attribute, as the inspector shows them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Form {
    pub attribute: String,
    /// Its type, shown beside its name.
    pub label: TypeLabel,
    pub parts: Vec<Part>,
    /// For failures: how the repair time is spread.
    pub repair: Option<RepairKind>,
    /// For failures: how the time between failures is drawn.
    pub between: Option<BetweenKind>,
    /// For a distribution strategy: its choices, which aren't text.
    pub distribution: Option<DistributionChoice>,
    /// For failures: each named profile, in the object's order.
    pub profiles: Option<Vec<ProfileForm>>,
    /// For a work plan and exits: the names a destination can be.
    pub choices: Entries,
    /// For a conveyor's path: its segments as rows of fields.
    pub path: Option<PathRows>,
    /// For a work plan, or a Source's own MU values: its steps as rows of fields.
    pub plan: Option<PlanRows>,
    /// For a cross conveyor's exits: each side's destinations.
    pub exits: Option<ExitLists>,
    /// For a list of entries, such as an Assembly station's parts: each with its fields.
    pub entries: Option<EntryRows>,
    /// For a Station's process time by MU (ADR 0030): its when/then lines, the first part being
    /// its own time. `None` for one time for every MU.
    pub time_rules: Option<RuleRows>,
    /// For a Station's process time by code (ADR 0044): the function that gives each MU's, the
    /// first part being its own time. `None` for no code, and never beside lines.
    pub time_code: Option<HookForm>,
    /// For a Station's process time from a table (ADR 0044): the cell that gives it, the first part
    /// being its own time. Never beside lines or code.
    pub time_table: Option<LookupForm>,
    /// What a lookup's fields offer.
    lookups: Offers,
    /// The function a process time by code starts with: none chosen, those that fit offered.
    new_code: HookForm,
    /// What gave the process time before another way was chosen, for choosing it again.
    aside: Aside,
    /// For a hook on entry or exit (ADR 0029): its function, parameters and trigger points.
    pub hook: Option<HookForm>,
    /// For an observer (ADR 0038 amended): its table, each row changed on its own.
    pub observer: Option<crate::observer::ObserverTable>,
    /// The MU classes a when/then line of a process time or distribution is for.
    pub mu_classes: Entries,
    /// What decides it in place of a value of its own, as a Source's orders do what it makes.
    pub decided: Option<&'static str>,
    /// What to say under its name of how another attribute bears on it.
    pub says: Option<&'static str>,
    /// Whether that attribute leaves it nothing to give, so that it has no fields.
    pub shut: bool,
    /// The texts as read, which wait for nothing.
    read: Texts,
}

/// Everything typed into a form's plain fields.
#[derive(Debug, Clone, PartialEq, Default)]
struct Texts {
    parts: Vec<String>,
    entries: Vec<Vec<String>>,
    time_rules: Option<RuleRows>,
    time_code: Option<HookForm>,
    time_table: Option<LookupForm>,
}

/// What a value was given by before the user chose another way, so that choosing the first again
/// brings it back as it was. Nothing of it is saved.
#[derive(Debug, Clone, PartialEq, Default)]
struct Aside {
    rules: Option<RuleRows>,
    code: Option<HookForm>,
    table: Option<LookupForm>,
}

/// How a value is given, as its "given by" menu says it (ADR 0044).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GivenBy {
    /// One value for every MU.
    Value,
    /// One of crabsim's own strategies.
    Strategy,
    Lines,
    /// A cell of a table.
    Table,
    Function,
}

impl GivenBy {
    /// The ways an attribute has, a value or a strategy first. Only one for an attribute that is
    /// always a value.
    pub fn of(ways: &[Way]) -> Vec<GivenBy> {
        let first = if ways.contains(&Way::Strategy) { GivenBy::Strategy } else { GivenBy::Value };
        let more = ways.iter().filter_map(|way| match way {
            Way::Lines => Some(GivenBy::Lines),
            Way::Table => Some(GivenBy::Table),
            Way::Function => Some(GivenBy::Function),
            Way::Strategy => None,
        });
        std::iter::once(first).chain(more).collect()
    }

    pub fn words(self) -> &'static str {
        match self {
            GivenBy::Value => "a value",
            GivenBy::Strategy => "a strategy",
            GivenBy::Lines => "when/then lines",
            GivenBy::Table => "a table",
            GivenBy::Function => "a function",
        }
    }

    /// What that means, for a hover, for `attribute`.
    pub fn about(self, attribute: &str) -> &'static str {
        match (self, attribute) {
            (GivenBy::Value, _) => "The same for every MU",
            (GivenBy::Strategy, _) => "One of crabsim's own: each successor in turn, by destination, or the best by a weight",
            (GivenBy::Lines, "process_time") => "A time for each MU class, or by any when/then line, the first that holds giving it. A work plan step's own time wins",
            (GivenBy::Lines, _) => "Where each MU class goes, or any when/then line, the first that holds deciding",
            (GivenBy::Table, _) => "A cell of a table, such as the one in this object's column and the row of the MU's class. A work plan step's own time wins",
            (GivenBy::Function, "process_time") => "A function of a code module gives each MU's time as its work begins. A work plan step's own time wins",
            (GivenBy::Function, _) => "A function of a code module decides where each MU goes: a successor, hold it, or what is chosen below",
        }
    }
}

/// The names of the open model that forms offer to choose from, and what an object's or class's
/// fields depend on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Names {
    /// The built-in class of the object or class the forms are for, which some types go by.
    pub built_in: String,
    /// Its Drains, which a weighted distribution counts.
    pub drains: Vec<String>,
    /// Its MU classes, which a Source makes, each shown by its own name or as much of its path as
    /// tells it apart (`libraries::names_apart`).
    pub mu_classes: Entries,
    /// Every name a destination can be (ADR 0025): its object classes, then its instances.
    pub destinations: Entries,
    /// The hook functions the models folder's code modules declare (spec issue 156, PR 4b).
    pub functions: Vec<CodeFunction>,
    /// Its instances, which a code parameter of type Object names.
    pub instances: Entries,
    /// What the object the forms are for passes MUs to; for a class, every instance.
    pub successors: Entries,
    /// The model's order lists, which a Source works off, each with how many orders it has.
    pub order_lists: Entries,
    /// The order list the Source the forms are for works off, whose orders say what it makes and how
    /// many.
    pub orders: Option<String>,
    /// The attributes of the MUs the Source the forms are for makes, of every class its orders can be
    /// of.
    pub mu_attributes: Vec<OwnField>,
    /// The attributes of one's own the object or class the forms are for has (ADR 0044), but for
    /// those a class declares itself, whose rows hold their values.
    pub own: Arc<Vec<OwnField>>,
    /// Every attribute an MU of the model has.
    pub known_attributes: Arc<Vec<OwnField>>,
    /// The model's own enums, each with its words.
    pub enums: Arc<Vec<(String, Entries)>>,
    /// The model's object classes, each with its objects.
    pub object_classes: Arc<Vec<(String, Entries)>>,
    /// The tables a process time can be read from: the model's, then those in attributes of the
    /// object or class the forms are for.
    pub tables: Arc<Vec<crate::table_lookup::Readable>>,
}

impl Names {
    /// What the fields of a lookup offer.
    fn lookups(&self) -> Offers {
        Offers { tables: self.tables.clone(), of_mus: self.known_attributes.clone() }
    }
}

/// One step of a work plan: where, and its process time as typed, empty for the Station's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanRow {
    pub at: String,
    pub time: String,
}

impl PlanRow {
    /// A step as a model file writes it.
    fn read(step: &Value) -> PlanRow {
        PlanRow { at: text_of(step.get("at")), time: short_time(&text_of(step.get("process_time"))) }
    }
}

/// A work plan as rows of fields, one per step (spec issue 148). A plan may have thousands of
/// steps, so whether anything waits in it and what is wrong with it are worked out once after a
/// change (`look`), not every frame.
#[derive(Debug, Clone, Default)]
pub struct PlanRows {
    rows: Vec<PlanRow>,
    /// Counts the changes made to the rows since they were read, 0 for none.
    changes: u64,
    looked: Option<Looked>,
}

/// What `PlanRows::look` found after a number of changes.
#[derive(Debug, Clone)]
struct Looked {
    changes: u64,
    same: bool,
    problem: Option<String>,
}

impl PartialEq for PlanRows {
    fn eq(&self, other: &PlanRows) -> bool {
        self.rows == other.rows
    }
}

impl PlanRows {
    /// The rows of a work plan as a model file writes it: none without one.
    pub fn from_value(value: Option<&Value>) -> PlanRows {
        let rows = value.and_then(Value::as_array).into_iter().flatten().map(PlanRow::read).collect();
        PlanRows { rows, changes: 0, looked: None }
    }

    pub fn rows(&self) -> &[PlanRow] {
        &self.rows
    }

    /// The step at `index`, to change it.
    pub fn row_mut(&mut self, index: usize) -> &mut PlanRow {
        self.changes += 1;
        &mut self.rows[index]
    }

    /// Sets the step at `index`, counting as a change only when it is one.
    pub fn set(&mut self, index: usize, row: PlanRow) {
        if self.rows[index] != row {
            *self.row_mut(index) = row;
        }
    }

    /// Whether the rows are those of `value`, which they were read from. Rows nothing was changed
    /// in are.
    fn is(&self, value: Option<&Value>) -> bool {
        match &self.looked {
            _ if self.changes == 0 => true,
            Some(looked) if looked.changes == self.changes => looked.same,
            _ => {
                let steps = value.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                steps.len() == self.rows.len() && steps.iter().zip(&self.rows).all(|(step, row)| PlanRow::read(step) == *row)
            }
        }
    }

    /// Works out whether the rows are still those of `value`, which they were read from, and what
    /// is wrong with them, once after each change.
    pub fn look(&mut self, value: Option<&Value>) {
        if self.changes > 0 && self.looked.as_ref().is_none_or(|looked| looked.changes != self.changes) {
            self.looked = None;
            self.looked = Some(Looked { changes: self.changes, same: self.is(value), problem: self.first_problem() });
        }
    }

    /// What is wrong with the first step that can't be read.
    fn problem(&self) -> Option<String> {
        match &self.looked {
            Some(looked) if looked.changes == self.changes => looked.problem.clone(),
            _ => self.first_problem(),
        }
    }

    fn first_problem(&self) -> Option<String> {
        self.rows.iter().enumerate().find_map(|(index, row)| {
            let time = row.time.trim();
            if row.at.trim().is_empty() {
                Some(format!("step {} needs a place: choose one", index + 1))
            } else if !time.is_empty() && parse_time(time).is_none() {
                Some(format!("step {}: `{time}` isn't a time: type one such as 45s, 2min or 1:30, or leave it empty for the Station's own", index + 1))
            } else {
                None
            }
        })
    }

    /// The steps as a model file writes them, or what is wrong with the first that can't be read.
    /// Whether each place can be a destination is the model file's check.
    pub fn value(&self) -> Result<Value, String> {
        if let Some(problem) = self.problem() {
            return Err(problem);
        }
        let step = |row: &PlanRow| match row.time.trim() {
            "" => json!({ "at": row.at.trim() }),
            time => json!({ "at": row.at.trim(), "process_time": time }),
        };
        Ok(Value::Array(self.rows.iter().map(step).collect()))
    }

    /// Adds a step at `at`, with the Station's own time, after the last.
    pub fn add(&mut self, at: &str) {
        self.changes += 1;
        self.rows.push(PlanRow { at: at.to_string(), time: String::new() });
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.rows.len() {
            self.changes += 1;
            self.rows.remove(index);
        }
    }

    /// Swaps the step at `index` with the one after it.
    pub fn swap_with_next(&mut self, index: usize) {
        if index + 1 < self.rows.len() {
            self.changes += 1;
            self.rows.swap(index, index + 1);
        }
    }
}

/// A cross conveyor's exits (spec issue 148): for each side, the destinations it lists, in
/// order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExitLists {
    /// In `Side::ALL`'s order.
    pub sides: Vec<(Side, Vec<String>)>,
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
        ExitLists { sides }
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

    /// Adds a destination to the side at `place`, unless it is already there. Returns whether the
    /// list changed.
    pub fn add(&mut self, place: usize, name: String) -> bool {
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
    pub time_basis: Part,
    pub form: Form,
}

impl Form {
    /// Whether it is a table or list of the user's own, changed in its window: a list if so.
    pub fn table(&self) -> Option<bool> {
        match self.parts.first()?.kind {
            Type::Table => Some(false),
            Type::List(_) => Some(true),
            _ => None,
        }
    }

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
        profiles.push(ProfileForm { name, stream: Some(stream), time_basis: time_basis(None), form });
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
                time_basis: time_basis(profile.get("time_basis")),
                form: Form::new("failure", Some(profile)),
            })
            .collect();
        Form { attribute: "failures".into(), profiles: Some(profiles), ..Form::default() }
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
            if profile.time_basis.text != "simulation" {
                fields.insert("time_basis".into(), json!(profile.time_basis.text));
            }
            for (key, field) in value.as_object_mut().into_iter().flat_map(std::mem::take) {
                fields.insert(key, field);
            }
            list.push(Value::Object(fields));
        }
        Ok(Value::Array(list))
    }
}

/// The field for what counts down to a profile's next failure: simulation time unless given.
fn time_basis(value: Option<&Value>) -> Part {
    Part::new("time_basis", Type::Enum("TimeBasis".into()), value).or_shown("simulation")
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

/// What can be weighed, by name in a model file.
pub fn weighable() -> [&'static str; 4] {
    crabsim_model::WEIGHABLE.map(Attribute::name)
}

/// A distribution strategy's choices (ADR 0016).
#[derive(Debug, Clone, PartialEq)]
pub struct DistributionChoice {
    /// When/then rules (ADR 0030), read first, the rest being their default. `None` for no rules.
    pub rules: Option<RuleRows>,
    /// Only the successors that reach the MU's destination (ADR 0025), chosen among by the rest.
    pub by_destination: bool,
    /// Weighted rather than round robin.
    pub weighted: bool,
    /// One of `weighable`'s names.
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
    /// Every function and instance code is chosen from, given by `Form::for_attribute`.
    pub functions: Vec<CodeFunction>,
    pub objects: Entries,
    /// What a rule sends an MU class to: the object's successors.
    pub successors: Entries,
    /// The MU classes a rule is for.
    pub mu_classes: Entries,
    /// The rules and code set aside by choosing another way.
    aside: Aside,
}

impl DistributionChoice {
    /// What decides first.
    pub fn given_by(&self) -> GivenBy {
        if self.code.is_some() { GivenBy::Function } else { self.otherwise() }
    }

    /// What decides where the function doesn't.
    pub fn otherwise(&self) -> GivenBy {
        if self.rules.is_some() { GivenBy::Lines } else { GivenBy::Strategy }
    }

    /// Has `way` decide first. A function has what decided until then as what decides where it
    /// doesn't. What no longer decides is set aside.
    pub fn give_by(&mut self, way: GivenBy) {
        if way == GivenBy::Function {
            if self.code.is_none() {
                self.code = Some(self.aside.code.take().unwrap_or_else(|| self.new_code()));
            }
            return;
        }
        if let Some(code) = self.code.take() {
            self.aside.code = Some(code);
        }
        self.otherwise_by(way);
    }

    /// Has lines or a strategy decide where the function doesn't.
    pub fn otherwise_by(&mut self, way: GivenBy) {
        if way != GivenBy::Lines {
            if let Some(rules) = self.rules.take() {
                self.aside.rules = Some(rules);
            }
        } else if self.rules.is_none() {
            self.rules = Some(self.aside.rules.take().unwrap_or_else(|| new_rules(Gives::Object)));
        }
    }

    /// The fields of a function still to be chosen.
    fn new_code(&self) -> HookForm {
        let mut code = HookForm::distribution(&json!({}));
        code.declare(&self.functions, &self.objects);
        code
    }
}

/// Lines to start from: one for an MU class.
fn new_rules(gives: Gives) -> RuleRows {
    let mut rules = RuleRows::from_lines(gives, []);
    rules.add_class();
    rules
}

/// A share as a file gives it, `"97%"` or, before format version 5, 0.97.
fn share(value: &Value) -> Option<f64> {
    read_number(&crabsim_model::Type::Share, value)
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
    /// The fields for `attribute`, filled from its value as a model file writes it, if it has one,
    /// with nothing to choose from. Failures without a value start at 100 % available with a
    /// constant repair time: one that never fails, until the availability is lowered.
    pub fn new(attribute: &str, value: Option<&Value>) -> Form {
        Form::for_attribute(attribute, value, &[], &Names::default())
    }

    /// The fields for `attribute`, whatever it is, with its type: state notes need the `states`
    /// the object can be in, and the rest the model's `names`: a distribution its Drains and what
    /// the object passes MUs to, an MU class its MU classes, a detour, a work plan's steps and
    /// exits the names a destination can be.
    pub fn for_attribute(attribute: &str, value: Option<&Value>, states: &[State], names: &Names) -> Form {
        let value = value.filter(|value| !value.is_null());
        let mut form = match attribute {
            "failures" => Form::failures(value),
            "failure" => Form::failure(value),
            "state_notes" => Form::state_notes(states, value),
            "distribution" => {
                let mut form = Form::distribution(value, &names.drains);
                if let Some(choice) = form.distribution.as_mut() {
                    choice.functions = names.functions.clone();
                    choice.objects = names.instances.clone();
                    choice.successors = names.successors.clone();
                    choice.mu_classes = names.mu_classes.clone();
                    if let Some(code) = choice.code.as_mut() {
                        code.declare(&choice.functions, &names.instances);
                    }
                }
                form
            }
            "on_entry" | "on_exit" => {
                let mut hook = HookForm::hook(value);
                hook.declare(&names.functions, &names.instances);
                Form { hook: Some(hook), ..Form::default() }
            }
            // Its table of rows, given by `Workspace::observe`.
            "on_change" => {
                let mut observer = crate::observer::ObserverTable::default();
                observer.declare(&names.functions, &names.instances);
                Form { observer: Some(observer), ..Form::default() }
            }
            "path" => Form { path: Some(PathRows::from_value(value)), ..Form::default() },
            "work_plan" => Form { plan: Some(PlanRows::from_value(value)), choices: names.destinations.clone(), ..Form::default() },
            "exits" => Form { exits: Some(ExitLists::from_value(value)), choices: names.destinations.clone(), ..Form::default() },
            _ if let Some(of) = Of::attribute(attribute) => Form { entries: Some(EntryRows::from_value(of, value, names)), ..Form::default() },
            _ => match names.own.iter().find(|own| own.name == attribute) {
                Some(own) => Form { parts: vec![Form::own(own, value)], label: value_types::own_label(own), ..Form::default() },
                None => Form::fields(attribute, value, names),
            },
        };
        form.attribute = attribute.to_string();
        if form.label == TypeLabel::default() {
            form.label = type_label(attribute, &names.built_in);
        }
        form.read = form.texts();
        form
    }

    /// The field of an attribute of one's own. A text or an object may be none, which is a value.
    fn own(own: &OwnField, value: Option<&Value>) -> Part {
        let part = own.part("", value);
        match own.kind {
            Type::String | Type::Object(_) => part.or_empty(nothing_given(&own.kind, None)),
            _ => part,
        }
    }

    /// The fields of an attribute that is one value or a few, each of its own type.
    fn fields(attribute: &str, value: Option<&Value>, names: &Names) -> Form {
        let field = |label: &'static str, kind: Type| Part::new(label, kind, value.and_then(|value| value.get(label)));
        let mut form = Form::default();
        form.parts = match attribute {
            "dimensions" => vec![field("length", Type::Length), field("width", Type::Length), field("height", Type::Length), field("rotation_degrees", Type::Angle).or_shown("0")],
            "capacity" if names.built_in == BUILT_IN_MU_CLASS => vec![field("x", Type::Int), field("y", Type::Int), field("z", Type::Int)],
            "main" => vec![
                field("entrance", Type::Int).or_empty("by class"),
                field("class", Type::Class(Some(BUILT_IN_MU_CLASS.into()))).offering(&names.mu_classes).or_empty("by entrance"),
            ],
            // Each may be left empty, taking the MU class's, and its own work plan has rows.
            "mu_values" => {
                let mut fields = Vec::new();
                // An order's MUs have the size and the plan of their class.
                if names.orders.is_none() {
                    form.plan = Some(PlanRows::from_value(value.and_then(|values| values.get("work_plan"))));
                    form.choices = names.destinations.clone();
                    fields.extend([field("length", Type::Length), field("width", Type::Length), field("booking_point", Type::Share)]);
                    fields.iter_mut().for_each(|field| field.empty = Some("its class's".to_string()));
                }
                let own = |name: &str| value.and_then(|values| values.get(name));
                for declared in &names.mu_attributes {
                    fields.push(own_value(declared.part(declared.name.clone(), own(&declared.name)), own(&declared.name)).or_empty(declared.default.clone()));
                }
                // Those its MU class doesn't declare stay, for Validate to name.
                for (name, value) in value.and_then(Value::as_object).into_iter().flatten() {
                    if name != "work_plan" && !fields.iter().any(|field| field.label == *name) {
                        fields.push(own_value(Part::new(name.clone(), Type::String, Some(value)), Some(value)).or_empty(""));
                    }
                }
                fields
            }
            // Each side with a turn at it.
            "turns" => Side::ALL
                .into_iter()
                .map(|side| {
                    let turns = value.and_then(Value::as_array).is_some_and(|sides| sides.iter().any(|listed| listed == side.name()));
                    Part::new(side.name(), Type::Bool, Some(&json!(turns)))
                })
                .collect(),
            // A Station's own time, which its lines hand back to.
            "process_time" if value.is_some_and(|value| value.get("rules").is_some()) => {
                let lines = value.and_then(|value| value["rules"].as_array()).into_iter().flatten().filter_map(Value::as_str);
                form.time_rules = Some(RuleRows::from_lines(Gives::Time, lines));
                vec![Part::new("", Type::Time, value.and_then(|value| value.get("default")))]
            }
            "process_time" if value.is_some_and(|value| value.get("table").is_some()) => {
                let lookup = value.map(|value| text_of(value.get("table"))).unwrap_or_default();
                form.time_table = Some(LookupForm::read(&lookup, names.lookups()));
                vec![Part::new("", Type::Time, value.and_then(|value| value.get("default")))]
            }
            "process_time" if value.is_some_and(|value| value.get("code").is_some()) => {
                let mut code = HookForm::process_time(value);
                code.declare(&names.functions, &names.instances);
                form.time_code = Some(code);
                vec![Part::new("", Type::Time, value.and_then(|value| value.get("default")))]
            }
            _ => vec![Form::single(attribute, value, names)],
        };
        // A Source's orders decide what it makes and how many.
        if names.built_in == "Source" {
            (form.decided, form.says, form.shut) = match (attribute, names.orders.is_some()) {
                ("mu_class", true) => (Some("by its orders"), Some("Each order makes MUs of its Product. Choosing a class here takes the orders off."), false),
                ("limit", true) => (Some("by its orders"), Some("Each order makes as many MUs as its Count."), true),
                ("mu_values", true) => (None, Some("MUs of an order have the length, width, booking point and work plan of their class. A column of the order list headed by one of these attributes goes before the value here."), false),
                ("repeat_orders", false) => (None, Some("It has no orders to begin again."), true),
                _ => (None, None, false),
            };
        }
        if attribute == "process_time" {
            form.mu_classes = names.mu_classes.clone();
            form.lookups = names.lookups();
            form.new_code = HookForm::process_time(None);
            form.new_code.declare(&names.functions, &names.instances);
        }
        form
    }

    /// The field of an attribute that is one value of one type.
    fn single(attribute: &str, value: Option<&Value>, names: &Names) -> Part {
        let kind = Attribute::ALL.iter().find(|known| known.name() == attribute).and_then(|known| known.value_type(&names.built_in).gives.single().cloned());
        let part = Part::new("", kind.unwrap_or(Type::String), value);
        match attribute {
            "mu_class" if names.orders.is_some() => part.offering(&names.mu_classes).or_empty("each order's Product"),
            "mu_class" => part.offering(&names.mu_classes),
            "orders" => part.offering(&names.order_lists).or_empty("none"),
            "repeat_orders" => part.or_shown("false"),
            "detour" => part.offering(&names.destinations).or_empty("none"),
            "histogram_bar_width" => part.or_empty("automatic"),
            "limit" => part.or_empty("no limit"),
            "min_radius" => part.or_empty("no limit"),
            "stop_freezes_dwelling" => part.or_shown("false"),
            "accumulating" => part.or_shown("true"),
            // An enum's first word is what it is unless another is chosen.
            _ => match part.offers.first().map(|first| first.value.clone()) {
                Some(first) if matches!(part.kind, Type::Enum(_)) => part.or_shown(&first),
                _ => part,
            },
        }
    }

    /// One failure profile's fields: its availability, its repair time and its time between
    /// failures, each spread as `repair` and `between` say.
    fn failure(value: Option<&Value>) -> Form {
        let failure = value.cloned().unwrap_or_else(|| json!({ "availability": "100%", "repair_time": { "constant": "00:01:00" } }));
        let (kind, first, second) = RepairKind::read(&failure["repair_time"]).unwrap_or((RepairKind::Constant, String::new(), String::new()));
        // Its time between failures: a shape, exponential when left out, or given whole.
        let (shape, third, fourth) = match &failure["time_between_failures"] {
            Value::String(shape) if shape == "constant" => (BetweenKind::Constant, String::new(), String::new()),
            Value::Object(fields) if fields.get("erlang").is_some_and(|erlang| erlang.get("mean").is_none()) => (BetweenKind::Erlang, text_of(fields["erlang"].get("k")), String::new()),
            given @ Value::Object(_) => match RepairKind::read(given) {
                Some((kind, third, fourth)) => (BetweenKind::Given(kind), third, fourth),
                None => (BetweenKind::Exponential, String::new(), String::new()),
            },
            _ => (BetweenKind::Exponential, String::new(), String::new()),
        };
        let typed = |text: String| Part { text, ..Part::new("", Type::Time, None) };
        let availability = Part::new("availability", Type::Share, failure.get("availability"));
        let mut form = Form { parts: vec![availability, typed(first), typed(second), typed(third), typed(fourth)], ..Form::default() };
        form.set_repair(kind);
        form.set_between(shape);
        form
    }

    /// The choices of a distribution strategy, from its value as a model file writes it: round
    /// robin without one. The Drains to tick are the model's `drains`, then any other name the
    /// value counts, so saving again never drops one silently.
    pub fn distribution(value: Option<&Value>, drains: &[String]) -> Form {
        // Code comes first, and what follows is its default.
        let code = value.filter(|value| value.get("code").is_some()).map(HookForm::distribution);
        let value = if code.is_some() { value.and_then(|value| value.get("default")) } else { value };
        // Rules come first, and what follows is their default.
        let rules = value.and_then(|value| value.get("rules")).and_then(Value::as_array).map(|lines| RuleRows::from_lines(Gives::Object, lines.iter().filter_map(Value::as_str)));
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
            objects: Entries::default(),
            successors: Entries::default(),
            mu_classes: Entries::default(),
            aside: Aside::default(),
        };
        Form { attribute: "distribution".into(), distribution: Some(choice), ..Form::default() }
    }

    /// The fields for state notes: one per state the object can be in, labelled with the state and
    /// filled from `value`, the notes as a model file writes them.
    pub fn state_notes(states: &[State], value: Option<&Value>) -> Form {
        let parts = states.iter().map(|state| Part::new(state.label(), Type::String, value.and_then(|notes| notes.get(state.name()))).or_empty("")).collect();
        let mut form = Form { attribute: "state_notes".into(), parts, ..Form::default() };
        form.read = form.texts();
        form
    }

    /// The states a state notes form has a field for.
    fn states(&self) -> Vec<State> {
        self.parts.iter().filter_map(|part| State::ALL.into_iter().find(|state| state.label() == part.label)).collect()
    }

    /// The same fields for several objects whose values differ: no tick and no word chosen until
    /// one is.
    pub fn differing(mut self) -> Form {
        for part in self.parts.iter_mut().filter(|part| matches!(part.kind, Type::Bool | Type::Enum(_))) {
            part.text.clear();
        }
        self.read = self.texts();
        self
    }

    fn texts(&self) -> Texts {
        Texts {
            parts: self.parts.iter().map(|part| part.text.clone()).collect(),
            entries: self.entries.as_ref().map(EntryRows::texts).unwrap_or_default(),
            time_rules: self.time_rules.clone(),
            time_code: self.time_code.clone(),
            time_table: self.time_table.clone(),
        }
    }

    /// Chooses how the time between failures is drawn, keeping what was typed. Given whole, it
    /// takes the place of the availability, whose field goes until a shape is chosen again.
    pub fn set_between(&mut self, kind: BetweenKind) {
        self.between = Some(kind);
        self.parts[0].label = if matches!(kind, BetweenKind::Given(_)) { String::new() } else { "availability".to_string() };
        self.name_fields(3, kind.fields());
    }

    /// Chooses how the repair time is spread, keeping what was typed.
    pub fn set_repair(&mut self, kind: RepairKind) {
        self.repair = Some(kind);
        self.name_fields(1, kind.fields());
    }

    fn name_fields(&mut self, first: usize, fields: [(&'static str, Type); 2]) {
        for (part, (label, kind)) in self.parts[first..].iter_mut().zip(fields) {
            part.label = label.to_string();
            part.kind = kind;
        }
    }

    /// How a process time is given.
    pub fn given_by(&self) -> GivenBy {
        match (&self.time_code, &self.time_rules, &self.time_table) {
            (Some(_), ..) => GivenBy::Function,
            (None, Some(_), _) => GivenBy::Lines,
            (None, None, Some(_)) => GivenBy::Table,
            (None, None, None) => GivenBy::Value,
        }
    }

    /// Gives a process time another way, its field staying the Station's own time. What gave it
    /// until then is set aside, and comes back as it was when that way is chosen again.
    pub fn give_by(&mut self, way: GivenBy) {
        if way == self.given_by() {
            return;
        }
        if let Some(rules) = self.time_rules.take() {
            self.aside.rules = Some(rules);
        }
        if let Some(code) = self.time_code.take() {
            self.aside.code = Some(code);
        }
        if let Some(table) = self.time_table.take() {
            self.aside.table = Some(table);
        }
        match way {
            GivenBy::Lines => self.time_rules = Some(self.aside.rules.take().unwrap_or_else(|| new_rules(Gives::Time))),
            GivenBy::Function => self.time_code = Some(self.aside.code.take().unwrap_or_else(|| self.new_code.clone())),
            GivenBy::Table => self.time_table = Some(self.aside.table.take().unwrap_or_else(|| LookupForm::new(self.lookups.clone()))),
            GivenBy::Value | GivenBy::Strategy => {}
        }
    }

    /// The value as a model file writes it, or what is wrong with what was typed. `null` for
    /// failures at 100 % available: none at all.
    pub fn value(&self) -> Result<Value, String> {
        match self.attribute.as_str() {
            _ if let Some(entries) = &self.entries => entries.value(),
            "process_time" if self.time_rules.is_some() => {
                let lines = self.time_rules.as_ref().map_or(Ok(Vec::new()), RuleRows::lines)?;
                if lines.is_empty() {
                    return Err("add a rule, or have a value give it".to_string());
                }
                Ok(json!({ "rules": lines, "default": self.field(0)? }))
            }
            "process_time" if self.time_code.is_some() => {
                let code = self.time_code.as_ref().filter(|code| code.is_set()).ok_or("choose the function that gives each MU's time")?;
                Ok(json!({ "code": code.call()?, "default": self.field(0)? }))
            }
            "process_time" if let Some(lookup) = &self.time_table => Ok(json!({ "table": lookup.text()?, "default": self.field(0)? })),
            "turns" => Ok(json!(self.parts.iter().filter(|part| part.text == "true").map(|part| part.label.clone()).collect::<Vec<_>>())),
            "failures" => Form::failures_value(self.profiles.as_deref().unwrap_or_default()),
            "failure" => self.failure_value(),
            "distribution" => self.distribution_value(),
            "state_notes" => {
                let mut notes = Map::new();
                for (state, part) in self.states().into_iter().zip(&self.parts) {
                    if !part.is_empty() {
                        notes.insert(state.name().into(), json!(part.text.trim()));
                    }
                }
                Ok(Value::Object(notes))
            }
            "dimensions" => {
                let mut size = self.named_values()?;
                if size.get("rotation_degrees").and_then(Value::as_f64) == Some(0.0) {
                    size.remove("rotation_degrees");
                }
                Ok(Value::Object(size))
            }
            // Whether the segments make a sound path is the model file's rules to say.
            "path" => match &self.path {
                Some(path) => path.segments().map(|path| crabsim_model::path::to_json(&path)),
                None => Err("a path has rows of segments".to_string()),
            },
            // None of them is no values of its own at all, which a model file says by leaving it out.
            "mu_values" => {
                let mut values = self.named_values()?;
                // No steps of its own takes the MU class's plan.
                if let Some(plan) = self.plan.as_ref().filter(|plan| !plan.rows.is_empty()) {
                    values.insert("work_plan".into(), plan.value()?);
                }
                Ok(if values.is_empty() { Value::Null } else { Value::Object(values) })
            }
            "main" => {
                let chosen = self.named_values()?;
                match chosen.len() {
                    0 => Ok(Value::Null),
                    1 => Ok(Value::Object(chosen)),
                    _ => Err("give its entrance or its class, one of them".to_string()),
                }
            }
            // None carried is no capacity, which a model file says by leaving it out.
            "capacity" if self.parts.len() == 3 => {
                if self.parts.iter().all(Part::is_empty) { Ok(Value::Null) } else { self.named_values().map(Value::Object) }
            }
            "work_plan" => self.plan.as_ref().map_or(Ok(json!([])), PlanRows::value),
            "on_entry" | "on_exit" => self.hook.as_ref().map_or(Ok(Value::Null), HookForm::hook_value),
            // Its rows apply one at a time, never as a whole (`observer::TableRow::apply`).
            "on_change" => Err("Each row of on_change is applied on its own.".into()),
            "exits" => Ok(self.exits.as_ref().map_or(json!({}), ExitLists::value)),
            // An empty text is one, unlike an empty name.
            "description" => Ok(json!(self.parts[0].text.trim())),
            // So is no text and no object of an attribute of one's own, which a class may give another.
            _ if self.is_own() && self.parts[0].is_empty() && self.parts[0].empty.is_some() => Ok(json!("")),
            _ => self.field(0),
        }
    }

    /// Whether the value is none at all, `null` in a change, or what is wrong with what was typed.
    /// The same as asking `value`, without writing out a plan of thousands of steps.
    pub fn is_none(&self) -> Result<bool, String> {
        match (&self.plan, self.attribute.as_str()) {
            (Some(plan), "work_plan") => plan.problem().map_or(Ok(false), Err),
            (Some(plan), _) if !plan.rows.is_empty() => {
                self.named_values()?;
                plan.problem().map_or(Ok(false), Err)
            }
            _ => self.value().map(|value| value.is_null()),
        }
    }

    /// Whether it is an attribute of one's own, which no built-in one is called as.
    fn is_own(&self) -> bool {
        self.parts.len() == 1 && !matches!(self.attribute.as_str(), "failure" | "state_notes") && !crate::groups::is_built_in(&self.attribute)
    }

    /// Each named field that holds anything, by name.
    fn named_values(&self) -> Result<Map<String, Value>, String> {
        let mut values = Map::new();
        for (place, part) in self.parts.iter().enumerate() {
            let value = self.field(place)?;
            if !value.is_null() {
                values.insert(part.label.clone(), value);
            }
        }
        Ok(values)
    }

    /// The value of the field at `place`, `null` for one left empty that may be, or what is wrong
    /// with it, by what its attribute allows of its type.
    fn field(&self, place: usize) -> Result<Value, String> {
        let part = &self.parts[place];
        let text = part.text.trim();
        // A field of a group goes by its own name.
        let name = if part.label.is_empty() { self.attribute.as_str() } else { part.label.as_str() };
        if self.attribute == "mu_values" && text == FROM_SEQUENCE {
            return Ok(from_sequence());
        }
        // No limit is -1 or the word, and a model file writes the word.
        if name == "capacity" && (text == "-1" || text.eq_ignore_ascii_case("unlimited")) {
            return Ok(json!("unlimited"));
        }
        if name == "histogram_bar_width" && text.eq_ignore_ascii_case("automatic") {
            return Ok(Value::Null);
        }
        let read = match part.read() {
            Ok(None) => return Ok(Value::Null),
            Ok(Some(value)) => Ok(value),
            Err(problem) => Err(problem),
        };
        let from = |least: f64| move |x: f64| x >= least;
        let (fits, says): (Box<dyn Fn(f64) -> bool>, &str) = match name {
            "capacity" => (Box::new(from(1.0)), "isn't a capacity: type a whole number from 1, or -1 for no limit"),
            "histogram_bar_width" => (Box::new(from(1.0)), "isn't a bar width: type a whole number of MUs from 1, or leave it empty for automatic"),
            "load_place" | "unload_place" => (Box::new(from(1.0)), "isn't a place: type its number, from 1"),
            "starting_mus" | "limit" => (Box::new(from(0.0)), "isn't a whole number of 0 or more"),
            "length" | "width" | "height" => (Box::new(|metres| metres > 0.0), "isn't a length: type metres above 0, or a length with its unit, such as 600 mm"),
            "speed" => (Box::new(|speed| speed > 0.0), "isn't a speed: type metres a second above 0, or a speed with its unit, such as 30 m/min"),
            "gap" => (Box::new(from(0.0)), "isn't a gap: type metres, 0 or more"),
            "min_radius" => (Box::new(|metres| metres > 0.0), "isn't a radius: type metres above 0, or leave it empty for no limit but half the width"),
            "max_incline" => (Box::new(|degrees| degrees > 0.0 && degrees < 90.0), "isn't an incline: type degrees above 0 and below 90"),
            "booking_point" => (Box::new(|share| (0.0..=1.0).contains(&share)), "isn't a booking_point: type a percentage of the MU's length from its front, 0 at the front to 100 at the rear"),
            _ => return read,
        };
        let number = |value: &Value| read_number(&part.kind, value).or_else(|| value.as_f64());
        match read {
            Ok(value) if number(&value).is_some_and(fits) => Ok(value),
            _ => Err(format!("`{text}` {says}")),
        }
    }

    /// A failure profile as a model file writes it, but for its name and stream.
    fn failure_value(&self) -> Result<Value, String> {
        // A distribution of times from two fields, the first at `at`.
        let spread = |kind: RepairKind, at: usize| -> Result<Value, String> {
            let mut fields = Map::new();
            for place in [at, at + 1] {
                if !self.parts[place].label.is_empty() {
                    fields.insert(self.parts[place].label.clone(), self.field(place)?);
                }
            }
            let spread = if kind == RepairKind::Constant { fields["time"].clone() } else { Value::Object(fields) };
            Ok(json!({ kind.name(): spread }))
        };
        let repair = spread(self.repair.unwrap_or(RepairKind::Constant), 1)?;
        let between = match self.between.unwrap_or(BetweenKind::Exponential) {
            // Given whole, it takes the place of the availability.
            BetweenKind::Given(kind) => return Ok(json!({ "repair_time": repair, "time_between_failures": spread(kind, 3)? })),
            BetweenKind::Exponential => None,
            BetweenKind::Constant => Some(json!("constant")),
            BetweenKind::Erlang => Some(json!({ "erlang": { "k": self.field(3)? } })),
        };
        let availability = self.field(0)?;
        match share(&availability) {
            // 100 % available never fails, which a model file says by leaving failures out.
            Some(1.0) => return Ok(Value::Null),
            Some(share) if share > 0.0 && share < 1.0 => {}
            _ => return Err("availability has to be above 0 %, and 100 for one that never fails".into()),
        }
        let mut value = json!({ "availability": availability, "repair_time": repair });
        if let Some(between) = between {
            value["time_between_failures"] = between;
        }
        Ok(value)
    }

    fn distribution_value(&self) -> Result<Value, String> {
        let Some(choice) = &self.distribution else { return Ok(json!("round_robin")) };
        let lines = choice.rules.as_ref().map(RuleRows::lines).transpose()?;
        if lines.as_ref().is_some_and(Vec::is_empty) {
            return Err("add a rule, or choose another way".to_string());
        }
        let code = match &choice.code {
            Some(code) if !code.is_set() => return Err("choose the function that decides".to_string()),
            Some(code) => Some((code.call()?, code.asked_on_entry.clone())),
            None => None,
        };
        let mut then = json!("round_robin");
        if choice.weighted {
            let mut weighted = Map::new();
            weighted.insert("by".into(), json!(choice.by));
            weighted.insert("order".into(), json!(if choice.largest { "largest" } else { "smallest" }));
            weighted.insert("rank".into(), json!(if choice.successor { "successor" } else { "route" }));
            let counted: Vec<&String> = choice.drains.iter().filter(|(_, ticked)| *ticked).map(|(name, _)| name).collect();
            if !counted.is_empty() {
                weighted.insert("drains".into(), json!(counted));
            }
            then = json!({ "weighted": weighted });
        }
        if choice.by_destination {
            then = json!({ "by_destination": { "then": then } });
        }
        if let Some(lines) = lines {
            then = if then == json!("round_robin") { json!({ "rules": lines }) } else { json!({ "rules": lines, "default": then }) };
        }
        if let Some((call, asked)) = code {
            let mut fields = Map::new();
            fields.insert("code".into(), call);
            if then != json!("round_robin") {
                fields.insert("default".into(), then);
            }
            if let Some(point) = asked {
                fields.insert("asked_on_entry".into(), json!(point));
            }
            then = Value::Object(fields);
        }
        Ok(then)
    }

    /// Whether what waits is only unfinished, such as a rule added without its MU class yet, or a part without its entrance, so
    /// nothing is wrong with it.
    pub fn unfinished(&self) -> bool {
        let mut rules = self.time_rules.iter().chain(self.distribution.iter().filter_map(|choice| choice.rules.as_ref()));
        let mut codes = self.time_code.iter().chain(self.distribution.iter().filter_map(|choice| choice.code.as_ref()));
        codes.any(|code| !code.is_set()) || self.time_table.as_ref().is_some_and(LookupForm::unfinished) || rules.any(RuleRows::unfinished) || self.entries.as_ref().is_some_and(EntryRows::unfinished)
    }

    /// Takes over what was `typed` into this attribute's fields and waits to be applied, its value
    /// in the model file having stayed `value`, keeping what these fields offer to choose from.
    pub fn keep_typed(&mut self, typed: Form, value: Option<&Value>) {
        if typed.matches(value) {
            // A path's short form that can't be read is in its field still, though nothing waits to
            // be applied.
            if let (Some(path), Some(typed)) = (self.path.as_mut(), typed.path) {
                (path.text, path.text_problem) = (typed.text, typed.text_problem);
            }
            return;
        }
        // An object given a class of another kind has other states to note, and a Source given
        // another MU class other attributes to give its MUs: what they share stays.
        if !self.parts.iter().map(|part| &part.label).eq(typed.parts.iter().map(|part| &part.label)) && self.profiles.is_none() {
            if self.attribute == "mu_values" {
                for old in typed.parts {
                    if let Some(part) = self.parts.iter_mut().find(|part| part.label == old.label && part.kind == old.kind) {
                        part.text = old.text;
                    }
                }
                self.plan = typed.plan;
            }
            return;
        }
        let fresh = std::mem::replace(self, typed);
        self.read = fresh.read;
        self.label = fresh.label;
        self.choices = fresh.choices;
        self.mu_classes = fresh.mu_classes;
        for code in self.time_code.iter_mut().chain(self.aside.code.as_mut()) {
            code.offer(&fresh.new_code);
        }
        self.new_code = fresh.new_code;
        for table in self.time_table.iter_mut().chain(self.aside.table.as_mut()) {
            table.offer(fresh.lookups.clone());
        }
        self.lookups = fresh.lookups;
        (self.decided, self.says, self.shut) = (fresh.decided, fresh.says, fresh.shut);
        for (part, fresh) in self.parts.iter_mut().zip(fresh.parts) {
            (part.offers, part.empty) = (fresh.offers, fresh.empty);
        }
        if let (Some(entries), Some(fresh)) = (self.entries.as_mut(), fresh.entries) {
            entries.offer(fresh);
        }
        if let (Some(hook), Some(fresh)) = (self.hook.as_mut(), &fresh.hook) {
            hook.offer(fresh);
        }
        if let (Some(choice), Some(fresh)) = (self.distribution.as_mut(), fresh.distribution) {
            for code in choice.code.iter_mut().chain(choice.aside.code.as_mut()) {
                code.declare(&fresh.functions, &fresh.objects);
            }
            choice.functions = fresh.functions;
            choice.objects = fresh.objects;
            choice.successors = fresh.successors;
            choice.mu_classes = fresh.mu_classes;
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
            Ok(value) => crate::groups::value_words(&self.attribute, &value),
            Err(_) => {
                let rules = self.time_rules.iter().chain(self.distribution.iter().filter_map(|choice| choice.rules.as_ref())).filter_map(|rules| {
                    let mut rules = rules.clone();
                    if rules.text.is_none() {
                        rules.as_text();
                    }
                    rules.text
                });
                let entries = self.entries.iter().flat_map(EntryRows::texts).flatten();
                let function = self.time_code.iter().chain(self.distribution.iter().filter_map(|choice| choice.code.as_ref())).map(|code| code.function.clone());
                let table = self.time_table.iter().map(LookupForm::written);
                let typed: Vec<String> = function.chain(rules).chain(table).chain(self.parts.iter().map(|part| part.text.clone())).chain(entries).collect();
                typed.iter().flat_map(|text| text.lines()).map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(", ")
            }
        }
    }

    /// Works out once what `matches` and `is_none` ask of a plan of thousands of steps, so asking
    /// every frame costs nothing. `value` is the one the fields were read from.
    pub fn look(&mut self, value: Option<&Value>) {
        let plan = match self.attribute.as_str() {
            "work_plan" => value,
            _ => value.and_then(|values| values.get("work_plan")),
        };
        if let Some(rows) = self.plan.as_mut() {
            rows.look(plan);
        }
    }

    /// Whether the fields hold what `value` would give, so nothing waits to be applied.
    pub fn matches(&self, value: Option<&Value>) -> bool {
        let value = value.filter(|value| !value.is_null());
        // A path matches by its rows: the short form typed and not read yet changes nothing.
        if let Some(path) = &self.path {
            return path.rows == PathRows::from_value(value).rows;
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
        if self.attribute == "work_plan" {
            return self.plan.as_ref().is_none_or(|plan| plan.is(value));
        }
        let plan = |value: Option<&Value>| self.plan.as_ref().is_none_or(|rows| rows.is(value.and_then(|values| values.get("work_plan"))));
        if self.texts() == self.read {
            return plan(value);
        }
        // Typed another way, such as `600 mm` for the 0.6 a field showed, it is the same value.
        let same = |typed: Option<Value>, value: Option<&Value>| typed.map(loosely) == Some(value.cloned().map_or(Value::Null, loosely));
        if self.plan.is_some() {
            let values = value.and_then(Value::as_object).cloned().map(|mut values| {
                values.remove("work_plan");
                Value::Object(values)
            });
            return plan(value) && same(self.named_values().ok().map(Value::Object), Some(&values.unwrap_or_else(|| json!({}))));
        }
        same(self.value().ok(), value)
    }
}

/// A Source's own value of an MU attribute, which it may count instead of giving one.
fn own_value(part: Part, value: Option<&Value>) -> Part {
    if value == Some(&from_sequence()) { Part { text: FROM_SEQUENCE.to_string(), ..part } } else { part }
}

/// A function a code module in the models folder declares (spec issue 156, PR 4b), as `get_code`
/// gives it: `<module>.<function>`, its parameters, each a name and a type (`Int`, `Float`,
/// `Bool`, `Time`, `Object` or `String`), and what it gives back (ADR 0044).
#[derive(Debug, Clone, PartialEq)]
pub struct CodeFunction {
    pub function: String,
    /// The parameters `with` gives, a `Change<T>` aside.
    pub parameters: Vec<(String, String)>,
    /// For a function an observer's row can call (ADR 0038 amended): the `Change<T>` it takes,
    /// such as `Change<Bool>`, as `get_code` gives it.
    pub observes: Option<String>,
    pub gives: GivesBack,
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
        CodeFunction { function: function.to_string(), parameters, observes: None, gives: GivesBack::Nothing }
    }

    /// The same, for a function that takes `observes`, a `Change<T>`.
    pub fn observing(self, observes: Option<&str>) -> CodeFunction {
        CodeFunction { observes: observes.map(str::to_owned), ..self }
    }

    /// The same, giving back `gives` as `get_code` says it: `Answer`, a type, `unknown`, or none
    /// for nothing.
    pub fn giving(self, gives: Option<&str>) -> CodeFunction {
        let gives = match gives {
            None => GivesBack::Nothing,
            Some("Answer") => GivesBack::Answer,
            Some(kind) => Type::read(kind, &|_| None).map_or(GivesBack::Unknown, GivesBack::Value),
        };
        CodeFunction { gives, ..self }
    }

    /// Whether it can be named for `used`, by what it gives back and whether it takes a change, as
    /// the model's own check has it (`CodeUse::gives_problem`). One built before functions said
    /// what they give back is taken where older modules could be used.
    pub fn fits(&self, used: CodeUse) -> bool {
        let gives = self.gives == used.wants() || (self.gives == GivesBack::Unknown && used != CodeUse::ProcessTime);
        gives && self.observes.is_some() == (used == CodeUse::OnChange)
    }

    /// What it takes and gives back, beside its name in a list.
    pub fn says(&self) -> String {
        let takes = self.parameters.iter().map(|(name, ty)| format!("{name}: {ty}")).collect::<Vec<_>>().join(", ");
        match (&self.gives, takes.is_empty()) {
            (GivesBack::Unknown, true) => "built before functions said what they give back".to_string(),
            (GivesBack::Unknown, false) => format!("{takes}, built before functions said what they give back"),
            _ => takes,
        }
    }

    /// Why it doesn't fit where it is named, in a few words after its name.
    fn unfit(&self, used: CodeUse) -> String {
        match &self.gives {
            _ if used != CodeUse::OnChange && self.observes.is_some() => "called at a change".to_string(),
            GivesBack::Unknown => "build it again".to_string(),
            GivesBack::Nothing => "gives back nothing".to_string(),
            gives => format!("gives back {gives}"),
        }
    }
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

impl HookParameter {
    /// Its type, if the function declares it.
    pub fn kind(&self) -> Option<Type> {
        Type::read(&self.ty, &|_| None)
    }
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
    /// Where it is named, which says what its function has to give back.
    pub used: CodeUse,
    /// The functions the models folder's modules declare that fit, which the function is chosen
    /// from.
    pub functions: Vec<CodeFunction>,
    /// The others, for saying why one doesn't fit.
    unfit: Vec<CodeFunction>,
    /// The model's instances, which a parameter of type Object names.
    pub objects: Entries,
    /// Whether none can be chosen, taking the code off: a hook's or an observer's, never a
    /// distribution's or a process time's, which are then given another way.
    pub optional: bool,
}

impl Default for HookForm {
    fn default() -> HookForm {
        HookForm::of_call(None, None, CodeUse::OnEntry)
    }
}

/// Trigger points as a model file names them.
pub const TRIGGER_POINTS: [&str; 3] = ["front", "booking_point", "rear"];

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
    fn of_call(call: Option<&Value>, at: Option<[bool; 3]>, used: CodeUse) -> HookForm {
        let function = call.and_then(|call| call.get("function")).and_then(Value::as_str).unwrap_or_default().to_string();
        let parameters = call
            .and_then(|call| call.get("with"))
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(name, value)| HookParameter { name: name.clone(), ty: String::new(), text: parameter_text(value), given: Some(value.clone()) })
            .collect();
        HookForm { function, parameters, at, asked_on_entry: None, used, functions: Vec::new(), unfit: Vec::new(), objects: Entries::default(), optional: at.is_some() }
    }

    /// The fields of a hook on entry or exit, `{"code": {…}, "at": [...]}`, or of none.
    pub fn hook(value: Option<&Value>) -> HookForm {
        let points: Option<Vec<&str>> = value.and_then(|value| value.get("at")).and_then(Value::as_array).map(|points| points.iter().filter_map(Value::as_str).collect());
        let at = match points {
            Some(points) => TRIGGER_POINTS.map(|name| points.contains(&name)),
            None => [false, true, false],
        };
        HookForm::of_call(value.and_then(|value| value.get("code")), Some(at), CodeUse::OnEntry)
    }

    /// The fields of an observer's call (ADR 0038), `{"function": …, "with": {…}}`, or of none,
    /// which has no trigger points.
    pub fn observer(call: Option<&Value>) -> HookForm {
        HookForm { optional: true, ..HookForm::of_call(call, None, CodeUse::OnChange) }
    }

    /// The fields of a distribution by code, `{"code": {…}, "asked_on_entry": …}`.
    pub fn distribution(value: &Value) -> HookForm {
        let mut form = HookForm::of_call(value.get("code"), None, CodeUse::Distribution);
        form.asked_on_entry = value.get("asked_on_entry").and_then(Value::as_str).map(str::to_owned);
        form
    }

    /// The fields of a process time by code, `{"code": {…}, "default": …}`, or of one still to be
    /// chosen.
    pub fn process_time(value: Option<&Value>) -> HookForm {
        HookForm::of_call(value.and_then(|value| value.get("code")), None, CodeUse::ProcessTime)
    }

    /// Gives the functions to choose from, of all there are those that fit, typing the parameters
    /// the chosen one declares: a field for each, in its order, filled from what the file gave, and after them any the file gives
    /// that it doesn't declare, kept so nothing is dropped silently.
    pub fn declare(&mut self, functions: &[CodeFunction], objects: &Entries) {
        (self.functions, self.unfit) = functions.iter().cloned().partition(|function| function.fits(self.used));
        self.objects = objects.clone();
        let function = self.function.clone();
        self.choose(&function);
    }

    /// Offers what `fresh`, made for the same value, does.
    pub(crate) fn offer(&mut self, fresh: &HookForm) {
        let functions: Vec<CodeFunction> = fresh.functions.iter().chain(&fresh.unfit).cloned().collect();
        self.declare(&functions, &fresh.objects);
    }

    /// How the chosen function shows: by its name, with why it can't be used where that is known.
    pub fn shown(&self) -> String {
        if !self.is_set() || self.functions.iter().any(|known| known.function == self.function) {
            return self.function.clone();
        }
        match self.unfit.iter().find(|known| known.function == self.function) {
            Some(known) => format!("{} ({})", self.function, known.unfit(self.used)),
            None => format!("{} (not in code/)", self.function),
        }
    }

    /// What to say where no function fits, or for a process time where those that could were built
    /// before functions said what they give back.
    pub fn note(&self) -> Option<String> {
        let old: Vec<&str> = self.unfit.iter().filter(|known| known.gives == GivesBack::Unknown).filter_map(|known| known.function.split_once('.')).map(|(module, _)| module).collect();
        let mut old: Vec<&str> = if self.used == CodeUse::ProcessTime { old } else { Vec::new() };
        old.sort_unstable();
        old.dedup();
        let again = match old.as_slice() {
            [] => None,
            [one] => Some(format!("The module {one} was built before functions said what they give back. Build it again to choose from its functions.")),
            several => Some(format!("The modules {} were built before functions said what they give back. Build them again to choose from their functions.", several.join(", "))),
        };
        if !self.functions.is_empty() {
            return again;
        }
        let none = match self.used {
            CodeUse::ProcessTime => "No function in the models folder's code/ gives back a Time. Write one ending in `-> Time`, and build it.",
            CodeUse::Distribution => "No function in the models folder's code/ gives back an Answer. Write one ending in `-> Answer`, and build it.",
            CodeUse::OnChange => return None,
            _ => "No function in the models folder's code/ fits: one called here acts and gives back nothing.",
        };
        Some(again.map_or(none.to_string(), |again| format!("{none} {again}")))
    }

    /// Chooses the function, empty for none, keeping what was typed for parameters of the same
    /// name.
    pub fn choose(&mut self, function: &str) {
        self.function = function.to_string();
        let Some(declared) = self.functions.iter().chain(&self.unfit).find(|known| known.function == function) else {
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
            let mut parameter = HookParameter { name: name.clone(), ty: ty.clone(), text, given };
            // As its field has it, a share without its sign, once its type is known.
            if let (Some(kind), Some(given)) = (parameter.kind(), &parameter.given)
                && parameter.text == parameter_text(given)
            {
                parameter.text = value_types::shown(&kind, given);
            }
            self.parameters.push(parameter);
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
            if text.is_empty() {
                return Err(format!("give `{name}` a value"));
            }
            let takes = match parameter.kind() {
                Some(Type::Int) => "a whole number",
                Some(Type::Float) => "a number",
                Some(Type::Bool) => "true or false",
                Some(Type::Time) => "a time, such as 45s, 2min or 1:30",
                Some(Type::Share) => "a percentage, such as 80",
                Some(Type::Length) => "a length, such as 1.2 or 600 mm",
                Some(Type::Speed) => "a speed, such as 0.5 or 30 m/min",
                Some(Type::Angle) => "an angle in degrees",
                _ => "text",
            };
            let value = match (parameter.kind(), &parameter.given) {
                (Some(kind), _) => value_types::read(&kind, text).map_err(|_| format!("`{name}` takes {takes}, not `{text}`"))?,
                // Not declared: as the file gave it while left as shown, else read as it looks.
                (None, Some(given)) if parameter_text(given) == parameter.text => given.clone(),
                (None, _) => serde_json::from_str::<Value>(text).ok().filter(|value| !value.is_object() && !value.is_array()).unwrap_or_else(|| json!(text)),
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
            let points: Vec<&str> = TRIGGER_POINTS.iter().zip(at).filter(|(_, ticked)| *ticked).map(|(name, _)| *name).collect();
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
