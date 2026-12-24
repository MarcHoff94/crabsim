//! Carriers, joining and MU attributes in a model file (ADR 0036): the ids a run gives the
//! model's attributes and text values, and what can be wrong with an MU class's attributes and
//! capacity, a Source's values and limit, and an Assembly or Disassembly station's entries.
//!
//! Every attribute an MU class declares gets an id, its place among the names in alphabetical
//! order, and keeps one type in the whole model. Every value is a number in a run: a bool 0 or 1,
//! a time in milliseconds and a text its place among the model's texts, sorted.

use crate::{Attribute, Attributes, Choose, Model, MuAttribute, MuValue, Origin, PartsCount, Problem, Resolved, SourceMuValue, Type, UnloadChoose, BUILT_IN_MU_CLASS};
use crate::types::with_article;
use crabsim::AttributeId;
use std::collections::BTreeMap;

/// The names no attribute can have: rules read `mu.load` as what an MU carries, and expectations
/// read these after `entering_mu.`.
pub const RESERVED: [&str; 5] = ["load", "class", "step", "orientation", "lead_time_s"];

/// The model's MU attributes and text values as a run numbers them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AttributeTable {
    /// Every attribute an MU class declares, in alphabetical order: its id is its place here.
    pub names: Vec<String>,
    /// Each attribute's type, by id: its first declaration's where two disagree, which `check`
    /// reports.
    pub kinds: Vec<Type>,
    /// Every text value the model names, sorted: a text is its place here in a run.
    pub texts: Vec<String>,
}

impl AttributeTable {
    /// The id a run gives the attribute `name`, if an MU class declares it.
    pub fn id(&self, name: &str) -> Option<AttributeId> {
        self.names.binary_search_by(|known| known.as_str().cmp(name)).ok().map(|at| at as AttributeId)
    }

    /// The type of the attribute `name`, if an MU class declares it.
    pub fn kind(&self, name: &str) -> Option<&Type> {
        self.id(name).map(|id| &self.kinds[usize::from(id)])
    }

    /// A value as a run holds it: a text not among the model's is -1, equal to none.
    pub fn engine_value(&self, value: &MuValue) -> f64 {
        value.engine_value(&self.texts)
    }

    /// A value a run holds of the attribute `id`, in words by its type: `true`, `0:01:30`, `red`.
    pub fn word(&self, id: AttributeId, value: f64) -> String {
        let Some(kind) = self.kinds.get(usize::from(id)) else { return value.to_string() };
        match MuValue::from_engine(value, kind, &self.texts) {
            Some(MuValue::Time(time)) => crabsim::time::format_time_exact(time),
            Some(read) => read.written(),
            None => format!("text {value}"),
        }
    }
}

impl Model {
    /// The attributes MUs of an MU class have, its parents' and its own, in declaring order.
    /// Empty for a class that isn't an MU class or declares none.
    pub fn mu_attributes_of(&self, class: &str) -> Vec<MuAttribute> {
        self.resolve_class(class).filter(|resolved| resolved.built_in == BUILT_IN_MU_CLASS).and_then(|resolved| resolved.attributes.mu_attributes).unwrap_or_default()
    }

    /// Whether the model carries MUs: an MU class with a capacity, or an Assembly or Disassembly
    /// station. A run of it counts its MU classes (ADR 0036).
    pub fn carries_mus(&self) -> bool {
        self.joins_mus() || self.has_carriers(crate::BUILT_IN_MU_CLASS)
    }

    /// Whether the MU class `class`, or one derived from it, has a `capacity`: whether its MUs can
    /// carry, so it has an `empty_share`.
    pub fn has_carriers(&self, class: &str) -> bool {
        self.classes
            .iter()
            .filter(|own| self.is_mu_class(&own.name))
            .filter(|own| own.name == class || self.chain(&own.name).is_some_and(|(chain, built_in)| built_in == class || chain.iter().any(|link| link.name == class)))
            .any(|own| self.resolve_class(&own.name).is_some_and(|resolved| resolved.attributes.carrier.is_some_and(|carrier| carrier.places() > 0)))
    }

