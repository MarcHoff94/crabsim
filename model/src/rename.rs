//! Renaming a class in a model held in memory (ADR 0040, spec issue 339, PR M3): every place
//! that names it, as the catalogue's `rename_class` does in a file. Linking a library prefixes its
//! classes' paths with its name, and upgrading applies the moves its versions recorded, so both
//! rename classes this way. [`rename_in_file`] does it in a file's JSON, whatever its problems
//! (ADR 0041).

use crate::carrying::OLDER_NAME;
use crate::rules::{rename_in_cells, Cond, Line, TimeLine};
use crate::shapes::{rename_columns_in_json, rename_enum_in_columns, rename_rows_in_json, rename_type_in_json, ClassShapes, LibraryNames, Shapes, What};
use crate::{escape, Attributes, Choose, CodeFiles, DistributionStrategy, Lookup, Model, RequestState, Type, UnloadChoose, WorkStep, PATH_SEPARATOR};
use crabsim_code::Signature;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Renames `from` to `to` where `name` is it.
fn rename(name: &mut String, from: &str, to: &str) {
    if name == from {
        *name = to.to_string();
    }
}

/// Renames the places MUs go to in a work plan.
fn rename_steps(plan: &mut Option<Vec<WorkStep>>, from: &str, to: &str) {
    for step in plan.iter_mut().flatten() {
        rename(&mut step.at, from, to);
    }
}

fn rename_distribution(strategy: &mut DistributionStrategy, from: &str, to: &str, places: bool, shapes: &Shapes) {
    match strategy {
        DistributionStrategy::Rules(rules) => {
            for text in &mut rules.lines {
                if let Some(renamed) = Line::parse(text).ok().and_then(|line| line.renamed_with(from, to, true, places, shapes)) {
                    *text = renamed.text();
                }
            }
            rename_distribution(&mut rules.default, from, to, places, shapes);
        }
        DistributionStrategy::Code(code) => rename_distribution(&mut code.default, from, to, places, shapes),
        _ => {}
    }
}

impl Attributes {
    /// Renames the class or MU class `from` to `to` everywhere these attributes name it: the
    /// MU class a Source makes, work plans, a detour, cross conveyors' exits, an Assembly
    /// station's main MU and parts, a Disassembly station's unloading, the type of an attribute of
    /// the user's own that is an object of it, and the lines of rules and process times by MU. A line that doesn't read is left for the model's check.
    pub fn rename_class(&mut self, from: &str, to: &str) {
        self.rename_class_with(from, to, true, &ClassShapes::default(), &Shapes::default());
    }

    /// The same with the tables these attributes give, whose columns `its` has, and the lines reading
    /// tables with the columns of `shapes`. Without `places` an instance has the name too, which is
    /// then what a place MUs go to names: work plans, a detour, exits, and a line's destination or step.
    fn rename_class_with(&mut self, from: &str, to: &str, places: bool, its: &ClassShapes, shapes: &Shapes) {
        self.rename_class_in_tables(from, to, its);
        if let Some(class) = &mut self.mu_class {
            rename(class, from, to);
        }
        if places {
            rename_steps(&mut self.work_plan, from, to);
            if let Some(values) = &mut self.mu_values {
                rename_steps(&mut values.work_plan, from, to);
            }
            if let Some(detour) = &mut self.detour {
                rename(detour, from, to);
            }
            for names in self.exits.iter_mut().flat_map(|exits| exits.values_mut()) {
                names.iter_mut().for_each(|name| rename(name, from, to));
            }
        }
        if let Some(Choose::Class(class)) = &mut self.main {
            rename(class, from, to);
        }
        for part in self.parts.iter_mut().flatten() {
            if let Choose::Class(class) = &mut part.choose {
                rename(class, from, to);
            }
        }
        for line in self.unload.iter_mut().flatten() {
            if let UnloadChoose::Class(class) = &mut line.choose {
                rename(class, from, to);
            }
        }
        if let Some(strategy) = &mut self.distribution {
            rename_distribution(strategy, from, to, places, shapes);
        }
        for text in self.process_time_rules.iter_mut().flatten() {
            if let Some(renamed) = TimeLine::parse(text).ok().and_then(|line| line.renamed_with(from, to, true, places, shapes)) {
                *text = renamed.text();
            }
        }
    }
}

impl Model {
    /// Renames the class or MU class `from` to `to`, moving it when `to` is another path,
    /// wherever the model names it: its own name, classes' parents, instances' classes, every
    /// attribute that names a class, scenarios' rows, and the lines of expectations and of waiting
    /// requests' drafts. An answered request's drafts are its record and stay as they were. A class of a
    /// library the model uses is renamed too, so upgrading can apply a library's moves.
    pub fn rename_class(&mut self, from: &str, to: &str) {
        self.rename_class_beyond(from, to, &Shapes::default());
    }

