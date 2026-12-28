//! A scenario's settings and changed values, as the What the model must do tab shows and edits
//! them (ADR 0043, spec issue 386): which objects a row names, typed as one text such as
//! `Production station except M05` with names suggested, what it changes and to which value, how
//! many objects it reaches and what they have in the model. Whether a row is sound is asked of
//! `crabsim-model`, on the scenario with the row as typed. Plain Rust with no egui types.

use crate::pick::{Entries, Entry, Picking};
use crabsim::SimTime;
use crabsim_model::scenario::{ChangedValue, Changeable, Except, NewValue, Scenario};
use crabsim_model::{Attribute, Attributes, Capacity, Failures, Model};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

// ---------- Its settings ----------

/// A time as a person types it: `20d`, `8h`, `90s`, or as crabsim writes it otherwise.
pub fn typed_time(time: SimTime) -> String {
    let millis = time.as_millis();
    for (unit, size) in [("d", 86_400_000), ("h", 3_600_000), ("min", 60_000), ("s", 1_000)] {
        if millis > 0 && millis.is_multiple_of(size) {
            return format!("{}{unit}", millis / size);
        }
    }
    if millis == 0 { "0s".to_string() } else { crabsim::time::format_time_exact(time) }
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

// ---------- Which objects ----------

/// What a name in a row stands for. An object may have its class's name, as `Drain` does in the
/// demo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Object,
    Class,
}

/// Every object, as a row says it.
pub const ALL_OBJECTS: &str = "all objects";
const EXCEPT: &str = "except";

/// Which objects a row names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Which {
    pub all: bool,
    pub objects: Vec<String>,
    pub classes: Vec<String>,
    pub except: Except,
}

impl Which {
    fn of(row: &ChangedValue) -> Which {
        Which { all: row.all, objects: row.objects.clone(), classes: row.classes.clone(), except: row.except.clone() }
    }

    /// As the row's field shows it.
    fn text(&self) -> String {
        let listed = |objects: &[String], classes: &[String]| objects.iter().chain(classes).cloned().collect::<Vec<_>>().join(", ");
        let mut text = if self.all { ALL_OBJECTS.to_string() } else { listed(&self.objects, &self.classes) };
        if !self.except.is_empty() {
            text += &format!(" {EXCEPT} {}", listed(&self.except.objects, &self.except.classes));
        }
        text
    }

    /// What each of its names stands for.
    fn meant(&self) -> HashMap<String, Kind> {
        let of = |names: &[String], kind| names.iter().map(|name| (name.clone(), kind)).collect::<Vec<_>>();
        [of(&self.objects, Kind::Object), of(&self.classes, Kind::Class), of(&self.except.objects, Kind::Object), of(&self.except.classes, Kind::Class)].into_iter().flatten().collect()
    }
}

/// Why typed text doesn't say which objects a row is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unclear {
    /// Nothing is named.
    Nothing,
    /// An object and a class have this name: the user says which is meant.
    Both(String),
}

/// A piece of a row's typed objects, with where in the text it begins.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Name(String),
    Except,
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

    /// The value it can only have: a row turns breakdowns off, and nothing else.
    pub fn only_value(&self) -> Option<&'static str> {
        (self.attribute == Changeable::Breakdowns).then_some("off")
    }

    /// What its value field shows while empty.
    pub fn hint(&self) -> &'static str {
        match self.attribute {
            Changeable::Availability => "94%",
            Changeable::Of(crabsim_model::Attribute::Capacity | crabsim_model::Attribute::Limit | crabsim_model::Attribute::StartingMus) => "10",
            Changeable::Of(crabsim_model::Attribute::Accumulating | crabsim_model::Attribute::StopFreezesDwelling) => "yes or no",
            Changeable::Of(crabsim_model::Attribute::Speed | crabsim_model::Attribute::Gap) => "0.5 or -10%",
            Changeable::Of(crabsim_model::Attribute::Orders) => "an order list",
            Changeable::Of(crabsim_model::Attribute::Detour) => "an object or a class",
            _ => "45s or -10%",
        }
    }

    /// The value typed, or why it can't be this one's.
    fn read(&self, typed: &str) -> Result<NewValue, String> {
        let typed = typed.trim();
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

/// A row's value as its field shows it.
fn typed_value(value: &NewValue) -> String {
    match value {
        NewValue::Time(time) => typed_time(*time),
        NewValue::YesNo(yes) => if *yes { "yes" } else { "no" }.to_string(),
        value => value.text(),
    }
}

// ---------- A row ----------

/// A row of changed values as it is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RowEdit {
    /// The row of the model file it changes: none for a new one.
    pub was: Option<ChangedValue>,
    pub objects: String,
    /// What the names in `objects` stand for, where it was said: by the row changed, by the
    /// suggestion taken or by the objects selected.
    pub meant: HashMap<String, Kind>,
    pub what: Option<What>,
    pub value: String,
}

