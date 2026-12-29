//! A scenario's settings as the What the model must do tab edits them, what a scenario can change
//! with the values typed for it, and what the model says about both (ADR 0043, spec issue 386).
//! The table of its changed values is made of these in [`crate::scenario_table`]. Plain Rust with
//! no egui types.

use crate::pick::{Entries, Entry};
use crate::scenario_table::{Named, Nesting, Said, Worked};
use crate::value_types;
use crabsim::SimTime;
use crabsim_model::scenario::{takes_relative, ChangedValue, Changeable, NewValue, Scenario};
use crabsim_model::{coerce, Attribute, Attributes, Capacity, Model, OwnValue, Resolved, Type, ValueType};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

// ---------- Its settings ----------

/// A time as a person types it: `20d`, `8h`, `90s`, `8.8s`, or as crabsim writes it otherwise.
pub fn typed_time(time: SimTime) -> String {
    let millis = time.as_millis();
    for (unit, size) in [("d", 86_400_000), ("h", 3_600_000), ("min", 60_000), ("s", 1_000)] {
        if millis > 0 && millis.is_multiple_of(size) {
            return format!("{}{unit}", millis / size);
        }
    }
    // Seconds and a part of one, while they are few enough to read as such.
    if millis < 600_000 { format!("{}s", millis as f64 / 1_000.0) } else { crabsim::time::format_time_exact(time) }
}

/// A scenario's name and settings being written or changed, empty ones taking their default.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScenarioEdit {
    pub name: String,
    pub length: String,
    pub warm_up: String,
    /// Its number of runs.
    pub observations: String,
    pub runs_by_itself: bool,
    /// Whether it ran by itself when the edit began: said only when it changed, so its default
    /// stays one.
    pub ran_by_itself: bool,
}

impl ScenarioEdit {
    /// The scenario as the model file has it, `runs_by_itself` with its default worked out.
    pub fn of(scenario: &Scenario, runs_by_itself: bool) -> ScenarioEdit {
        let time = |time: Option<SimTime>| time.map(typed_time).unwrap_or_default();
        ScenarioEdit {
            name: scenario.name.clone(),
            length: time(scenario.run.length),
            warm_up: time(scenario.run.warm_up),
            observations: scenario.run.observations.map(|count| count.to_string()).unwrap_or_default(),
            runs_by_itself,
            ran_by_itself: runs_by_itself,
        }
    }

    /// What to give `add_scenario` or `set_scenario`, but for the name: `""` and 0 for a default.
    /// Refused where a time isn't one, or the number of runs isn't from 1 to 10,000.
    pub fn checked(&self) -> Result<Value, String> {
        if self.name.trim().is_empty() {
            return Err("Give it a name, such as `A bad month`".to_string());
        }
        for (what, typed) in [("length", &self.length), ("warm-up", &self.warm_up)] {
            if !typed.trim().is_empty() && crabsim::time::parse_time(typed.trim()).is_none() {
                return Err(format!("The {what} is a time, such as `8h` or `20d`, not `{}`", typed.trim()));
            }
        }
        let typed = self.observations.trim();
        let observations = match typed {
            "" => 0,
            _ => typed.parse::<u32>().ok().filter(|count| (1..=crabsim_model::agree::MAX_OBSERVATIONS).contains(count)).ok_or_else(|| format!("The number of runs is from 1 to 10,000, not `{typed}`"))?,
        };
        let mut given = json!({ "length": self.length.trim(), "warm_up": self.warm_up.trim(), "observations": observations });
        if self.runs_by_itself != self.ran_by_itself {
            given["runs_by_itself"] = json!(self.runs_by_itself);
        }
        Ok(given)
    }
}

// ---------- What it changes ----------

/// What a row changes: an attribute, for breakdowns those of one failure profile or of all.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct What {
    pub attribute: Changeable,
    pub profile: Option<String>,
}

impl What {
    fn all_of(attribute: Changeable) -> What {
        What { attribute, profile: None }
    }

