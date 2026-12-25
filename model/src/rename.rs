//! Renaming a class in a model held in memory (ADR 0040, spec issue 339, PR M3): every place
//! that names it, as the catalogue's `rename_class` does in a file. Linking a library prefixes its
//! classes' paths with its name, and upgrading applies the moves its versions recorded, so both
//! rename classes this way. [`rename_in_file`] does it in a file's JSON, whatever its problems
//! (ADR 0041).

use crate::carrying::OLDER_NAME;
use crate::rules::{Cond, Line, TimeLine};
use crate::{Attributes, Choose, DistributionStrategy, Model, RequestState, Type, UnloadChoose, WorkStep, PATH_SEPARATOR};
use serde_json::Value;
use std::collections::HashSet;

/// Renames `from` to `to` where `name` is it.
fn rename(name: &mut String, from: &str, to: &str) {
    if name == from {
        *name = to.to_string();
    }
}

fn rename_steps(plan: &mut Option<Vec<WorkStep>>, from: &str, to: &str) {
    for step in plan.iter_mut().flatten() {
        rename(&mut step.at, from, to);
    }
}

fn rename_distribution(strategy: &mut DistributionStrategy, from: &str, to: &str) {
    match strategy {
        DistributionStrategy::Rules(rules) => {
            for text in &mut rules.lines {
                if let Some(renamed) = Line::parse(text).ok().and_then(|line| line.renamed(from, to, true)) {
                    *text = renamed.text();
                }
            }
            rename_distribution(&mut rules.default, from, to);
        }
        DistributionStrategy::Code(code) => rename_distribution(&mut code.default, from, to),
        _ => {}
    }
}