impl RowEdit {
    pub fn of(row: &ChangedValue) -> RowEdit {
        let which = Which::of(row);
        RowEdit {
            was: Some(row.clone()),
            objects: which.text(),
            meant: which.meant(),
            what: Some(What { attribute: row.attribute, profile: row.profile.clone() }),
            value: typed_value(&row.value),
        }
    }

    /// Whether what is typed differs from the row it changes, or a new one has anything.
    pub fn changed(&self) -> bool {
        let before = self.was.as_ref().map(RowEdit::of).unwrap_or_default();
        *self != before
    }

    /// Chooses what it changes: breakdowns take their only value with them.
    pub fn choose(&mut self, what: What) {
        let forced = |what: &What| what.only_value().unwrap_or_default().to_string();
        if what.only_value().is_some() || self.what.as_ref().is_some_and(|before| before.only_value().is_some()) {
            self.value = forced(&what);
        }
        self.what = Some(what);
    }

    /// Adds these objects, such as those selected on the canvas, to those it names.
    pub fn take(&mut self, objects: &[String], facts: &Facts) {
        for name in objects {
            if self.pieces(facts).iter().any(|(_, piece)| *piece == Piece::Name(name.clone())) && self.meant.get(name) != Some(&Kind::Class) {
                continue;
            }
            // What is named after `except` stays there, and what is added goes before it.
            let except = self.pieces(facts).into_iter().find(|(_, piece)| *piece == Piece::Except).map(|(at, _)| at);
            let (named, left_out) = self.objects.split_at(except.unwrap_or(self.objects.len()));
            let named = named.trim().trim_end_matches(',').trim_end();
            let named = if named.is_empty() { name.clone() } else { format!("{named}, {name}") };
            self.objects = if left_out.is_empty() { named } else { format!("{named} {left_out}") };
            self.meant.insert(name.clone(), Kind::Object);
        }
    }

    /// What is typed as names and the word except, each with where it begins. A name of the
    /// model's is found whole, whatever is in it.
    fn pieces(&self, facts: &Facts) -> Vec<(usize, Piece)> {
        let text = &self.objects;
        let mut found = Vec::new();
        let mut at = 0;
        // What may follow a name: the next one, the word except, or nothing.
        let ends = |rest: &str| {
            let after = rest.trim_start();
            after.is_empty() || after.starts_with(',') || (after.len() < rest.len() && word(after, EXCEPT))
        };
        while at < text.len() {
            let rest = &text[at..];
            let c = rest.chars().next().expect("not at the end");
            if c.is_whitespace() || c == ',' {
                at += c.len_utf8();
                continue;
            }
            let known = facts.longest_first.iter().find(|name| rest.starts_with(name.as_str()) && ends(&rest[name.len()..]));
            if let Some(name) = known {
                found.push((at, Piece::Name(name.clone())));
                at += name.len();
            } else if word(rest, EXCEPT) {
                found.push((at, Piece::Except));
                at += EXCEPT.len();
            } else {
                let end = (0..=rest.len()).filter(|&end| rest.is_char_boundary(end)).find(|&end| end > 0 && ends(&rest[end..])).unwrap_or(rest.len());
                found.push((at, Piece::Name(rest[..end].trim_end().to_string())));
                at += end;
            }
        }
        found
    }