    /// Such as "process_time" or "availability of Motor".
    pub fn label(&self) -> String {
        let name = self.attribute.name().to_string();
        match &self.profile {
            Some(profile) => format!("{name} of {profile}"),
            None => name,
        }
    }

    /// Where it stands among a table's columns: in the order of [`Changeable::ALL`], all failure
    /// profiles before each, then the user's own by name.
    pub(crate) fn order(&self) -> (usize, &str, Option<&str>) {
        let own = if let Changeable::Own(name) = &self.attribute { name } else { "" };
        (Changeable::ALL.iter().position(|known| *known == self.attribute).unwrap_or(usize::MAX), own, self.profile.as_deref())
    }

    /// A value one of crabsim's own could have, for its empty field.
    fn hint(&self) -> &'static str {
        match self.attribute {
            Changeable::Breakdowns => "off",
            Changeable::Availability => "94%",
            Changeable::Of(crabsim_model::Attribute::Capacity | crabsim_model::Attribute::Limit | crabsim_model::Attribute::StartingMus) => "10",
            Changeable::Of(crabsim_model::Attribute::Accumulating | crabsim_model::Attribute::StopFreezesDwelling) => "yes or no",
            Changeable::Of(crabsim_model::Attribute::Speed | crabsim_model::Attribute::Gap) => "0.5 or -10%",
            Changeable::Of(crabsim_model::Attribute::Orders) => "an order list",
            Changeable::Of(crabsim_model::Attribute::Detour) => "an object or a class",
            _ => "45s or -10%",
        }
    }

    /// The value typed for one of crabsim's own, or why it can't be this one's.
    fn read(&self, typed: &str) -> Result<NewValue, String> {
        let as_text = self.attribute.read(&json!(typed));
        if as_text.is_ok() {
            return as_text;
        }
        let other = match typed.to_lowercase().as_str() {
            "yes" | "true" | "on" => Some(json!(true)),
            "no" | "false" | "off" => Some(json!(false)),
            _ => match typed.parse::<f64>() {
                // A share typed without its sign.
                Ok(number) if self.attribute == Changeable::Availability && number > 1.0 => Some(json!(format!("{typed}%"))),
                Ok(_) => serde_json::from_str(typed).ok(),
                Err(_) => None,
            },
        };
        match other {
            Some(other) => self.attribute.read(&other),
            None => as_text,
        }
    }
}

/// A changed value as its cell shows it.
pub(crate) fn typed_value(value: &NewValue) -> String {
    match value {
        NewValue::Time(time) => typed_time(*time),
        NewValue::YesNo(yes) | NewValue::Own(OwnValue::Bool(yes)) => if *yes { "yes" } else { "no" }.to_string(),
        NewValue::Own(OwnValue::Time(time)) => typed_time(*time),
        NewValue::Own(OwnValue::Share(share)) => crabsim_model::types::share_written(*share),
        // No text or no object, which would look like nothing said.
        NewValue::Own(OwnValue::Text(text)) if text.is_empty() => "none".to_string(),
        value => value.text(),
    }
}

/// A row as the change operations take it.
pub fn row_json(row: &ChangedValue) -> Value {
    let mut fields = json!({ "attribute": row.attribute.name(), "value": row.value.to_json() });
    if row.all {
        fields["all"] = json!(true);
    }
    for (key, names) in [("objects", &row.objects), ("classes", &row.classes)] {
        if !names.is_empty() {
            fields[key] = json!(names);
        }
    }
    if !row.except.is_empty() {
        fields["except"] = json!({ "objects": row.except.objects, "classes": row.except.classes });
    }
    if let Some(profile) = &row.profile {
        fields["profile"] = json!(profile);
    }
    fields
}

/// An attribute of the user's own that a scenario can change.
#[derive(Debug, Clone)]
struct OwnType {
    kind: Type,
    /// What a value of it is picked from: an enum's words, or the objects it can name.
    offers: Entries,
}