    /// The same in a model that holds only some of its classes, `beyond` the columns of the tables of
    /// those they derive from.
    pub(crate) fn rename_class_beyond(&mut self, from: &str, to: &str, beyond: &Shapes) {
        // An instance comes before a class of its name: in a place MUs go to, and in a line with no
        // `every` or `mean`, which is otherwise about an MU class (ADR 0036).
        let no_instance = !self.instances.iter().any(|instance| instance.name == from);
        // By the names there were, which say what a table's cells and a lookup's entries name.
        let shapes = Shapes::of(self, false, beyond);
        for class in &mut self.classes {
            class.attributes.rename_class_with(from, to, no_instance, &shapes.given(&class.name, &class.name, false), &shapes);
            rename(&mut class.name, from, to);
            rename(&mut class.parent, from, to);
        }
        for instance in &mut self.instances {
            instance.attributes.rename_class_with(from, to, no_instance, &shapes.given(&instance.name, &instance.class, true), &shapes);
            rename(&mut instance.class, from, to);
        }
        let rename_line = |text: &mut String| {
            if let Some(rule) = crate::LayoutRule::parse(text) {
                if let Some(renamed) = rule.ok().and_then(|rule| rule.renamed(from, to)) {
                    *text = renamed.text();
                }
                return;
            }
            let Ok(check) = crate::expect::Check::parse(text) else { return };
            if let Some(renamed) = renamed_check(&check, from, to, true, no_instance) {
                *text = renamed.text();
            }
        };
        for expectation in &mut self.expectations {
            rename_line(&mut expectation.text);
        }
        for request in self.requests.iter_mut().filter(|request| request.state == RequestState::Waiting) {
            for line in request.drafts.iter_mut().filter_map(|draft| draft.line.as_mut()) {
                rename_line(&mut line.text);
            }
        }
        let proposed = self.requests.iter_mut().filter(|request| request.state == RequestState::Waiting).flat_map(|request| request.scenarios.iter_mut().filter_map(|draft| draft.scenario.as_mut()));
        for scenario in self.scenarios.iter_mut().chain(proposed) {
            scenario.rename_class(from, to, no_instance);
        }
    }
}

/// Gives a call of the code module `from` the module `to`: `from.<function>` becomes
/// `to.<function>`.
fn rename_call(call: &mut crate::CodeCall, from: &str, to: &str) {
    if let Some((module, function)) = call.function.split_once('.')
        && module == from
    {
        call.function = format!("{to}.{function}");
    }
}

fn rename_module_in(strategy: &mut DistributionStrategy, from: &str, to: &str) {
    match strategy {
        DistributionStrategy::Rules(rules) => rename_module_in(&mut rules.default, from, to),
        DistributionStrategy::Code(code) => {
            rename_call(&mut code.code, from, to);
            rename_module_in(&mut code.default, from, to);
        }
        _ => {}
    }
}

impl Attributes {
    /// Renames the code module `from` to `to` in every call these attributes make: hooks on entry
    /// and exit, distribution and process time by code and observers' rows (ADR 0040, PR M4: a kept version's
    /// module is `conveyors@3`).
    pub fn rename_module(&mut self, from: &str, to: &str) {
        for hook in [&mut self.on_entry, &mut self.on_exit].into_iter().flatten() {
            rename_call(&mut hook.code, from, to);
        }
        if let Some(strategy) = &mut self.distribution {
            rename_module_in(strategy, from, to);
        }
        if let Some(call) = &mut self.process_time_code {
            rename_call(call, from, to);
        }
        for row in self.on_change.iter_mut().flat_map(|hook| hook.rows.iter_mut()) {
            if let crate::RowCall::Code(call) = &mut row.call {
                rename_call(call, from, to);
            }
        }
    }
}

impl Model {
    /// Renames the code module `from` to `to` in every call the model's hooks, classes and instances
    /// make.
    pub(crate) fn rename_module(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        let hooks = &mut self.hooks;
        for hook in [&mut hooks.before_init, &mut hooks.after_init, &mut hooks.before_reset, &mut hooks.after_reset].into_iter().flatten() {
            rename_call(hook, from, to);
        }
        for class in &mut self.classes {
            class.attributes.rename_module(from, to);
        }
        for instance in &mut self.instances {
            instance.attributes.rename_module(from, to);
        }
    }
}

/// What [`rename_in_file`] renames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renamed {
    Instance,
    /// A class or MU class of the file's own, by its path.
    Class,
    /// A folder of the file's own classes, with every class and folder in it.
    Folder,
    /// A scenario (ADR 0043).
    Scenario,
}

/// A line, or a value given to a code function, that a rename couldn't be carried into, because
/// crabsim can't read it, though it seems to name the thing renamed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NotRenamed {
    /// A JSON Pointer to the line.
    pub pointer: String,
    pub text: String,
}

/// Renames `from` to `to` in a model file's or library file's JSON, whatever its problems
/// (ADR 0041): its own name, and every value and line naming it, as [`Model::rename_class`] does in
/// a model held in memory. An answered request's drafts are its record and stay as they were.
/// Whatever doesn't have the shape of a file is left alone, and so is a line crabsim can't read,
/// which is given back when it holds the name.
///
/// Whether there is such a thing, whether `to` is free and sound, and whether a folder is still
/// kept that only `from` named, is the caller's to look after. Of several things called `from`, which is a
/// problem of its own, the first is renamed, and what names them follows it, as a view draws
/// their connections at the first.
pub fn rename_in_file(file: &mut Value, what: Renamed, from: &str, to: &str) -> Vec<NotRenamed> {
    rename_in_file_with(file, what, from, to, &LibraryNames::default())
}