    /// Which objects are meant. A name nothing has counts as an object's, for the model to refuse
    /// with the name it is closest to.
    pub fn which(&self, facts: &Facts) -> Result<Which, Unclear> {
        if let Some(was) = &self.was {
            let which = Which::of(was);
            if which.text() == self.objects && which.meant() == self.meant {
                return Ok(which);
            }
        }
        let mut which = Which::default();
        let mut excepting = false;
        for (_, piece) in self.pieces(facts) {
            let name = match piece {
                Piece::Except => {
                    excepting = true;
                    continue;
                }
                Piece::Name(name) => name,
            };
            let (object, class) = (facts.is_object(&name), facts.is_class(&name));
            if !excepting && !object && !class && [ALL_OBJECTS, "all", "every object"].contains(&name.to_lowercase().as_str()) {
                which.all = true;
                continue;
            }
            let kind = match (object, class) {
                (true, true) => *self.meant.get(&name).ok_or_else(|| Unclear::Both(name.clone()))?,
                (false, true) => Kind::Class,
                _ => Kind::Object,
            };
            let list = match (excepting, kind) {
                (false, Kind::Object) => &mut which.objects,
                (false, Kind::Class) => &mut which.classes,
                (true, Kind::Object) => &mut which.except.objects,
                (true, Kind::Class) => &mut which.except.classes,
            };
            if !list.contains(&name) {
                list.push(name);
            }
        }
        if !which.all && which.objects.is_empty() && which.classes.is_empty() {
            return Err(Unclear::Nothing);
        }
        Ok(which)
    }

    /// Says what `name` stands for, where an object and a class have it.
    pub fn mean(&mut self, name: &str, kind: Kind) {
        self.meant.insert(name.to_string(), kind);
    }

    /// The name being typed, the last one, with where it begins: empty after a comma or the word
    /// except.
    fn typing(&self, facts: &Facts) -> (usize, String) {
        let text = &self.objects;
        match self.pieces(facts).pop() {
            Some((at, Piece::Name(name))) if !text.trim_end().ends_with(',') => (at, name),
            _ => (text.len(), String::new()),
        }
    }

    /// Whether a name is being typed that isn't one of the model's yet, which Enter completes.
    pub fn completes(&self, facts: &Facts) -> bool {
        !self.typing(facts).1.is_empty() && !self.suggestions(facts).is_empty() && !matches!(self.which(facts), Err(Unclear::Both(_)))
    }

    /// The names that complete what is typed, classes first, since a row is mostly for many
    /// objects: all of them while nothing is typed. None once a name is whole and it is clear what
    /// it stands for.
    pub fn suggestions(&self, facts: &Facts) -> Picking {
        let (at, typed) = self.typing(facts);
        let (object, class) = (facts.is_object(&typed), facts.is_class(&typed));
        if (object || class) && !(object && class && !self.meant.contains_key(&typed)) {
            return Picking::default();
        }
        // `every object` stands alone, so it is offered first and only at the start.
        Picking::narrowed_to(if at == 0 { facts.offered.clone() } else { facts.offered_after.clone() }, &typed)
    }

    /// Takes a suggestion in place of the name being typed.
    pub fn complete(&mut self, suggestion: &Entry, facts: &Facts) {
        let kind = if suggestion.value.starts_with(CLASS) { Kind::Class } else { Kind::Object };
        let (at, _) = self.typing(facts);
        let before = &self.objects[..at];
        let space = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
        self.objects = format!("{before}{space}{}", suggestion.name);
        if suggestion.name != ALL_OBJECTS {
            self.meant.insert(suggestion.name.clone(), kind);
        }
    }