impl OwnType {
    /// Each that `model` has, by name.
    fn all_of<'m>(model: &'m Model) -> BTreeMap<String, OwnType> {
        let mut known: Vec<(Type, Entries)> = Vec::new();
        let mut offers = |kind: &Type| {
            if let Some((_, offers)) = known.iter().find(|(known, _)| known == kind) {
                return offers.clone();
            }
            let offers: Entries = Arc::new(match kind {
                Type::Enum(name) => model.enum_words(name).unwrap_or_default().into_iter().map(|word| Entry::new(word, "")).collect(),
                Type::Object(of) => {
                    // Asked of each class once: its chain is walked for every object otherwise.
                    let mut known: HashMap<&str, bool> = HashMap::new();
                    let mut fits = |class: &'m str| *known.entry(class).or_insert_with(|| of.as_ref().is_none_or(|of| class == of || is_within(model, class, of)));
                    model.instances.iter().filter(|instance| fits(&instance.class)).map(|instance| Entry::new(instance.name.clone(), crabsim_model::own_name(&instance.class))).collect()
                }
                _ => Vec::new(),
            });
            known.push((kind.clone(), offers.clone()));
            offers
        };
        let typed = model.own_changeable().into_iter().filter_map(|own| {
            let ValueType::Single(kind) = model.changed_type(&own)? else { return None };
            let offers = offers(&kind);
            Some((own.name().to_string(), OwnType { kind, offers }))
        });
        typed.collect()
    }

    /// The value typed, or why it can't be one of this type.
    fn read(&self, name: &str, typed: &str) -> Result<NewValue, String> {
        // Relative to each object's own value.
        if typed.starts_with(['+', '-', '\u{2212}']) && typed.ends_with('%') && !self.is_text() {
            return match &self.kind {
                kind if takes_relative(kind) => RELATIVE.read(&json!(typed)),
                kind => Err(format!("`{name}` takes a fixed value, such as {}, not one relative to each object's own", example(kind))),
            };
        }
        let own = Changeable::Own(name.to_string());
        match own.read(&value_types::read(&self.kind, typed)?)? {
            NewValue::Own(value) => coerce(&value, &self.kind).map(NewValue::Own).ok_or_else(|| format!("`{name}` can't be {typed}")),
            value => Ok(value),
        }
    }

    /// Whether a value of it is words, which no percentage is.
    fn is_text(&self) -> bool {
        matches!(self.kind, Type::String | Type::Enum(_) | Type::Object(_))
    }
}

/// Whether `class` derives from `of`.
fn is_within(model: &Model, class: &str, of: &str) -> bool {
    model.chain(class).is_some_and(|(chain, built_in)| built_in == of || chain.iter().any(|link| link.name == of))
}

/// A percentage reads the same for every attribute that takes one.
const RELATIVE: Changeable = Changeable::Of(Attribute::ProcessTime);

/// A value of this type, as one is typed.
fn example(kind: &Type) -> &'static str {
    match kind {
        Type::Int => "10",
        Type::Float => "1.5",
        Type::Time => "45s",
        Type::Length | Type::Speed => "0.5",
        Type::Angle => "90",
        Type::Share => "94%",
        Type::Bool => "yes",
        _ => "",
    }
}

// ---------- What the model says ----------

/// What the scenarios' tables are read with, worked out once for each version of the model: its
/// names, each object's values, and what each scenario changes.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// The hash of the model file it is of.
    of: Option<String>,
    /// Which class each object is of, and which class each class derives from.
    pub(crate) nesting: Nesting,
    /// The objects' names, and each one's place by its name.
    pub(crate) objects: Vec<String>,
    pub(crate) places: HashMap<String, usize>,
    /// Every class's objects, by place.
    pub(crate) members: HashMap<String, Vec<usize>>,
    /// Each object's built-in class and values.
    pub(crate) values: Vec<Option<(&'static str, Attributes)>>,
    /// What a line of a table can be for, each object and class, and `all objects` first.
    offered: Entries,
    /// The order lists, and what a detour can go to.
    order_lists: Entries,
    detours: Entries,
    /// What a Source can make.
    mu_classes: Entries,
    /// The attributes of the user's own a scenario can change, by name.
    own: BTreeMap<String, OwnType>,
    /// What an expectation can be about.
    subjects: Entries,
    /// What each scenario changes, by its name.
    tables: HashMap<String, Worked>,
    /// The likely mistakes in them are known too.
    pub(crate) warned: bool,
    /// The model has changed since, and these are of the version before until its own are worked
    /// out: they still say what they said.
    pub outdated: bool,
}