    /// Whether an Assembly or a Disassembly station joins MUs somewhere in the model.
    pub fn joins_mus(&self) -> bool {
        (0..self.instances.len()).any(|index| self.resolve(index).is_some_and(|resolved| crate::joins(resolved.built_in)))
    }

    /// The texts the attribute `name`, a String or an enum, can hold: an enum's words, or each declaring class's default, no text
    /// without one, and the Sources' values, sorted. Code sets numbers, never texts.
    pub fn texts_of(&self, name: &str) -> Vec<String> {
        let mut texts = Vec::new();
        for class in self.classes.iter().filter(|class| self.is_mu_class(&class.name)) {
            for attribute in class.attributes.mu_attributes.iter().flatten().filter(|attribute| attribute.name == name && matches!(attribute.kind, Type::String | Type::Enum(_))) {
                if let Type::Enum(own) = &attribute.kind {
                    texts.extend(self.enum_named(own).into_iter().flat_map(|own| own.words.iter().cloned()));
                    continue;
                }
                texts.push(match &attribute.default {
                    Some(MuValue::Text(text)) => text.clone(),
                    _ => String::new(),
                });
            }
        }
        let owners = self.classes.iter().map(|class| &class.attributes).chain(self.instances.iter().map(|instance| &instance.attributes));
        for values in owners.filter_map(|attributes| attributes.mu_values.as_ref()) {
            for (attribute, value) in &values.attributes {
                if let (true, SourceMuValue::Value(MuValue::Text(text))) = (attribute == name, value) {
                    texts.push(text.clone());
                }
            }
        }
        texts.sort();
        texts.dedup();
        texts
    }

    /// The ids a run gives the model's attributes and texts.
    pub fn mu_attribute_table(&self) -> AttributeTable {
        let mut kinds: BTreeMap<String, Type> = BTreeMap::new();
        let mut texts: Vec<String> = Vec::new();
        for class in self.classes.iter().filter(|class| self.is_mu_class(&class.name)) {
            for attribute in class.attributes.mu_attributes.iter().flatten() {
                kinds.entry(attribute.name.clone()).or_insert_with(|| attribute.kind.clone());
            }
        }
        let text_of = |kinds: &BTreeMap<String, Type>, name: &str, value: &MuValue| match (kinds.get(name), value) {
            (Some(Type::String | Type::Enum(_)), MuValue::Text(text)) => Some(text.clone()),
            _ => None,
        };
        for class in self.classes.iter().filter(|class| self.is_mu_class(&class.name)) {
            for attribute in class.attributes.mu_attributes.iter().flatten() {
                texts.extend(attribute.default.as_ref().and_then(|value| text_of(&kinds, &attribute.name, value)));
                if let Type::Enum(own) = &attribute.kind {
                    texts.extend(self.enum_named(own).into_iter().flat_map(|own| own.words.iter().cloned()));
                }
            }
        }
        let owners = self.classes.iter().map(|class| &class.attributes).chain(self.instances.iter().map(|instance| &instance.attributes));
        for attributes in owners {
            for (name, value) in attributes.mu_values.iter().flat_map(|values| &values.attributes) {
                if let SourceMuValue::Value(value) = value {
                    texts.extend(text_of(&kinds, name, value));
                }
            }
        }
        texts.sort();
        texts.dedup();
        texts.retain(|text| !text.is_empty());
        texts.insert(0, String::new());
        let (names, kinds) = kinds.into_iter().unzip();
        AttributeTable { names, kinds, texts }
    }