    /// The row as typed, or what is missing or wrong in it by itself.
    pub fn row(&self, facts: &Facts) -> Result<ChangedValue, String> {
        let which = self.which(facts).map_err(|unclear| match unclear {
            Unclear::Nothing => "Say which objects, such as `Production station except M05`".to_string(),
            Unclear::Both(name) => format!("`{name}` is a class and an object"),
        })?;
        let what = self.what.as_ref().ok_or("Choose what changes")?;
        if self.value.trim().is_empty() {
            return Err(format!("Give the value it has in this scenario, such as {}", what.hint()));
        }
        let value = what.read(&self.value)?;
        Ok(ChangedValue { all: which.all, objects: which.objects, classes: which.classes, except: which.except, attribute: what.attribute, profile: what.profile.clone(), value })
    }
}

/// Whether `text` begins with this word, case aside.
fn word(text: &str, word: &str) -> bool {
    text.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word)) && !text[word.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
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

// ---------- What the model says about rows ----------

/// A row looked at in its scenario: what stands beside it, or why it can't be saved or run.
pub type Looked = Result<Beside, String>;

/// What stands beside a sound row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Beside {
    /// Such as "27 stations, 97% in the model".
    pub says: String,
    /// What is probably a mistake in it, for a row of the model file.
    pub warning: Option<String>,
}

/// What rows are read and looked at with, worked out once for each version of the model: its
/// names, each object's values, and every row looked at so far.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// The hash of the model file it is of.
    of: Option<String>,
    objects: Vec<String>,
    /// Every class's objects, by index.
    members: HashMap<String, Vec<usize>>,
    /// Every name, the longest first.
    longest_first: Vec<String>,
    /// The names a row's field offers at its start, and after another name.
    offered: Entries,
    offered_after: Entries,
    /// What an expectation can be about.
    subjects: Entries,
    /// Each object's built-in class and values.
    values: Vec<Option<(&'static str, Attributes)>>,
    /// The warnings about scenarios, by where they are.
    warnings: Vec<(String, String)>,
    /// Each version of a scenario's rows looked at, row by row.
    looked: HashMap<String, Vec<Looked>>,
    /// The model has changed since, and these are of the version before until its own are worked
    /// out: they still say what they said, and nothing new.
    pub outdated: bool,
}

/// What a class's entry gives before its name, so that an object called the same is told apart.
const CLASS: &str = "class ";

/// The most versions of rows `Facts` keeps before it looks afresh.
const LOOKED_KEPT: usize = 256;

impl Facts {
    /// As `new`, with every row of the file looked at: a few hundred milliseconds on a very large
    /// model, so the window works it out away from its drawing thread (`Workspace::read_behind`).
    pub fn worked_out(model: &Model, of: Option<&str>) -> Facts {
        let mut facts = Facts::new(model, of);
        for scenario in model.scenarios.iter().filter(|scenario| !scenario.changes.is_empty()) {
            facts.look(model, scenario, &scenario.changes, 0);
        }
        facts
    }

    /// Of `model`, whose file's hash is `of`.
    pub fn new(model: &Model, of: Option<&str>) -> Facts {
        let objects: Vec<String> = model.instances.iter().map(|instance| instance.name.clone()).collect();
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
        let mut longest_first: Vec<String> = objects.iter().chain(members.keys()).filter(|name| !name.is_empty()).cloned().collect();
        longest_first.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        longest_first.dedup();
        let counts: Vec<(String, usize)> = classes.iter().map(|name| (name.clone(), members[name].len())).collect();
        let subjects = Arc::new(crate::expecting::subjects(model, &counts));
        let of_classes = classes.iter().map(|name| {
            let count = members[name].len();
            Entry::shown(format!("{CLASS}{name}"), name.clone(), format!("class, {count} object{}", if count == 1 { "" } else { "s" }))
        });
        let of_objects = model.instances.iter().map(|instance| Entry::new(instance.name.clone(), crabsim_model::own_name(&instance.class)));
        let offered_after: Vec<Entry> = of_classes.chain(of_objects).collect();
        let offered = std::iter::once(Entry::shown(format!("{CLASS}{ALL_OBJECTS}"), ALL_OBJECTS, "")).chain(offered_after.iter().cloned()).collect();
        let values = (0..objects.len()).map(|index| model.resolve(index).map(|resolved| (resolved.built_in, resolved.attributes))).collect();
        // Without its expectations: whether those can be met takes seconds on a very large model,
        // and is `get_status`'s to say.
        let mut bare = model.clone();
        bare.expectations.clear();
        bare.requests.clear();
        let warnings = if bare.check().is_empty() { bare.warnings().into_iter().filter(|warning| warning.pointer.starts_with("/scenarios/")).map(|warning| (warning.pointer, warning.message)).collect() } else { Vec::new() };
        Facts { of: of.map(str::to_string), objects, members, longest_first, offered: Arc::new(offered), offered_after: Arc::new(offered_after), subjects, values, warnings, looked: HashMap::new(), outdated: false }
    }