/// Renames as [`rename_in_file`] does, in a file whose libraries' classes and code modules declare
/// `libraries` ([`Model::library_names`]), which the file itself doesn't say. An instance's name
/// given to a parameter of a function crabsim can't read is given back, as a line is.
pub fn rename_in_file_with(file: &mut Value, what: Renamed, from: &str, to: &str, libraries: &LibraryNames) -> Vec<NotRenamed> {
    if from == to {
        return Vec::new();
    }
    if what == Renamed::Scenario {
        rename_scenario_in_file(file, from, to);
        return Vec::new();
    }
    // By the names there were.
    let (shapes, given) = tables_in(file, &libraries.tables);
    let pairs = match what {
        Renamed::Folder => rename_folder(file, from, to),
        _ => {
            let list = if what == Renamed::Instance { "instances" } else { "classes" };
            if let Some(name) = items(file, list).filter_map(|(_, item)| item.get_mut("name")).find(|name| *name == from) {
                *name = to.into();
            }
            vec![(from.to_string(), to.to_string())]
        }
    };
    let class = what != Renamed::Instance;
    // An instance comes before a class of its name: in a place MUs go to, and in a line with no
    // `every` or `mean`, which is otherwise about an MU class (ADR 0036).
    let instances: HashSet<String> = items(file, "instances").filter_map(|(_, instance)| Some(instance.get("name")?.as_str()?.to_owned())).collect();
    // The attributes of the user's own holding objects (ADR 0044), whose values name instances, never
    // a class of the same name.
    let mut objects: HashSet<String> = HashSet::new();
    if !class {
        objects.extend(libraries.objects.iter().cloned());
    }
    for (_, owner) in items(file, "classes").filter(|_| !class) {
        objects.extend(own_attributes(owner).filter(|(_, declared)| declared.get("type").and_then(Value::as_str).is_some_and(holds_objects)).map(|(name, _)| name.clone()));
    }
    let mut renaming = FileRenaming { pairs: &pairs, class, instances, objects, shapes, folder: (what == Renamed::Folder).then_some(from), code: libraries.code.as_ref(), declared: HashMap::new(), not_renamed: Vec::new() };
    if class {
        for (_, owner) in items(file, "classes") {
            renaming.value(owner.get_mut("parent"));
        }
        for (_, owner) in items(file, "instances") {
            renaming.value(owner.get_mut("class"));
        }
    } else {
        for (_, connection) in items(file, "connections") {
            renaming.value(connection.get_mut("from"));
            renaming.value(connection.get_mut("to"));
        }
    }
    for list in ["classes", "instances"] {
        for (index, owner) in items(file, list) {
            if let Some(attributes) = owner.get_mut("attributes") {
                renaming.attributes(attributes, &format!("/{list}/{index}/attributes"));
                renaming.tables(attributes, given.get(&(list, index)));
            }
        }
    }
    for (key, hook) in file.get_mut("hooks").and_then(Value::as_object_mut).into_iter().flatten() {
        renaming.call(hook.get_mut("code"), &format!("/hooks/{}/code", escape(key)));
    }
    for (index, request) in items(file, "requests") {
        if matches!(request.get("state").and_then(Value::as_str), Some("accepted" | "declined")) {
            continue;
        }
        for (place, draft) in items(request, "drafts") {
            renaming.expectation(draft, &format!("/requests/{index}/drafts/{place}"));
        }
        renaming.scenarios(request);
    }
    renaming.scenarios(file);
    for (index, expectation) in items(file, "expectations") {
        renaming.expectation(expectation, &format!("/expectations/{index}"));
    }
    renaming.not_renamed
}