/// What a class's entry gives before its name, so that an object called the same is told apart.
const CLASS: &str = "class ";

/// Every object, as a table says it.
pub const ALL_OBJECTS: &str = "all objects";

/// Whether a scenario can change anything of an object of this built-in class: not of a table.
fn is_changeable(built_in: &str) -> bool {
    Changeable::ALL.iter().any(|attribute| attribute.applies_to(built_in))
}

/// The model without its expectations: whether those can be met takes seconds on a very large
/// one, and is `get_status`'s to say.
pub(crate) fn without_expectations(model: &Model) -> Model {
    let mut bare = model.clone();
    bare.expectations.clear();
    bare.requests.clear();
    bare
}

impl Facts {
    /// As `new`, with what every scenario changes: a few hundred milliseconds on a very large
    /// model, so the window works it out away from its drawing thread (`Workspace::read_behind`).
    pub fn worked_out(model: &Model, of: Option<&str>) -> Facts {
        let mut facts = Facts::new(model, of);
        if model.scenarios.iter().any(|scenario| !scenario.changes.is_empty()) {
            let bare = without_expectations(model);
            for (index, scenario) in bare.scenarios.iter().enumerate().filter(|(_, scenario)| !scenario.changes.is_empty()) {
                let worked = Worked::new(&bare, index, &facts);
                facts.tables.insert(scenario.name.clone(), worked);
            }
        }
        facts
    }

    /// Takes in what `likely_mistakes` found in the version of the model these are of.
    pub fn warn(&mut self, mistakes: Vec<(String, Vec<Said>)>) {
        self.warned = true;
        for (scenario, said) in mistakes {
            if let Some(worked) = self.tables.get_mut(&scenario) {
                worked.said.extend(said);
            }
        }
    }