    /// Whether it is of the model file with this hash.
    pub fn is_of(&self, of: Option<&str>) -> bool {
        of.is_some() && self.of.as_deref() == of
    }

    /// What an expectation can be about, for its list.
    pub fn subjects(&self) -> Entries {
        self.subjects.clone()
    }

    fn is_object(&self, name: &str) -> bool {
        self.objects.iter().any(|object| object == name)
    }

    /// Whether it is a class of objects, one without any too.
    fn is_class(&self, name: &str) -> bool {
        self.members.contains_key(name)
    }

    /// The objects meant, by index.
    fn reached(&self, which: &Which) -> Vec<usize> {
        let of = |objects: &[String], classes: &[String]| -> BTreeSet<usize> {
            let named = self.objects.iter().enumerate().filter(|(_, name)| objects.contains(name)).map(|(index, _)| index);
            named.chain(classes.iter().filter_map(|class| self.members.get(class)).flatten().copied()).collect()
        };
        let named = if which.all { (0..self.objects.len()).collect() } else { of(&which.objects, &which.classes) };
        let out = of(&which.except.objects, &which.except.classes);
        named.difference(&out).copied().collect()
    }

    fn failures(&self, index: usize) -> &[Failures] {
        self.values[index].as_ref().and_then(|(_, attributes)| attributes.failures.as_deref()).unwrap_or_default()
    }

    /// What a row for these objects can change: what at least one of them has, breakdowns also by
    /// failure profile where an object has several. Everything while it isn't clear which.
    pub fn whats(&self, edit: &RowEdit) -> Vec<What> {
        let reached = edit.which(self).map(|which| self.reached(&which)).unwrap_or_default();
        let mut whats = Vec::new();
        for attribute in Changeable::ALL {
            // A Source's orders say how many MUs it makes, so it has no limit to change.
            let by_orders = |attributes: &Attributes| attribute == Changeable::Of(Attribute::Limit) && attributes.orders.is_some();
            let has = |index: &usize| self.values[*index].as_ref().is_some_and(|(built_in, attributes)| attribute.applies_to(built_in) && !by_orders(attributes)) && (!attribute.about_breakdowns() || !self.failures(*index).is_empty());
            if reached.is_empty() || reached.iter().any(has) {
                whats.push(What::all_of(attribute));
            }
            if attribute.about_breakdowns() {
                let profiles: BTreeSet<&String> = reached.iter().map(|index| self.failures(*index)).filter(|profiles| profiles.len() > 1).flatten().map(|failures| &failures.name).collect();
                whats.extend(profiles.into_iter().map(|profile| What { attribute, profile: Some(profile.clone()) }));
            }
        }
        if let Some(chosen) = edit.what.as_ref().filter(|chosen| !whats.contains(chosen)) {
            whats.push(chosen.clone());
        }
        whats
    }

    /// Looks at row `place` of `scenario`, whose rows are `rows`, in `model`: worked out once for
    /// each version of the scenario. `None` for a version these facts are too old to know.
    pub fn look(&mut self, model: &Model, scenario: &Scenario, rows: &[ChangedValue], place: usize) -> Option<Looked> {
        let key = format!("{}\n{rows:?}", scenario.name);
        if !self.looked.contains_key(&key) {
            if self.outdated {
                return None;
            }
            if self.looked.len() >= LOOKED_KEPT {
                self.looked.clear();
            }
            let looked = self.look_at(model, scenario, rows);
            self.looked.insert(key.clone(), looked);
        }
        Some(self.looked[&key][place].clone())
    }