impl Attributes {
    /// Renames the class or MU class `from` to `to` everywhere these attributes name it: the
    /// MU class a Source makes, work plans, a detour, cross conveyors' exits, an Assembly
    /// station's main MU and parts, a Disassembly station's unloading, the type of an attribute of
    /// the user's own that is an object of it, and the lines of rules and process times by MU. A line that doesn't read is left for the model's check.
    pub fn rename_class(&mut self, from: &str, to: &str) {
        if let Some(class) = &mut self.mu_class {
            rename(class, from, to);
        }
        for attribute in self.own_attributes.iter_mut().flatten() {
            if let Type::Object(Some(class)) = &mut attribute.kind {
                rename(class, from, to);
            }
        }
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
            rename_distribution(strategy, from, to);
        }
        for text in self.process_time_rules.iter_mut().flatten() {
            if let Some(renamed) = TimeLine::parse(text).ok().and_then(|line| line.renamed(from, to, true)) {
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
        // A line naming a class with no `every` or `mean` is about an MU class (ADR 0036), unless
        // an instance has the name, which the line is then about.
        let mu_class = !self.instances.iter().any(|instance| instance.name == from);
        for class in &mut self.classes {
            rename(&mut class.name, from, to);
            rename(&mut class.parent, from, to);
            class.attributes.rename_class(from, to);
        }
        for instance in &mut self.instances {
            rename(&mut instance.class, from, to);
            instance.attributes.rename_class(from, to);
        }
        let rename_line = |text: &mut String| {
            if let Some(rule) = crate::LayoutRule::parse(text) {
                if let Some(renamed) = rule.ok().and_then(|rule| rule.renamed(from, to)) {
                    *text = renamed.text();
                }
                return;
            }
            let Ok(check) = crate::expect::Check::parse(text) else { return };
            if let Some(renamed) = renamed_check(&check, from, to, true, mu_class) {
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
            scenario.rename_object(from, to, true);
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
    /// Renames the code module `from` to `to` in every call the classes and instances make.
    pub(crate) fn rename_module(&mut self, from: &str, to: &str) {
        if from == to {
            return;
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

/// A line a rename couldn't be carried into, because crabsim can't read it, though it seems to
/// name the thing renamed.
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
    rename_in(file, what, from, to, &[])
}

/// Renames the instance `from` as [`rename_in_file`] does, in a file whose libraries' classes
/// declare the attributes `held` holding objects ([`Model::library_object_attributes`]), which the
/// file itself doesn't say.
pub fn rename_instance_in_file(file: &mut Value, from: &str, to: &str, held: &[String]) -> Vec<NotRenamed> {
    rename_in(file, Renamed::Instance, from, to, held)
}

fn rename_in(file: &mut Value, what: Renamed, from: &str, to: &str, held: &[String]) -> Vec<NotRenamed> {
    if from == to {
        return Vec::new();
    }
    if what == Renamed::Scenario {
        rename_scenario_in_file(file, from, to);
        return Vec::new();
    }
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
    // A line naming a class with no `every` or `mean` is about an MU class (ADR 0036), unless an
    // instance has the name, which the line is then about.
    let instances: HashSet<String> = items(file, "instances").filter_map(|(_, instance)| Some(instance.get("name")?.as_str()?.to_owned())).collect();
    // The attributes of the user's own holding objects (ADR 0044), whose values name instances.
    let mut objects: HashSet<String> = held.iter().cloned().collect();
    for (_, owner) in items(file, "classes").filter(|_| !class) {
        objects.extend(own_attributes(owner).filter(|(_, declared)| declared.get("type").and_then(Value::as_str).is_some_and(|kind| object_of(kind).is_some())).map(|(name, _)| name.clone()));
    }
    let mut renaming = FileRenaming { pairs: &pairs, class, instances, objects, folder: (what == Renamed::Folder).then_some(from), not_renamed: Vec::new() };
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
            }
        }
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

/// Renames the enum `from` of a model file's own to `to` in the file's JSON (ADR 0044): in `enums`,
/// at its place there, and as the type of every attribute of it. Whether there is such an enum,
/// whether `to` is free and whether it can be a name ([`crate::types::enum_name_problem`]) is the
/// caller's to look after.
pub fn rename_enum_in_file(file: &mut Value, from: &str, to: &str) {
    let enums = enum_names(file);
    if let Some(enums) = file.get_mut("enums").and_then(Value::as_object_mut) {
        *enums = std::mem::take(enums).into_iter().map(|(name, words)| (if name == from { to.to_owned() } else { name }, words)).collect();
    }
    for (_, class) in items(file, "classes") {
        for (_, declared) in own_attributes(class) {
            if let Some(kind) = declared.get_mut("type").filter(|kind| names_enum(kind, from, &enums)) {
                *kind = to.into();
            }
        }
    }
}

/// Renames the word `from` of the enum `name`, a model file's own, to `to` in the file's JSON
/// (ADR 0044): in `enums`, as the value of every attribute of the enum, and in every line
/// comparing one with it. An answered request's drafts stay as they were, and a line crabsim can't
/// read is given back when it holds the word, as by [`rename_in_file`]. Whether `to` is free and
/// can stand in a line ([`crate::types::enum_word_problem`]) is the caller's to look after: a line
/// given a word that can't no longer reads.
pub fn rename_enum_word_in_file(file: &mut Value, name: &str, from: &str, to: &str) -> Vec<NotRenamed> {
    let pairs = [(from.to_string(), to.to_string())];
    let mut renaming = FileRenaming { pairs: &pairs, class: false, instances: HashSet::new(), objects: HashSet::new(), folder: None, not_renamed: Vec::new() };
    renaming.values(file.get_mut("enums").and_then(|enums| enums.get_mut(name)));
    let enums = enum_names(file);
    // The attributes of the enum: an attribute has one type in the whole model.
    let mut its: HashSet<String> = HashSet::new();
    for (_, class) in items(file, "classes") {
        for (attribute, declared) in own_attributes(class) {
            if declared.get("type").is_some_and(|kind| names_enum(kind, name, &enums)) {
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
                    Ok(rename_word(&mut line.when, &its, from, to).then(|| line.text()))
                });
            }
            if let Some(distribution) = attributes.get_mut("distribution") {
                each_strategy(distribution, &format!("{pointer}/distribution"), &mut |strategy, pointer| {
                    for (index, line) in items(strategy, "rules") {
                        renaming.line(line, || format!("{pointer}/rules/{index}"), |text, from, to| {
                            let mut line = Line::parse(text).map_err(drop)?;
                            Ok(rename_word(&mut line.when, &its, from, to).then(|| line.text()))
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
    }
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

/// The class a file's `type` of an attribute, `Object` or `Object<class>`, asks for, if it is one.
fn object_of(kind: &str) -> Option<Option<String>> {
    match Type::read(kind, &|_: &str| None) {
        Some(Type::Object(class)) => Some(class),
        _ => None,
    }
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

/// The attributes of the enum `name` in a file's JSON, each by its class and its name.
pub fn enum_attributes_in_file(file: &mut Value, name: &str) -> Vec<(String, String)> {
    let enums = enum_names(file);
    let mut found = Vec::new();
    for (_, class) in items(file, "classes") {
        let owner = class.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
        found.extend(own_attributes(class).filter(|(_, declared)| declared.get("type").is_some_and(|kind| names_enum(kind, name, &enums))).map(|(attribute, _)| (owner.clone(), attribute.clone())));
    }
    found
}

/// The names of a file's own enums, in its order.
fn enum_names(file: &Value) -> Vec<String> {
    file.get("enums").and_then(Value::as_object).into_iter().flat_map(|enums| enums.keys().cloned()).collect()
}

/// Whether an attribute's `type` names the enum `name` of `enums`, as reading takes it: the one
/// of exactly that name, or else the first of it in other capitals.
fn names_enum(kind: &Value, name: &str, enums: &[String]) -> bool {
    let Some(kind) = kind.as_str().map(str::trim) else { return false };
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
    /// The folder renamed, if one is.
    folder: Option<&'r str>,
    not_renamed: Vec<NotRenamed>,
}

impl FileRenaming<'_> {
    /// Renames a value that is a name as a whole.
    fn value(&self, value: Option<&mut Value>) {
        if let Some(value) = value
            && let Some((_, to)) = value.as_str().and_then(|name| self.pairs.iter().find(|(from, _)| from == name))
        {
            *value = to.as_str().into();
        }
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

    /// Renames in the rows of the scenarios `owner`, a file or a request, holds.
    fn scenarios(&self, owner: &mut Value) {
        let key = if self.class { "classes" } else { "objects" };
        for row in items(owner, "scenarios").flat_map(|(_, scenario)| items(scenario, "changes")).map(|(_, row)| row) {
            self.values(row.get_mut(key));
            self.values(row.get_mut("except").and_then(|except| except.get_mut(key)));
        }
    }

    fn work_plan(&self, plan: Option<&mut Value>) {
        for step in plan.and_then(Value::as_array_mut).into_iter().flatten() {
            self.value(step.get_mut("at"));
        }
    }

    fn attributes(&mut self, attributes: &mut Value, pointer: &str) {
        // Where MUs go: an instance or a class.
        self.value(attributes.get_mut("detour"));
        self.work_plan(attributes.get_mut("work_plan"));
        self.work_plan(attributes.get_mut("mu_values").and_then(|values| values.get_mut("work_plan")));
        for side in attributes.get_mut("exits").and_then(Value::as_object_mut).into_iter().flat_map(|exits| exits.values_mut()) {
            self.values(Some(side));
        }
        self.own_attributes(attributes);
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
        let (class, objects) = (self.class, std::mem::take(&mut self.objects));
        for (index, line) in attributes.get_mut("process_time").into_iter().flat_map(|time| items(time, "rules")) {
            self.line(line, || format!("{pointer}/process_time/rules/{index}"), |text, from, to| {
                let line = TimeLine::parse(text).map_err(drop)?;
                let renamed = line.renamed(from, to, class);
                let mut line = renamed.clone().unwrap_or(line);
                Ok((rename_word(&mut line.when, &objects, from, to) || renamed.is_some()).then(|| line.text()))
            });
        }
        self.objects = objects;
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
                let of = declared.get("type").and_then(Value::as_str).and_then(object_of).flatten().filter(|_| self.class);
                if let Some((_, to)) = of.and_then(|class| self.pairs.iter().find(|(from, _)| *from == class)) {
                    declared["type"] = format!("Object<{to}>").into();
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
        let (class, objects) = (self.class, std::mem::take(&mut self.objects));
        for (index, line) in items(strategy, "rules") {
            self.line(line, || format!("{pointer}/rules/{index}"), |text, from, to| {
                let line = Line::parse(text).map_err(drop)?;
                let renamed = line.renamed(from, to, class);
                let mut line = renamed.clone().unwrap_or(line);
                Ok((rename_word(&mut line.when, &objects, from, to) || renamed.is_some()).then(|| line.text()))
            });
        }
        self.objects = objects;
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
            let renamed = renamed_check(&check, from, to, class, class && !instances.contains(from));
            let mut check = renamed.clone().unwrap_or(check);
            Ok((rename_target(&mut check, &objects, from, to) || renamed.is_some()).then(|| check.text()))
        });
        (self.instances, self.objects) = (instances, objects);
    }
}

/// An expectation's check naming `to` where it named `from`, an instance, with `class` a class,
/// or with `mu_class` one a line can be about as an MU class. `None` if it didn't name it.
fn renamed_check(check: &crate::expect::Check, from: &str, to: &str, class: bool, mu_class: bool) -> Option<crate::expect::Check> {
    match (mu_class, check.renamed(from, to, class)) {
        (true, Some(renamed)) => Some(renamed.renamed_mu_class(from, to).unwrap_or(renamed)),
        (true, None) => check.renamed_mu_class(from, to),
        (false, renamed) => renamed,
    }
}