    /// Everything wrong with the model's carriers, joining and MU attributes.
    pub(crate) fn carrying_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let table = self.mu_attribute_table();
        self.declaration_problems(&mut problems);
        for (index, class) in self.classes.iter().enumerate() {
            let Some((_, built_in)) = self.chain(&class.name) else { continue };
            for (at, message) in own_problems(&class.attributes, built_in) {
                problems.push(Problem { pointer: format!("/classes/{index}/attributes{at}"), name: Some(class.name.clone()), message });
            }
        }
        for (index, instance) in self.instances.iter().enumerate() {
            let Some(resolved) = self.resolve(index) else { continue };
            for (at, message) in own_problems(&instance.attributes, resolved.built_in) {
                problems.push(Problem { pointer: format!("/instances/{index}/attributes{at}"), name: Some(instance.name.clone()), message });
            }
            let found = match resolved.built_in {
                "Source" => self.source_problems(index, &resolved),
                "AssemblyStation" => self.assembly_problems(index, &resolved, &table),
                "DisassemblyStation" => self.disassembly_problems(index, &resolved, &table),
                _ => Vec::new(),
            };
            problems.extend(found);
        }
        problems
    }

    /// An attribute with a reserved name, such as `load`, one of a type the model doesn't have or
    /// with a default that isn't of it, and one name declared with two types.
    fn declaration_problems(&self, problems: &mut Vec<Problem>) {
        let mut first: BTreeMap<&str, (&Type, &str)> = BTreeMap::new();
        for (index, class) in self.classes.iter().enumerate().filter(|(_, class)| self.is_mu_class(&class.name)) {
            for attribute in class.attributes.mu_attributes.iter().flatten() {
                let pointer = format!("/classes/{index}/attributes/mu_attributes/{}", crate::escape(&attribute.name));
                let name = Some(class.name.clone());
                if attribute.name == "load" {
                    problems.push(Problem { pointer, name, message: "an attribute can't be called `load`: `mu.load` is what an MU carries".into() });
                    continue;
                }
                if RESERVED.contains(&attribute.name.as_str()) {
                    problems.push(Problem { pointer, name, message: format!("an attribute can't be called `{}`: expectations read the MU's own `{}` as `entering_mu.{}`", attribute.name, attribute.name, attribute.name) });
                    continue;
                }
                // `entering_mu.` reads a figure's name as that figure, never as an attribute.
                if crabsim::figures::Figure::named(&attribute.name).is_some() {
                    problems.push(Problem { pointer, name, message: format!("an attribute can't be called `{}`, a figure's name, which `entering_mu.` would read as the figure: give it another, such as `{}_value`", attribute.name, attribute.name) });
                    continue;
                }
                if let Some(message) = self.unknown_enum(&attribute.kind) {
                    problems.push(Problem { pointer: format!("{pointer}/type"), name, message });
                    continue;
                }
                if let Some(message) = attribute.default.as_ref().and_then(|value| self.mu_value_problem(value, &attribute.kind)) {
                    problems.push(Problem { pointer: format!("{pointer}/default"), name, message });
                    continue;
                }
                match first.get(attribute.name.as_str()) {
                    Some(&(kind, declared_by)) if !same_type(kind, &attribute.kind) => problems.push(Problem {
                        pointer,
                        name,
                        message: format!(
                            "`{}` is {} in MU class `{declared_by}`: an attribute has one type in the whole model",
                            attribute.name,
                            with_article(kind)
                        ),
                    }),
                    Some(_) => {}
                    None => {
                        first.insert(&attribute.name, (&attribute.kind, &class.name));
                    }
                }
            }
        }
    }

    /// A Source's values for attributes its MU class has, each of its type.
    fn source_problems(&self, index: usize, resolved: &Resolved) -> Vec<Problem> {
        let mut problems = Vec::new();
        let Some(values) = &resolved.attributes.mu_values else { return problems };
        let Some(class) = self.source_mu_class(index) else { return problems };
        let declared = self.mu_attributes_of(&class);
        let (at, prefix) = self.pointer(index, resolved, Attribute::MuValues);
        for (name, value) in &values.attributes {
            let message = match (declared.iter().find(|attribute| &attribute.name == name), value) {
                (None, _) => {
                    let own = ["length", "width", "booking_point", "work_plan"];
                    let guess = crate::suggest::did_you_mean(name, declared.iter().map(|attribute| attribute.name.as_str()).chain(own));
                    format!("MU class `{class}` has no attribute `{name}`{guess}")
                }
                (Some(attribute), SourceMuValue::Sequence) if attribute.kind != Type::Int => {
                    format!("only an Int attribute counts {{\"from\": \"sequence\"}}, and `{name}` is {}", with_article(&attribute.kind))
                }
                (Some(attribute), SourceMuValue::Value(value)) => match self.mu_value_problem(value, &attribute.kind) {
                    Some(message) => message,
                    None => continue,
                },
                _ => continue,
            };
            problems.push(self.problem(index, format!("{at}/{}", crate::escape(name)), &prefix, message));
        }
        problems
    }

    /// An Assembly station's main MU and parts: entrances it has, MU classes, attributes the
    /// classes have, and parts its main MU's class has places for.
    fn assembly_problems(&self, index: usize, resolved: &Resolved, table: &AttributeTable) -> Vec<Problem> {
        let mut problems = Vec::new();
        let attributes = &resolved.attributes;
        let name = &self.instances[index].name;
        let entrances = self.connections_in(name).len();
        let main_class = match &attributes.main {
            None => {
                problems.push(self.problem(index, format!("/instances/{index}"), "", "an Assembly station needs its `main`: the MU the parts are loaded onto, by entrance or class".into()));
                None
            }
            Some(main) => {
                let (at, prefix) = self.pointer(index, resolved, Attribute::Main);
                if let Some(message) = self.choose_problem(main, entrances) {
                    problems.push(self.problem(index, at, &prefix, message));
                }
                match main {
                    Choose::Class(class) if self.is_mu_class(class) => Some(class.clone()),
                    _ => None,
                }
            }
        };
        // How many MUs the main MU's class carries, where the station names it.
        let places = main_class.as_ref().map(|class| self.resolve_class(class).and_then(|resolved| resolved.attributes.carrier).map_or(0, |carrier| carrier.places()));
        if let (Some(0), Some(class)) = (places, &main_class) {
            let (at, prefix) = self.pointer(index, resolved, Attribute::Main);
            problems.push(self.problem(index, at, &prefix, format!("the main MU's class `{class}` carries nothing: give it a capacity, such as {{\"x\": 2, \"y\": 1, \"z\": 1}}")));
        }
        let Some(parts) = &attributes.parts else {
            problems.push(self.problem(index, format!("/instances/{index}"), "", "an Assembly station needs its `parts`: what it loads onto each main MU".into()));
            return problems;
        };
        let (at, prefix) = self.pointer(index, resolved, Attribute::Parts);
        let main_declares = |attribute: &str| main_class.as_ref().is_none_or(|class| self.mu_attributes_of(class).iter().any(|declared| declared.name == attribute));
        let mut fixed = 0u64;
        for (place, part) in parts.iter().enumerate() {
            let at = format!("{at}/{place}");
            if let Some(message) = self.choose_problem(&part.choose, entrances) {
                problems.push(self.problem(index, at.clone(), &prefix, message));
            }
            if let Choose::Entrance(entrance) = part.choose
                && attributes.main == Some(Choose::Entrance(entrance))
            {
                problems.push(self.problem(index, at.clone(), &prefix, format!("entrance {entrance} brings the main MU: its parts need an entrance of their own")));
            }
            match &part.count {
                PartsCount::Fixed(count) => fixed += u64::from(*count),
                PartsCount::Attribute(attribute) => {
                    let message = match table.kind(attribute) {
                        None => Some(format!("no MU class has an attribute `{attribute}`{}", crate::suggest::did_you_mean(attribute, table.names.iter().map(String::as_str)))),
                        Some(Type::Int) if !main_declares(attribute) => Some(format!("the main MU's class `{}` has no attribute `{attribute}`", main_class.as_deref().unwrap_or_default())),
                        Some(Type::Int) => None,
                        Some(kind) => Some(format!("a count reads an Int attribute, and `{attribute}` is {}", with_article(kind))),
                    };
                    if let Some(message) = message {
                        problems.push(self.problem(index, format!("{at}/count"), &prefix, message));
                    }
                }
            }
            if let Some(attribute) = &part.matching {
                let part_declares = match &part.choose {
                    Choose::Class(class) if self.is_mu_class(class) => self.mu_attributes_of(class).iter().any(|declared| &declared.name == attribute),
                    _ => true,
                };
                let message = if table.kind(attribute).is_none() {
                    Some(format!("no MU class has an attribute `{attribute}`{}", crate::suggest::did_you_mean(attribute, table.names.iter().map(String::as_str))))
                } else if !main_declares(attribute) {
                    Some(format!("the main MU's class `{}` has no attribute `{attribute}` to match", main_class.as_deref().unwrap_or_default()))
                } else if !part_declares {
                    Some(format!("these parts' class has no attribute `{attribute}` to match"))
                } else {
                    None
                };
                if let Some(message) = message {
                    problems.push(self.problem(index, format!("{at}/match"), &prefix, message));
                }
            }
        }
        if let Some(places) = places.filter(|&places| places > 0 && fixed > u64::from(places)) {
            let class = main_class.as_deref().unwrap_or_default();
            problems.push(self.problem(index, at, &prefix, format!("its parts are {fixed} MUs, and the main MU's class `{class}` carries {places}")));
        }
        problems
    }

    /// A Disassembly station's unload entries: exits it has, MU classes, attributes and values,
    /// and an exit left for the carrier.
    fn disassembly_problems(&self, index: usize, resolved: &Resolved, table: &AttributeTable) -> Vec<Problem> {
        let mut problems = Vec::new();
        let name = &self.instances[index].name;
        let Some(unload) = &resolved.attributes.unload else {
            problems.push(self.problem(index, format!("/instances/{index}"), "", "a Disassembly station needs its `unload` entries: what it takes off and where each goes".into()));
            return problems;
        };
        let exits = self.connections_out(name).len();
        let (at, prefix) = self.pointer(index, resolved, Attribute::Unload);
        for (place, line) in unload.iter().enumerate() {
            let at = format!("{at}/{place}");
            if line.exit as usize > exits {
                problems.push(self.problem(index, format!("{at}/exit"), &prefix, format!("there is no exit {}: it has {exits}", line.exit)));
            }
            let message = match &line.choose {
                UnloadChoose::Class(class) if !self.is_mu_class(class) => Some(not_an_mu_class(self, class)),
                UnloadChoose::Class(_) => None,
                UnloadChoose::Where { attribute, equals } => match table.kind(attribute) {
                    None => Some(format!("no MU class has an attribute `{attribute}`{}", crate::suggest::did_you_mean(attribute, table.names.iter().map(String::as_str)))),
                    Some(kind) => match equals {
                        MuValue::Text(text) if matches!(kind, Type::String | Type::Enum(_)) => self.text_problem(attribute, kind, text),
                        _ => self.mu_value_problem(equals, kind).map(|_| format!("{} is not a value of `{attribute}`, which is {}", crate::write::mu_value(equals), with_article(kind))),
                    },
                },
            };
            if let Some(message) = message {
                problems.push(self.problem(index, at, &prefix, message));
            }
        }
        let named: std::collections::BTreeSet<u32> = unload.iter().map(|line| line.exit).collect();
        if exits > 0 && (1..=exits as u32).all(|exit| named.contains(&exit)) {
            problems.push(self.problem(index, at, &prefix, format!("the carrier leaves by an exit no unload entry names, and each of its {exits} exits has one")));
        }
        problems
    }

    /// Why a text the attribute `attribute`, of `kind`, a String or an enum, is compared with can't
    /// be one of its values, if it can't: it is no word of the enum, or no default, Source or code
    /// ever gives it.
    pub(crate) fn text_problem(&self, attribute: &str, kind: &Type, text: &str) -> Option<String> {
        let texts = self.texts_of(attribute);
        if texts.iter().any(|known| known == text) {
            return None;
        }
        if matches!(kind, Type::Enum(_)) {
            return self.mu_value_problem(&MuValue::Text(text.to_string()), kind);
        }
        let guess = crate::suggest::did_you_mean(text, texts.iter().map(String::as_str).filter(|known| !known.is_empty()));
        Some(format!("no MU ever has `{attribute}` `{text}`: its default and the Sources' values are the only texts it holds{guess}"))
    }

    /// What is wrong with a main MU's or part entry's choice, if anything.
    fn choose_problem(&self, choose: &Choose, entrances: usize) -> Option<String> {
        match choose {
            Choose::Entrance(entrance) if *entrance as usize > entrances => Some(format!("there is no entrance {entrance}: it has {entrances}")),
            Choose::Class(class) if !self.is_mu_class(class) => Some(not_an_mu_class(self, class)),
            _ => None,
        }
    }

    /// Where an instance's attribute is set, and what to put before a message about it when a
    /// class sets it: `for its instance <name>: `.
    fn pointer(&self, index: usize, resolved: &Resolved, attribute: Attribute) -> (String, String) {
        let name = attribute.name();
        match resolved.origin(attribute) {
            Origin::Class(class) => match self.classes.iter().position(|found| &found.name == class) {
                Some(place) => (format!("/classes/{place}/attributes/{name}"), format!("for its instance `{}`: ", self.instances[index].name)),
                None => (format!("/instances/{index}"), String::new()),
            },
            Origin::Instance => (format!("/instances/{index}/attributes/{name}"), String::new()),
            Origin::BuiltIn => (format!("/instances/{index}"), String::new()),
        }
    }

    fn problem(&self, index: usize, pointer: String, prefix: &str, message: String) -> Problem {
        Problem { pointer, name: Some(self.instances[index].name.clone()), message: format!("{prefix}{message}") }
    }
}