    /// Looks at each of `rows` at once, in one run through the model.
    fn look_at(&self, model: &Model, scenario: &Scenario, rows: &[ChangedValue]) -> Vec<Looked> {
        let nothing = || rows.iter().map(|_| Ok(Beside::default())).collect();
        let Some(index) = model.scenarios.iter().position(|known| known.name == scenario.name) else { return nothing() };
        let mut trial = model.clone();
        trial.expectations.clear();
        trial.requests.clear();
        trial.scenarios = vec![Scenario { changes: rows.to_vec(), ..model.scenarios[index].clone() }];
        let about = |scenario: usize, place: usize, pointer: &str| {
            let at = format!("/scenarios/{scenario}/changes/{place}");
            pointer == at || pointer.starts_with(&format!("{at}/"))
        };
        match trial.in_scenario(&scenario.name) {
            // One without a problem of its own isn't worked out until the others are right.
            Some(Err(problems)) => (0..rows.len())
                .map(|place| match problems.iter().find(|problem| about(0, place, &problem.pointer)) {
                    Some(problem) => Err(crate::status::capitalised(&problem.message)),
                    None => Ok(Beside::default()),
                })
                .collect(),
            Some(Ok(run)) => {
                let as_saved = scenario.changes == rows;
                let warning = |place: usize| self.warnings.iter().find(|(pointer, _)| as_saved && about(index, place, pointer)).map(|(_, message)| crate::status::capitalised(message));
                rows.iter().enumerate().map(|(place, row)| Ok(Beside { says: self.says(row, &run.changed[place], &run.model), warning: warning(place) })).collect()
            }
            None => nothing(),
        }
    }

    /// How many objects a row changed and what they have in the model, such as "27 stations, 97%
    /// in the model".
    fn says(&self, row: &ChangedValue, changed: &[usize], inside: &Model) -> String {
        let kinds: BTreeSet<&str> = changed.iter().filter_map(|&index| self.values[index].as_ref()).map(|(built_in, _)| *built_in).collect();
        let kind = match kinds.first() {
            Some(kind) if kinds.len() == 1 => crate::help::in_words(kind).to_lowercase(),
            _ => "object".to_string(),
        };
        let mut says = match changed.len() {
            0 => "no breakdowns in the model anyway".to_string(),
            count => format!("{count} {kind}{}", if count == 1 { "" } else { "s" }),
        };
        let what = What { attribute: row.attribute, profile: row.profile.clone() };
        let of = |attributes: &Attributes| own_values(&what, attributes);
        let own: Vec<Option<String>> = changed.iter().filter_map(|&index| self.values[index].as_ref()).flat_map(|(_, attributes)| of(attributes)).collect();
        let Some(own) = own.into_iter().collect::<Option<Vec<String>>>().filter(|own| !own.is_empty()) else { return says };
        let same = own.iter().all(|value| *value == own[0]);
        match (&row.value, same) {
            (NewValue::Relative(_), false) => says += &format!(", each from its own {}", what.label()),
            (NewValue::Relative(_), true) => {
                let now = changed.first().and_then(|&index| inside.resolve(index)).and_then(|resolved| of(&resolved.attributes).into_iter().next().flatten());
                says += &format!(", {} in the model", own[0]);
                if let Some(now) = now {
                    says += &format!(", {now} here");
                }
            }
            (_, true) => says += &format!(", {} in the model", own[0]),
            (_, false) => says += ", each its own in the model",
        }
        says
    }
}

/// An object's own values of what a row changes, in words, one for each failure profile meant:
/// `None` for one with no single value, such as a process time by rules, and none for breakdowns.
pub(crate) fn own_values(what: &What, attributes: &Attributes) -> Vec<Option<String>> {
    let number = |value: f64| format!("{}", (value * 1e6).round() / 1e6);
    let share = |share: f64| format!("{}%", (share * 1e4).round() / 1e2);
    let attribute = match what.attribute {
        Changeable::Of(attribute) => attribute,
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
        Attribute::Limit => attributes.limit.map(|count| count.to_string()),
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