/// The columns of a file's tables, and those of the tables each class and instance gives, by its list
/// and place, where it gives any.
fn tables_in(file: &Value, libraries: &Shapes) -> (Shapes, HashMap<(&'static str, usize), ClassShapes>) {
    let shapes = Shapes::of_file(file, libraries);
    let mut given = HashMap::new();
    for list in ["classes", "instances"] {
        for (index, owner) in file.get(list).and_then(Value::as_array).into_iter().flatten().enumerate() {
            let text = |key: &str| owner.get(key).and_then(Value::as_str).unwrap_or_default();
            let its = if list == "classes" { shapes.given(text("name"), text("name"), false) } else { shapes.given(text("name"), text("class"), true) };
            if its != ClassShapes::default() {
                given.insert((list, index), its);
            }
        }
    }
    (shapes, given)
}

/// Renames the enum `from` of a model file's own to `to` in the file's JSON (ADR 0044): in `enums`,
/// at its place there, and as the type of every attribute, column and list of it. Whether there is such an enum,
/// whether `to` is free and whether it can be a name ([`crate::types::enum_name_problem`]) is the
/// caller's to look after.
pub fn rename_enum_in_file(file: &mut Value, from: &str, to: &str) {
    let enums = enum_names(file);
    if let Some(enums) = file.get_mut("enums").and_then(Value::as_object_mut) {
        *enums = std::mem::take(enums).into_iter().map(|(name, words)| (if name == from { to.to_owned() } else { name }, words)).collect();
    }
    let new = |name: &str| names_enum(name, from, &enums).then(|| to.to_owned());
    for list in ["classes", "instances"] {
        for (_, owner) in items(file, list) {
            for (_, declared) in own_attributes(owner) {
                rename_type_in_json(declared.get_mut("type"), &new, true);
                rename_enum_in_columns(declared, &new);
            }
            if let Some(attributes) = owner.get_mut("attributes") {
                rename_type_in_json(attributes.get_mut("value_type"), &new, true);
                rename_enum_in_columns(attributes, &new);
            }
        }
    }
}

/// Renames the word `from` of the enum `name`, a model file's own, to `to` in the file's JSON
/// (ADR 0044): in `enums`, as the value of every attribute and table's cell of the enum, and in every
/// line comparing one with it or looking a row up by it. An answered request's drafts stay as they were, and a line crabsim can't
/// read is given back when it holds the word, as by [`rename_in_file`]. Whether `to` is free and
/// can stand in a line ([`crate::types::enum_word_problem`]) is the caller's to look after: a line
/// given a word that can't no longer reads.
pub fn rename_enum_word_in_file(file: &mut Value, name: &str, from: &str, to: &str) -> Vec<NotRenamed> {
    let pairs = [(from.to_string(), to.to_string())];
    let (shapes, given) = tables_in(file, &Shapes::default());
    let mut renaming = FileRenaming { pairs: &pairs, class: false, instances: HashSet::new(), objects: HashSet::new(), shapes: Shapes::default(), folder: None, code: None, declared: HashMap::new(), not_renamed: Vec::new() };
    let what = What::Word(name);
    renaming.values(file.get_mut("enums").and_then(|enums| enums.get_mut(name)));
    let enums = enum_names(file);
    // The attributes of the enum: an attribute has one type in the whole model.
    let mut its: HashSet<String> = HashSet::new();
    for (_, class) in items(file, "classes") {
        for (attribute, declared) in own_attributes(class) {
            if declared.get("type").and_then(Value::as_str).is_some_and(|kind| names_enum(kind, name, &enums)) {
                its.insert(attribute.clone());
                renaming.value(declared.get_mut("default"));
            }
        }
    }
    for list in ["classes", "instances"] {
        for (index, owner) in items(file, list) {
            let Some(attributes) = owner.get_mut("attributes") else { continue };
            for attribute in &its {
                renaming.value(attributes.get_mut(attribute));
            }
            renaming.rows(attributes, given.get(&(list, index)), what);
            for (_, value) in attributes.get_mut("mu_values").and_then(Value::as_object_mut).into_iter().flatten().filter(|(attribute, _)| its.contains(*attribute)) {
                renaming.value(Some(value));
            }
            for (_, entry) in items(attributes, "unload") {
                if let Some(condition) = entry.get_mut("where").filter(|condition| condition.get("attribute").and_then(Value::as_str).is_some_and(|attribute| its.contains(attribute))) {
                    renaming.value(condition.get_mut("equals"));
                }
            }
            let pointer = format!("/{list}/{index}/attributes");
            for (index, line) in attributes.get_mut("process_time").into_iter().flat_map(|time| items(time, "rules")) {
                renaming.line(line, || format!("{pointer}/process_time/rules/{index}"), |text, from, to| {
                    let mut line = TimeLine::parse(text).map_err(drop)?;
                    let changed = line.rename_in_cells(from, to, what, &shapes);
                    Ok((rename_word(&mut line.when, &its, from, to) || changed).then(|| line.text()))
                });
            }
            renaming.time_table(attributes, &pointer, what, &shapes);
            if let Some(distribution) = attributes.get_mut("distribution") {
                each_strategy(distribution, &format!("{pointer}/distribution"), &mut |strategy, pointer| {
                    for (index, line) in items(strategy, "rules") {
                        renaming.line(line, || format!("{pointer}/rules/{index}"), |text, from, to| {
                            let mut line = Line::parse(text).map_err(drop)?;
                            let changed = rename_in_cells(&mut line.when, from, to, what, &shapes);
                            Ok((rename_word(&mut line.when, &its, from, to) || changed).then(|| line.text()))
                        });
                    }
                });
            }
        }
    }
    let mut in_line = |owner: &mut Value, pointer: String| {
        let Some(text) = owner.get_mut("text") else { return };
        renaming.line(text, || format!("{pointer}/text"), |text, from, to| {
            if let Some(rule) = crate::LayoutRule::parse(text) {
                return rule.map(|_| None).map_err(drop);
            }
            let mut check = crate::expect::Check::parse(text).map_err(drop)?;
            Ok(rename_target(&mut check, &its, from, to).then(|| check.text()))
        });
    };
    for (index, request) in items(file, "requests") {
        if matches!(request.get("state").and_then(Value::as_str), Some("accepted" | "declined")) {
            continue;
        }
        items(request, "drafts").for_each(|(place, draft)| in_line(draft, format!("/requests/{index}/drafts/{place}")));
        rename_word_in_scenarios(request, &its, from, to);
    }
    rename_word_in_scenarios(file, &its, from, to);
    items(file, "expectations").for_each(|(index, expectation)| in_line(expectation, format!("/expectations/{index}")));
    renaming.not_renamed
}

/// Renames the word `from` where an expectation compares one of the attributes `its`, an entering
/// MU's or an object's own, with it.
fn rename_target(check: &mut crate::expect::Check, its: &HashSet<String>, from: &str, to: &str) -> bool {
    use crabsim::figures::Figure;
    let of_it = matches!(check.figure, Figure::MuAttribute | Figure::OwnAttribute) && check.read.as_ref().is_some_and(|attribute| its.contains(attribute));
    match &mut check.target {
        crate::expect::Target::Typed(word) if of_it && word == from => {
            *word = to.to_owned();
            true
        }
        _ => false,
    }
}

/// Renames the word `from` where a scenario of `owner`, a file or a request, gives it to one of the
/// attributes `its`.
fn rename_word_in_scenarios(owner: &mut Value, its: &HashSet<String>, from: &str, to: &str) {
    for (_, row) in items(owner, "scenarios").flat_map(|(_, scenario)| items(scenario, "changes")) {
        if row.get("attribute").and_then(Value::as_str).is_some_and(|attribute| its.contains(attribute))
            && let Some(value) = row.get_mut("value").filter(|value| **value == *from)
        {
            *value = to.into();
        }
    }
}

/// Whether a file's `type` of an attribute is an object, `Object` or `Object<class>`.
fn holds_objects(kind: &str) -> bool {
    matches!(Type::read(kind, &|_: &str| None), Some(Type::Object(_)))
}

/// Renames the word `from` where a condition compares one of the attributes `its` with it.
fn rename_word(when: &mut [Vec<Cond>], its: &HashSet<String>, from: &str, to: &str) -> bool {
    let mut changed = false;
    for condition in when.iter_mut().flatten() {
        if let Cond::Attribute { name, value, .. } | Cond::Own { name, value, .. } = condition
            && value == from
            && its.contains(name)
        {
            *value = to.to_owned();
            changed = true;
        }
    }
    changed
}

/// The attributes a class of a file declares, each by its name, also under what files before ADR
/// 0044 call an MU class's.
fn own_attributes(class: &mut Value) -> impl Iterator<Item = (&String, &mut Value)> {
    let attributes = class.get_mut("attributes").and_then(Value::as_object_mut);
    attributes.into_iter().flatten().filter(|(key, _)| [OWN, OLDER_NAME].contains(&key.as_str())).filter_map(|(_, declared)| declared.as_object_mut()).flatten()
}

/// The key of the attributes a class declares.
const OWN: &str = "own_attributes";

/// What is of the enum `name` in a file's JSON, each by its class or instance and the name of its
/// attribute: one of the user's own, a table's `columns` or a list's `value_type`.
pub fn enum_attributes_in_file(file: &mut Value, name: &str) -> Vec<(String, String)> {
    let enums = enum_names(file);
    let of_it = |kind: Option<&Value>| {
        let mut found = false;
        if let Some(mut kind) = kind.and_then(Value::as_str).and_then(|kind| Type::read(kind, &|name| Some(name.to_string()))) {
            crate::types::in_type(&mut kind, &mut |kind| found |= matches!(kind, Type::Enum(kind) if names_enum(kind, name, &enums)));
        }
        found
    };
    fn in_columns(owner: &Value, of_it: &dyn Fn(Option<&Value>) -> bool) -> bool {
        owner.get("columns").and_then(Value::as_array).into_iter().flatten().any(|column| of_it(column.get("type")) || in_columns(column, of_it))
    }
    let mut found = Vec::new();
    for list in ["classes", "instances"] {
        for (_, item) in items(file, list) {
            let owner = item.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
            found.extend(own_attributes(item).filter(|(_, declared)| of_it(declared.get("type")) || in_columns(declared, &of_it)).map(|(attribute, _)| (owner.clone(), attribute.clone())));
            let Some(attributes) = item.get("attributes") else { continue };
            if in_columns(attributes, &of_it) {
                found.push((owner.clone(), "columns".into()));
            }
            if of_it(attributes.get("value_type")) {
                found.push((owner, "value_type".into()));
            }
        }
    }
    found
}

/// The names of a file's own enums, in its order.
fn enum_names(file: &Value) -> Vec<String> {
    file.get("enums").and_then(Value::as_object).into_iter().flat_map(|enums| enums.keys().cloned()).collect()
}

/// Whether an attribute's `type` names the enum `name` of `enums`, as reading takes it: the one
/// of exactly that name, or else the first of it in other capitals.
fn names_enum(kind: &str, name: &str, enums: &[String]) -> bool {
    let kind = kind.trim();
    enums.iter().find(|known| *known == kind).or_else(|| enums.iter().find(|known| known.eq_ignore_ascii_case(kind))).is_some_and(|known| known == name)
}

/// Renames a scenario, and wherever a line or a waiting request names it.
fn rename_scenario_in_file(file: &mut Value, from: &str, to: &str) {
    let value = |value: Option<&mut Value>| {
        if let Some(value) = value.filter(|value| **value == from) {
            *value = to.into();
        }
    };
    let named_in = |line: &mut Value| items(line, "scenarios").for_each(|(_, name)| value(Some(name)));
    if let Some(name) = items(file, "scenarios").filter_map(|(_, scenario)| scenario.get_mut("name")).find(|name| **name == from) {
        *name = to.into();
    }
    items(file, "expectations").for_each(|(_, line)| named_in(line));
    for (_, request) in items(file, "requests") {
        if matches!(request.get("state").and_then(Value::as_str), Some("accepted" | "declined")) {
            continue;
        }
        items(request, "drafts").for_each(|(_, line)| named_in(line));
        for (_, scenario) in items(request, "scenarios") {
            // Its new version keeps the name, unless it was to have another.
            if scenario.get("replaces").is_some_and(|out| *out == from) {
                value(scenario.get_mut("name"));
            }
            value(scenario.get_mut("replaces"));
            value(scenario.get_mut("removes"));
        }
    }
}

/// Every distribution in `strategy`, with a pointer to it: itself, then the one it falls back on
/// and the one deciding between a destination's ways, each with those in it.
fn each_strategy(strategy: &mut Value, pointer: &str, visit: &mut impl FnMut(&mut Value, &str)) {
    visit(strategy, pointer);
    if let Some(default) = strategy.get_mut("default") {
        each_strategy(default, &format!("{pointer}/default"), visit);
    }
    if let Some(then) = strategy.get_mut("by_destination").and_then(|by| by.get_mut("then")) {
        each_strategy(then, &format!("{pointer}/by_destination/then"), visit);
    }
}

/// The items of the list `key` in `owner`, by place, none if it isn't one.
fn items<'v>(owner: &'v mut Value, key: &str) -> impl Iterator<Item = (usize, &'v mut Value)> {
    owner.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten().enumerate()
}