    /// Of `model`, whose file's hash is `of`.
    pub fn new(model: &Model, of: Option<&str>) -> Facts {
        let objects: Vec<String> = model.instances.iter().map(|instance| instance.name.clone()).collect();
        let places = objects.iter().enumerate().rev().map(|(place, name)| (name.clone(), place)).collect();
        let values: Vec<Option<(&'static str, Attributes)>> = (0..objects.len()).map(|index| model.resolve(index).map(|resolved| (resolved.built_in, with_own_values(resolved)))).collect();
        let mut classes: Vec<String> = Vec::new();
        let mut members = HashMap::new();
        let own = model.classes.iter().map(|class| class.name.as_str());
        for name in own.chain(crabsim_model::BUILT_IN_OBJECT_CLASSES).filter(|name| !model.is_mu_class(name)) {
            let of: Vec<usize> = model.instances_of(name).into_iter().map(|id| id as usize).collect();
            if !of.is_empty() && !members.contains_key(name) {
                classes.push(name.to_string());
            }
            members.insert(name.to_string(), of);
        }
        let counts: Vec<(String, usize)> = classes.iter().map(|name| (name.clone(), members[name].len())).collect();
        let subjects = Arc::new(crate::expecting::subjects(model, &counts));
        let changeable = |place: usize| values[place].as_ref().is_none_or(|(built_in, _)| is_changeable(built_in));
        let of_classes = classes.iter().filter(|name| members[*name].iter().any(|&place| changeable(place))).map(|name| {
            let count = members[name].len();
            Entry::shown(format!("{CLASS}{name}"), name.clone(), format!("class, {count} object{}", if count == 1 { "" } else { "s" }))
        });
        let of_objects = (0..objects.len()).filter(|&place| changeable(place)).map(|place| Entry::new(objects[place].clone(), crabsim_model::own_name(&model.instances[place].class)));
        let detours: Vec<Entry> = of_classes.clone().map(|class| Entry { value: class.name.clone(), ..class }).chain(of_objects.clone()).collect();
        let offered = std::iter::once(Entry::shown(format!("{CLASS}{ALL_OBJECTS}"), ALL_OBJECTS, "")).chain(of_classes).chain(of_objects).collect();
        let is_order_list = |place: &usize| values[*place].as_ref().is_some_and(|_| model.chain(&model.instances[*place].class).is_some_and(|(chain, _)| chain.iter().any(|link| link.name == crabsim_model::ORDER_LIST)));
        let order_lists = (0..objects.len()).filter(is_order_list).map(|place| Entry::new(objects[place].clone(), "")).collect();
        let mu_classes = Arc::new(model.mu_classes().into_iter().map(Entry::from).collect());
        Facts { mu_classes, own: OwnType::all_of(model), of: of.map(str::to_string), nesting: Nesting::of(model), places, members, offered: Arc::new(offered), order_lists: Arc::new(order_lists), detours: Arc::new(detours), subjects, values, objects, tables: HashMap::new(), warned: false, outdated: false }
    }

    /// Whether it is of the model file with this hash.
    pub fn is_of(&self, of: Option<&str>) -> bool {
        of.is_some() && self.of.as_deref() == of
    }

    pub(crate) fn version(&self) -> Option<&str> {
        self.of.as_deref()
    }

    /// Each class's place in the lists.
    pub(crate) fn classes_in_order(&self) -> HashMap<&str, usize> {
        self.offered.iter().enumerate().filter(|(_, entry)| entry.value.starts_with(CLASS)).map(|(place, entry)| (entry.name.as_str(), place)).collect()
    }

    /// What an expectation can be about, for its list.
    pub fn subjects(&self) -> Entries {
        self.subjects.clone()
    }

    /// What a table's line can be for, for its list.
    pub fn offered(&self) -> Entries {
        self.offered.clone()
    }

    /// What an entry of that list stands for.
    pub fn named(entry: &str) -> Named {
        match entry.strip_prefix(CLASS) {
            Some(ALL_OBJECTS) => Named::All,
            Some(class) => Named::Class(class.to_string()),
            None => Named::Object(entry.to_string()),
        }
    }

    /// Whether a scenario can change anything of this object: not of a table.
    pub fn can_change(&self, object: &str) -> bool {
        self.places.get(object).and_then(|&place| self.values[place].as_ref()).is_some_and(|(built_in, _)| is_changeable(built_in))
    }

    /// What a value of `what` is picked from: the objects or classes it can name, or an enum's words.
    pub(crate) fn offers(&self, what: &What) -> Entries {
        match &what.attribute {
            Changeable::Of(Attribute::Orders) => self.order_lists.clone(),
            Changeable::Of(Attribute::MuClass) => self.mu_classes.clone(),
            Changeable::Own(name) => self.own.get(name).map(|own| own.offers.clone()).unwrap_or_default(),
            _ => self.detours.clone(),
        }
    }

    /// The type of the values `what` takes: `None` for an attribute the model hasn't.
    pub fn value_type(&self, what: &What) -> Option<ValueType> {
        match &what.attribute {
            Changeable::Own(name) => self.own.get(name).map(|own| ValueType::Single(own.kind.clone())),
            attribute => attribute.value_type(),
        }
    }

    /// The value typed for `what`, read by its type, or why it can't be this one's.
    pub fn read(&self, what: &What, typed: &str) -> Result<NewValue, String> {
        let typed = typed.trim();
        match &what.attribute {
            Changeable::Own(name) => self.own.get(name).ok_or_else(|| format!("the model has no `{name}` to change"))?.read(name, typed),
            _ => what.read(typed),
        }
    }

    /// What stands in the empty field for a value of `what`.
    pub fn hint(&self, what: &What) -> String {
        let Changeable::Own(name) = &what.attribute else { return format!("such as {}", what.hint()) };
        match self.own.get(name).map(|own| &own.kind) {
            Some(kind) if takes_relative(kind) => format!("such as {} or -10%", example(kind)),
            Some(Type::String) | None => "a text".to_string(),
            Some(kind) => format!("such as {}", example(kind)),
        }
    }

    /// What `scenario` changes: `None` while it isn't worked out yet.
    pub(crate) fn table(&self, scenario: &str) -> Option<&Worked> {
        self.tables.get(scenario)
    }

    /// The objects `named` stands for, by place. None for a name the model hasn't.
    pub(crate) fn reached(&self, named: &Named) -> Vec<usize> {
        match named {
            Named::All => (0..self.objects.len()).filter(|&place| self.values[place].as_ref().is_some_and(|(built_in, _)| is_changeable(built_in))).collect(),
            Named::Class(class) => self.members.get(class).cloned().unwrap_or_default(),
            Named::Object(object) => self.places.get(object).copied().into_iter().collect(),
        }
    }

    /// Whether the model has this object or class.
    pub(crate) fn knows(&self, named: &Named) -> bool {
        match named {
            Named::All => true,
            Named::Class(class) => self.members.contains_key(class),
            Named::Object(object) => self.places.contains_key(object),
        }
    }

    /// Whether the object at `place` has what `what` changes, in the model as it is.
    pub(crate) fn has(&self, place: usize, what: &What) -> bool {
        let Some((built_in, attributes)) = &self.values[place] else { return false };
        // A Source's orders say how many MUs it makes, so it has no limit to change.
        let by_orders = what.attribute == Changeable::Of(Attribute::Limit) && attributes.orders.is_some();
        // Of the user's own not one that holds rows, which no scenario changes.
        let declares = |name: &String| self.own.contains_key(name) && attributes.own_attributes.iter().flatten().any(|own| own.name == *name);
        let has_it = if let Changeable::Own(name) = &what.attribute { declares(name) } else { what.attribute.applies_to(built_in) };
        has_it && !by_orders && (!what.attribute.about_breakdowns() || attributes.failures.iter().flatten().any(|failures| what.profile.as_ref().is_none_or(|profile| failures.name == *profile)))
    }

    /// What can be changed of these: what at least one of their objects has, breakdowns also by
    /// failure profile where an object has several. Everything while there are none.
    pub fn whats(&self, of: &[Named]) -> Vec<What> {
        let reached: BTreeSet<usize> = of.iter().flat_map(|named| self.reached(named)).collect();
        let mut whats = Vec::new();
        for attribute in Changeable::ALL {
            let all = What::all_of(attribute.clone());
            if of.is_empty() || reached.iter().any(|&place| self.has(place, &all)) {
                whats.push(all);
            }
            if attribute.about_breakdowns() {
                let several = reached.iter().filter_map(|&place| self.values[place].as_ref()?.1.failures.as_ref()).filter(|profiles| profiles.len() > 1);
                let profiles: BTreeSet<&String> = several.flatten().map(|failures| &failures.name).collect();
                whats.extend(profiles.into_iter().map(|profile| What { attribute: attribute.clone(), profile: Some(profile.clone()) }));
            }
        }
        let declared: HashSet<&str> = reached.iter().filter_map(|&place| self.values[place].as_ref()?.1.own_attributes.as_ref()).flatten().map(|own| own.name.as_str()).collect();
        let own = self.own.keys().filter(|name| of.is_empty() || declared.contains(name.as_str()));
        whats.extend(own.map(|name| What::all_of(Changeable::Own(name.clone()))));
        whats
    }
}

/// What an object has, each attribute of the user's own with its value as its default, also where that
/// is only its type's, such as 0%.
pub(crate) fn with_own_values(resolved: Resolved) -> Attributes {
    let Resolved { mut attributes, own, .. } = resolved;
    for declared in attributes.own_attributes.iter_mut().flatten().filter(|declared| declared.default.is_none()) {
        declared.default = own.iter().find(|own| own.name == declared.name).map(|own| own.value.clone());
    }
    attributes
}

/// An object's own values of what a row changes, in words, one for each failure profile meant:
/// `None` for one with no single value, such as a process time by rules, and none for breakdowns.
pub(crate) fn own_values(what: &What, attributes: &Attributes) -> Vec<Option<String>> {
    let number = |value: f64| format!("{}", (value * 1e6).round() / 1e6);
    let share = |share: f64| format!("{}%", (share * 1e4).round() / 1e2);
    let attribute = match &what.attribute {
        Changeable::Of(attribute) => *attribute,
        // As `with_own_values` gives them.
        Changeable::Own(name) => {
            let own = attributes.own_attributes.iter().flatten().find(|own| own.name == *name);
            return vec![Some(match own.map(|own| (&own.kind, &own.default)) {
                Some((Type::Table, _)) => "a table".to_string(),
                Some((Type::List(_), _)) => "a list".to_string(),
                Some((_, Some(value))) => typed_value(&NewValue::Own(value.clone())),
                _ => "none".to_string(),
            })];
        }
        about => {
            let meant = attributes.failures.iter().flatten().filter(|failures| what.profile.as_ref().is_none_or(|profile| failures.name == *profile));
            return meant
                .filter_map(|failures| match about {
                    Changeable::Availability => Some(Some(share(failures.availability_share()))),
                    Changeable::RepairTime => Some(Some(typed_time(failures.repair_time.mean()))),
                    _ => None,
                })
                .collect();
        }
    };
    let time = |time: Option<SimTime>| time.map(typed_time);
    let yes = |yes: Option<bool>| yes.map(|yes| if yes { "yes" } else { "no" }.to_string());
    vec![match attribute {
        Attribute::Limit if attributes.orders.is_some() => Some("by its orders".to_string()),
        Attribute::Interval => time(attributes.interval),
        Attribute::ProcessTime if attributes.process_time_rules.is_some() => None,
        Attribute::ProcessTime => time(attributes.process_time),
        Attribute::LoadTime => time(attributes.load_time),
        Attribute::UnloadTime => time(attributes.unload_time),
        Attribute::IndexTime => time(attributes.index_time),
        Attribute::DwellingTime => time(attributes.dwelling_time),
        Attribute::SwitchTime => time(attributes.switch_time),
        Attribute::ReleaseTime => time(attributes.release_time),
        Attribute::TurnTime => time(attributes.turn_time),
        Attribute::Speed => attributes.speed.map(number),
        Attribute::Gap => attributes.gap.map(number),
        Attribute::Capacity => attributes.capacity.as_ref().map(|capacity| match capacity {
            Capacity::Limited(count) => count.to_string(),
            Capacity::Unlimited => "unlimited".to_string(),
        }),
        Attribute::StartingMus => attributes.starting_mus.map(|count| count.to_string()),
        Attribute::MuClass if attributes.orders.is_some() => Some("by its orders".to_string()),
        Attribute::MuClass => Some(attributes.mu_class.clone().unwrap_or_else(|| "none".to_string())),
        Attribute::Limit => Some(attributes.limit.map_or_else(|| "none".to_string(), |count| count.to_string())),
        // One without says so, or nothing would stand beside the row.
        Attribute::Orders => Some(attributes.orders.clone().unwrap_or_else(|| "none".to_string())),
        Attribute::Detour => Some(attributes.detour.clone().unwrap_or_else(|| "none".to_string())),
        Attribute::Accumulating => yes(attributes.accumulating),
        Attribute::StopFreezesDwelling => yes(attributes.stop_freezes_dwelling),
        _ => None,
    }]
}

/// A row in words for reading alone, such as in a request: "Production station except M05:
/// availability 94%".
pub fn row_words(row: &Value) -> String {
    crabsim_catalogue::changed_value_words(row).replacen("every object", ALL_OBJECTS, 1)
}