/// What is wrong with values a class or instance sets itself, whatever it inherits: a carrier's
/// capacity only on an MU class, a start that fits the class, a limit from 1. Each with the
/// pointer below `/attributes`.
fn own_problems(attributes: &Attributes, built_in: &str) -> Vec<(String, String)> {
    let mut problems = Vec::new();
    if attributes.carrier.is_some() && built_in != BUILT_IN_MU_CLASS {
        problems.push(("/capacity".into(), format!("{} {built_in}'s capacity is a number: only an MU class's is places, {{\"x\", \"y\", \"z\"}}", crate::article(built_in))));
    }
    if attributes.capacity.is_some() && built_in == BUILT_IN_MU_CLASS {
        problems.push(("/capacity".into(), "an MU class's capacity is how many MUs it carries, as places along each axis, such as {\"x\": 2, \"y\": 2, \"z\": 1}".into()));
    }
    if attributes.join_start.is_some() && built_in != "AssemblyStation" && Attribute::Start.applies_to(built_in) {
        problems.push(("/start".into(), "all_parts and each_part are an Assembly station's starts: use \"individual\" or \"batch\"".into()));
    }
    if attributes.start.is_some() && built_in == "AssemblyStation" {
        problems.push(("/start".into(), "an Assembly station starts with \"all_parts\" or \"each_part\"".into()));
    }
    if attributes.limit == Some(0) {
        problems.push(("/limit".into(), "a limit must be at least 1: leave it out for no limit".into()));
    }
    problems
}

fn not_an_mu_class(model: &Model, class: &str) -> String {
    format!("`{class}` is not an MU class{}", crate::suggest::did_you_mean(class, model.mu_classes()))
}

/// Whether two declarations are of one type: also an enum of a library in two versions of it, a
/// model keeping both (ADR 0040), each value checked against its own.
fn same_type(one: &Type, other: &Type) -> bool {
    let of_library = |kind: &Type| match kind {
        Type::Enum(name) => name.split_once(crate::PATH_SEPARATOR).map(|(library, name)| (crate::using::plain_name(library).to_string(), name.to_string())),
        _ => None,
    };
    one == other || of_library(one).is_some_and(|one| of_library(other) == Some(one))
}