/// Renames the folder in every class's path and every folder kept, giving each class's old path
/// and new one, in an order in which none is renamed twice.
fn rename_folder(file: &mut Value, from: &str, to: &str) -> Vec<(String, String)> {
    let moved = |path: &str| path.strip_prefix(from)?.strip_prefix(PATH_SEPARATOR).map(|rest| format!("{to}{PATH_SEPARATOR}{rest}"));
    let mut pairs = Vec::new();
    for (_, class) in items(file, "classes") {
        if let Some(name) = class.get_mut("name")
            && let Some((old, new)) = name.as_str().and_then(|path| Some((path.to_owned(), moved(path)?)))
        {
            *name = new.clone().into();
            pairs.push((old, new));
        }
    }
    for (_, folder) in items(file, "folders") {
        if let Some(new) = folder.as_str().and_then(|path| if path == from { Some(to.to_owned()) } else { moved(path) }) {
            *folder = new.into();
        }
    }
    // A folder moved into itself or out again gives one class the path another had: that other
    // one goes first.
    pairs.sort_by_key(|(old, _)| old.len());
    if to.len() > from.len() {
        pairs.reverse();
    }
    pairs
}

/// Whether `text` seems to name `name`: it holds it, whatever spaces it is written with, with no
/// letter or digit right before or after.
fn seems_to_name(text: &str, name: &str) -> bool {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    !name.is_empty()
        && text.match_indices(&name).any(|(at, _)| {
            // A folder's name with its `/` goes on into the class's own.
            edge(text[..at].chars().next_back()) && (name.ends_with(PATH_SEPARATOR) || edge(text[at + name.len()..].chars().next()))
        })
}

/// A rename on its way through a file.
struct FileRenaming<'r> {
    /// Each old name and its new one.
    pairs: &'r [(String, String)],
    /// Classes, rather than an instance.
    class: bool,
    /// The names of the file's instances.
    instances: HashSet<String>,
    /// For an instance, the attributes of the user's own that hold objects.
    objects: HashSet<String>,
    /// The columns of the file's tables, by their names before the rename.
    shapes: Shapes,
    /// The folder renamed, if one is.
    folder: Option<&'r str>,
    /// Where the code modules are, if known.
    code: Option<&'r CodeFiles>,
    /// The functions of each module looked into so far, `None` for one that can't be read.
    declared: HashMap<String, Option<Vec<Signature>>>,
    not_renamed: Vec<NotRenamed>,
}

impl FileRenaming<'_> {
    /// Renames a value that is a name as a whole.
    fn value(&self, value: Option<&mut Value>) {
        if let Some(value) = value
            && let Some(to) = value.as_str().and_then(|name| self.new_name(name))
        {
            *value = to.into();
        }
    }

    /// Whether what a place MUs go to calls `name` can be what is renamed: an instance comes before
    /// a class of its name.
    fn is_place(&self, name: &str) -> bool {
        !(self.class && self.instances.contains(name))
    }

    /// Renames a place MUs go to, an instance or a class.
    fn place(&self, value: Option<&mut Value>) {
        self.value(value.filter(|value| value.as_str().is_some_and(|name| self.is_place(name))));
    }

    fn values(&self, list: Option<&mut Value>) {
        for value in list.and_then(Value::as_array_mut).into_iter().flatten() {
            self.value(Some(value));
        }
    }

    /// Renames in a line, which `renamed` reads and renames one name in: the line's new text, if
    /// it named it, or `Err` for a line that can't be read.
    fn line(&mut self, value: &mut Value, pointer: impl FnOnce() -> String, renamed: impl Fn(&str, &str, &str) -> Result<Option<String>, ()>) {
        let Some(mut text) = value.as_str().map(str::to_owned) else { return };
        let mut changed = false;
        for (from, to) in self.pairs {
            match renamed(&text, from, to) {
                Ok(None) => {}
                Ok(Some(new)) => {
                    text = new;
                    changed = true;
                }
                Err(()) => {
                    let named = match self.folder {
                        Some(folder) => seems_to_name(&text, &format!("{folder}{PATH_SEPARATOR}")),
                        None => seems_to_name(&text, from),
                    };
                    if named {
                        self.not_renamed.push(NotRenamed { pointer: pointer(), text });
                    }
                    return;
                }
            }
        }
        if changed {
            *value = text.into();
        }
    }

    /// Renames an instance in the values a call of code gives its function's parameters, where the
    /// parameter is an `Object`. The name given to one crabsim can't tell the type of is given back.
    fn call(&mut self, call: Option<&mut Value>, pointer: &str) {
        if self.class {
            return;
        }
        let Some(call) = call else { return };
        let function = call.get("function").and_then(Value::as_str).unwrap_or_default().to_owned();
        for (parameter, value) in call.get_mut("with").and_then(Value::as_object_mut).into_iter().flatten() {
            let Some(text) = value.as_str().filter(|name| self.new_name(name).is_some()).map(str::to_owned) else { continue };
            match self.holds_object(&function, parameter) {
                Some(true) => self.value(Some(value)),
                Some(false) => {}
                None => self.not_renamed.push(NotRenamed { pointer: format!("{pointer}/with/{}", escape(parameter)), text }),
            }
        }
    }

    /// Whether the parameter of `function`, `<module>.<function>`, takes an object: `None` where its
    /// module can't be read or declares no such parameter.
    fn holds_object(&mut self, function: &str, parameter: &str) -> Option<bool> {
        let (module, function) = function.split_once('.')?;
        let code = self.code?;
        let declared = self.declared.entry(module.to_owned()).or_insert_with(|| code.declared_by(module)).as_ref()?;
        let parameters = &declared.iter().find(|signature| signature.name == function)?.parameters;
        parameters.iter().find(|declared| declared.name == parameter).map(|declared| matches!(declared.ty, Type::Object(_)))
    }

    /// Renames in the rows of the scenarios `owner`, a file or a request, holds.
    fn scenarios(&self, owner: &mut Value) {
        let key = if self.class { "classes" } else { "objects" };
        for row in items(owner, "scenarios").flat_map(|(_, scenario)| items(scenario, "changes")).map(|(_, row)| row) {
            self.values(row.get_mut(key));
            self.values(row.get_mut("except").and_then(|except| except.get_mut(key)));
            // Only instances are order lists, while a detour may name a class.
            match row.get("attribute").and_then(Value::as_str) {
                Some("detour") => self.place(row.get_mut("value")),
                Some("orders") if !self.class => self.value(row.get_mut("value")),
                Some("mu_class") if self.class => self.value(row.get_mut("value")),
                // One of the user's own holding objects.
                Some(own) if self.objects.contains(own) => self.value(row.get_mut("value")),
                _ => {}
            }
        }
    }

    fn work_plan(&self, plan: Option<&mut Value>) {
        for step in plan.and_then(Value::as_array_mut).into_iter().flatten() {
            self.place(step.get_mut("at"));
        }
    }

    fn attributes(&mut self, attributes: &mut Value, pointer: &str) {
        self.place(attributes.get_mut("detour"));
        self.work_plan(attributes.get_mut("work_plan"));
        self.work_plan(attributes.get_mut("mu_values").and_then(|values| values.get_mut("work_plan")));
        for side in attributes.get_mut("exits").and_then(Value::as_object_mut).into_iter().flat_map(|exits| exits.values_mut()) {
            for name in side.as_array_mut().into_iter().flatten() {
                self.place(Some(name));
            }
        }
        self.own_attributes(attributes);
        if !self.class {
            self.value(attributes.get_mut("orders"));
            for key in ["on_entry", "on_exit", "process_time"] {
                self.call(attributes.get_mut(key).and_then(|hook| hook.get_mut("code")), &format!("{pointer}/{key}/code"));
            }
            for (attribute, row) in attributes.get_mut("on_change").and_then(Value::as_object_mut).into_iter().flatten() {
                self.call(Some(row), &format!("{pointer}/on_change/{}", escape(attribute)));
            }
        }
        if self.class {
            self.value(attributes.get_mut("mu_class"));
            self.value(attributes.get_mut("main").and_then(|main| main.get_mut("class")));
            for key in ["parts", "unload"] {
                for (_, entry) in items(attributes, key) {
                    self.value(entry.get_mut("class"));
                }
            }
        }
        if let Some(distribution) = attributes.get_mut("distribution") {
            each_strategy(distribution, &format!("{pointer}/distribution"), &mut |strategy, pointer| self.distribution(strategy, pointer));
        }
        let shapes = std::mem::take(&mut self.shapes);
        self.time_table(attributes, pointer, self.what(), &shapes);
        let (class, objects, instances) = (self.class, std::mem::take(&mut self.objects), std::mem::take(&mut self.instances));
        let places = |name: &str| !(class && instances.contains(name));
        for (index, line) in attributes.get_mut("process_time").into_iter().flat_map(|time| items(time, "rules")) {
            self.line(line, || format!("{pointer}/process_time/rules/{index}"), |text, from, to| {
                let line = TimeLine::parse(text).map_err(drop)?;
                let renamed = line.renamed_with(from, to, class, places(from), &shapes);
                let mut line = renamed.clone().unwrap_or(line);
                Ok((rename_word(&mut line.when, &objects, from, to) || renamed.is_some()).then(|| line.text()))
            });
        }
        (self.objects, self.shapes, self.instances) = (objects, shapes, instances);
    }

    fn what(&self) -> What<'static> {
        if self.class { What::Class } else { What::Object }
    }

    /// Renames in the tables that attributes give: their columns' headings and types, a list's type and
    /// the cells naming it, `its` the columns those have.
    fn tables(&self, attributes: &mut Value, its: Option<&ClassShapes>) {
        let what = self.what();
        self.rows(attributes, its, what);
        let new = |name: &str| self.new_name(name);
        rename_columns_in_json(attributes, what, &new);
        for (_, declared) in attributes.get_mut(OWN).and_then(Value::as_object_mut).into_iter().flatten() {
            rename_columns_in_json(declared, what, &new);
        }
        if self.class {
            rename_type_in_json(attributes.get_mut("value_type"), &new, false);
        }
    }

    /// Renames in the rows that attributes give, their own or a value of the user's own.
    fn rows(&self, attributes: &mut Value, its: Option<&ClassShapes>, what: What<'_>) {
        let Some(its) = its else { return };
        let new = |name: &str| self.new_name(name);
        if let Some(columns) = &its.columns {
            rename_rows_in_json(attributes.get_mut("rows"), columns, what, &new);
        }
        for (name, columns) in &its.own {
            rename_rows_in_json(attributes.get_mut(name), columns, what, &new);
            rename_rows_in_json(attributes.get_mut(OWN).and_then(|own| own.get_mut(name)).and_then(|declared| declared.get_mut("default")), columns, what, &new);
        }
    }

    /// Renames in the table's cell a process time is read from.
    fn time_table(&mut self, attributes: &mut Value, pointer: &str, what: What<'_>, shapes: &Shapes) {
        let Some(cell) = attributes.get_mut("process_time").and_then(|time| time.get_mut("table")) else { return };
        self.line(cell, || format!("{pointer}/process_time/table"), |text, from, to| {
            let mut lookup = Lookup::parse(text).and_then(Result::ok).ok_or(())?;
            Ok(lookup.rename(from, to, what, shapes).then(|| lookup.text()))
        });
    }

    fn new_name(&self, name: &str) -> Option<String> {
        self.pairs.iter().find(|(from, _)| from == name).map(|(_, to)| to.clone())
    }

    /// Renames in the attributes of the user's own (ADR 0044): a class as the type of one declared,
    /// an instance as the value of one holding an object, wherever it is given.
    fn own_attributes(&self, attributes: &mut Value) {
        let Some(attributes) = attributes.as_object_mut() else { return };
        for key in [OWN, OLDER_NAME] {
            for (name, declared) in attributes.get_mut(key).and_then(Value::as_object_mut).into_iter().flatten() {
                if self.objects.contains(name) {
                    self.value(declared.get_mut("default"));
                }
                if self.class {
                    rename_type_in_json(declared.get_mut("type"), &|name| self.new_name(name), false);
                }
            }
        }
        for name in &self.objects {
            self.value(attributes.get_mut(name));
            self.value(attributes.get_mut("mu_values").and_then(|values| values.get_mut(name)));
        }
        for entry in attributes.get_mut("unload").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(condition) = entry.get_mut("where").filter(|condition| condition.get("attribute").and_then(Value::as_str).is_some_and(|name| self.objects.contains(name))) {
                self.value(condition.get_mut("equals"));
            }
        }
    }

    /// Renames in one distribution, not in those within it.
    fn distribution(&mut self, strategy: &mut Value, pointer: &str) {
        let (class, objects, shapes, instances) = (self.class, std::mem::take(&mut self.objects), std::mem::take(&mut self.shapes), std::mem::take(&mut self.instances));
        let places = |name: &str| !(class && instances.contains(name));
        for (index, line) in items(strategy, "rules") {
            self.line(line, || format!("{pointer}/rules/{index}"), |text, from, to| {
                let line = Line::parse(text).map_err(drop)?;
                let renamed = line.renamed_with(from, to, class, places(from), &shapes);
                let mut line = renamed.clone().unwrap_or(line);
                Ok((rename_word(&mut line.when, &objects, from, to) || renamed.is_some()).then(|| line.text()))
            });
        }
        (self.objects, self.shapes, self.instances) = (objects, shapes, instances);
        self.call(strategy.get_mut("code"), &format!("{pointer}/code"));
        if !class {
            self.values(strategy.get_mut("weighted").and_then(|weighted| weighted.get_mut("drains")));
        }
    }

    /// Renames in the line an expectation or a draft holds.
    fn expectation(&mut self, owner: &mut Value, pointer: &str) {
        let Some(text) = owner.get_mut("text") else { return };
        let class = self.class;
        let (instances, objects) = (std::mem::take(&mut self.instances), std::mem::take(&mut self.objects));
        self.line(text, || format!("{pointer}/text"), |text, from, to| {
            if let Some(rule) = crate::LayoutRule::parse(text) {
                return Ok(rule.map_err(drop)?.renamed(from, to).filter(|_| class).map(|rule| rule.text()));
            }
            let check = crate::expect::Check::parse(text).map_err(drop)?;
            let renamed = renamed_check(&check, from, to, class, !instances.contains(from));
            let mut check = renamed.clone().unwrap_or(check);
            Ok((rename_target(&mut check, &objects, from, to) || renamed.is_some()).then(|| check.text()))
        });
        (self.instances, self.objects) = (instances, objects);
    }
}

/// An expectation's check naming `to` where it named `from`, an instance, or with `class` a class,
/// which with `no_instance` a line can also be about as an MU class and name as a step. `None` if it
/// didn't name it.
fn renamed_check(check: &crate::expect::Check, from: &str, to: &str, class: bool, no_instance: bool) -> Option<crate::expect::Check> {
    let renamed = check.renamed_with(from, to, class, !class || no_instance);
    if !(class && no_instance) {
        return renamed;
    }
    renamed.as_ref().unwrap_or(check).renamed_mu_class(from, to).or(renamed)
}
