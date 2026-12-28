//! Attributes of the user's own (ADR 0044), carriers and joining (ADR 0036) in a model file: the ids
//! a run gives the model's attributes and text values, and what can be wrong with the attributes a
//! class declares and the values given for them, an MU class's capacity, a Source's values and
//! limit, and an Assembly or Disassembly station's entries.
//!
//! Every attribute a class declares, of objects or of MUs, gets an id, its place among the names in
//! alphabetical order, and keeps one type in the whole model. Every value is a number in a run: a
//! bool 0 or 1, a time in milliseconds, a text its place among the model's texts, sorted, an object
//! its id, -1 for none, and any other the number a file saves.

use crate::{Attribute, Attributes, Changeable, Choose, Model, OwnAttribute, OwnValue, Origin, PartsCount, Problem, Resolved, SourceMuValue, Type, UnloadChoose, BUILT_IN_MU_CLASS};
use crate::types::with_article;
use crabsim::AttributeId;
use std::collections::BTreeMap;

/// The names no attribute can have: rules read `mu.load` as what an MU carries, and expectations
/// read these after `entering_mu.`.
pub const RESERVED: [&str; 5] = ["load", "class", "step", "orientation", "lead_time_s"];

/// The model's attributes of the user's own and its text values as a run numbers them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AttributeTable {
    /// Every attribute a class declares, of objects or of MUs, in alphabetical order: its id is its
    /// place here.
    pub names: Vec<String>,
    /// Each attribute's type, by id: its first declaration's where two disagree, which `check`
    /// reports.
    pub kinds: Vec<Type>,
    /// Every text value the model names, sorted: a text is its place here in a run.
    pub texts: Vec<String>,
    /// The instances' names, by id, when an attribute is of type `Object`.
    pub objects: Vec<String>,
}

impl AttributeTable {
    /// The id a run gives the attribute `name`, if a class declares it.
    pub fn id(&self, name: &str) -> Option<AttributeId> {
        self.names.binary_search_by(|known| known.as_str().cmp(name)).ok().map(|at| at as AttributeId)
    }

    /// The type of the attribute `name`, if a class declares it.
    pub fn kind(&self, name: &str) -> Option<&Type> {
        self.id(name).map(|id| &self.kinds[usize::from(id)])
    }

    /// A value of type `kind` as a run holds it: a text not among the model's, no object and one the
    /// model doesn't have are -1, a text equal to none.
    pub fn engine_value(&self, value: &OwnValue, kind: &Type) -> f64 {
        match value {
            OwnValue::Number(value) | OwnValue::Share(value) => *value,
            OwnValue::Bool(value) => f64::from(u8::from(*value)),
            OwnValue::Time(time) => time.as_millis() as f64,
            OwnValue::Text(name) if matches!(kind, Type::Object(_)) => self.objects.iter().position(|known| known == name).map_or(-1.0, |at| at as f64),
            OwnValue::Text(text) => self.texts.binary_search(text).map_or(-1.0, |at| at as f64),
            // Tables are numbered as they are built.
            OwnValue::List(_) => crabsim::tables::EMPTY,
        }
    }

    /// A value a run holds of the attribute `id`, read back by its type: `None` for an id the model
    /// has no attribute of, for a text it doesn't know, and for a table or list, whose rows the run's
    /// tables have.
    pub fn value(&self, id: AttributeId, value: f64) -> Option<OwnValue> {
        self.value_of(self.kinds.get(usize::from(id))?, value)
    }

    /// The same of any value of type `kind`, such as a table's cell; a class is `None` too, which the
    /// run numbers.
    fn value_of(&self, kind: &Type, value: f64) -> Option<OwnValue> {
        let named = |names: &[String]| names.get(value as usize).filter(|_| value >= 0.0).cloned();
        Some(match kind {
            Type::Bool => OwnValue::Bool(value != 0.0),
            Type::Time => OwnValue::Time(crabsim::SimTime::from_millis(value.max(0.0) as u64)),
            Type::Share => OwnValue::Share(value),
            Type::String | Type::Enum(_) => OwnValue::Text(named(&self.texts)?),
            Type::Object(_) => OwnValue::Text(named(&self.objects).unwrap_or_default()),
            Type::Table | Type::List(_) | Type::Class(_) => return None,
            _ => OwnValue::Number(value),
        })
    }

    /// A value a run holds of the attribute `id`, in words by its type: `true`, `0:01:30`, `red`.
    pub fn word(&self, id: AttributeId, value: f64) -> String {
        self.kinds.get(usize::from(id)).map_or_else(|| value.to_string(), |kind| self.word_of(kind, value))
    }

    /// The same of any value of type `kind`.
    pub fn word_of(&self, kind: &Type, value: f64) -> String {
        match (self.value_of(kind, value), kind) {
            _ if value.is_nan() => "empty".to_string(),
            (Some(OwnValue::Time(time)), _) => crabsim::time::format_time_exact(time),
            (Some(OwnValue::Text(name)), Type::Object(_)) if name.is_empty() => "none".to_string(),
            (Some(read), _) => read.written(),
            (None, Type::Table) => "a table".to_string(),
            (None, Type::List(_)) => "a list".to_string(),
            (None, _) => format!("text {value}"),
        }
    }
}

impl Model {
    /// The attributes MUs of an MU class have, its parents' and its own, in declaring order.
    /// Empty for a class that isn't an MU class or declares none.
    pub fn mu_attributes_of(&self, class: &str) -> Vec<OwnAttribute> {
        self.resolve_class(class).filter(|resolved| resolved.built_in == BUILT_IN_MU_CLASS).and_then(|resolved| resolved.attributes.own_attributes).unwrap_or_default()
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

    /// Every value the model's files give an attribute of the user's own: each class's starting
    /// values, the values classes and instances give by name, the Sources' for their MUs, and those a
    /// scenario gives, so that a line can compare with one before any object has it.
    fn given_values(&self) -> impl Iterator<Item = (&str, &OwnValue)> {
        let owners = self.classes.iter().map(|class| &class.attributes).chain(self.instances.iter().map(|instance| &instance.attributes));
        owners.flat_map(|attributes| {
            let declared = attributes.own_attributes.iter().flatten().filter_map(|attribute| Some((attribute.name.as_str(), attribute.default.as_ref()?)));
            let own = attributes.own_values.iter().map(|(name, value)| (name.as_str(), value));
            let mus = attributes.mu_values.iter().flat_map(|values| &values.attributes).filter_map(|(name, value)| match value {
                SourceMuValue::Value(value) => Some((name.as_str(), value)),
                SourceMuValue::Sequence => None,
            });
            declared.chain(own).chain(mus)
        }).chain(self.values_in_scenarios())
    }

    /// Whether an MU class declares the attribute `name`, so MUs have it.
    pub(crate) fn mus_have(&self, name: &str) -> bool {
        self.classes.iter().any(|class| class.attributes.own_attributes.iter().flatten().any(|attribute| attribute.name == name) && self.is_mu_class(&class.name))
    }

    /// The type of the attribute `name` of MUs, if an MU class declares it.
    fn mu_kind<'t>(&self, table: &'t AttributeTable, name: &str) -> Option<&'t Type> {
        table.kind(name).filter(|_| self.mus_have(name))
    }

    /// The attributes the model's classes declare, of objects and of MUs, class by class.
    fn declared(&self) -> impl Iterator<Item = &OwnAttribute> {
        self.classes.iter().flat_map(|class| class.attributes.own_attributes.iter().flatten())
    }

    /// The texts the attribute `name`, a String or an enum, holds before any code: an enum's words,
    /// or each declaring class's starting value, no text without one, and the values classes,
    /// instances and Sources give it, sorted.
    pub fn texts_of(&self, name: &str) -> Vec<String> {
        let mut texts = Vec::new();
        for attribute in self.declared().filter(|attribute| attribute.name == name) {
            match &attribute.kind {
                Type::Enum(own) => texts.extend(self.enum_named(own).into_iter().flat_map(|own| own.words.iter().cloned())),
                Type::String if attribute.default.is_none() => texts.push(String::new()),
                _ => {}
            }
        }
        texts.extend(self.given_values().filter(|(given, _)| *given == name).filter_map(|(_, value)| match value {
            OwnValue::Text(text) => Some(text.clone()),
            _ => None,
        }));
        texts.extend(self.texts_replaced.iter().filter(|(given, _)| given == name).map(|(_, text)| text.clone()));
        texts.sort();
        texts.dedup();
        texts
    }

    /// The ids a run gives the model's attributes and texts.
    pub fn attribute_table(&self) -> AttributeTable {
        let mut kinds: BTreeMap<String, Type> = BTreeMap::new();
        let mut texts: Vec<String> = Vec::new();
        for attribute in self.declared() {
            kinds.entry(attribute.name.clone()).or_insert_with(|| attribute.kind.clone());
            if let Type::Enum(own) = &attribute.kind {
                texts.extend(self.enum_named(own).into_iter().flat_map(|own| own.words.iter().cloned()));
            }
        }
        let tables = self.has_tables();
        if kinds.is_empty() && !tables {
            return AttributeTable { texts: vec![String::new()], ..AttributeTable::default() };
        }
        texts.extend(self.given_values().filter_map(|(name, value)| match (kinds.get(name), value) {
            (Some(Type::String | Type::Enum(_)), OwnValue::Text(text)) => Some(text.clone()),
            _ => None,
        }));
        // Code may give a String any text, so one a line compares it with has its place too.
        let strings = |name: &str| kinds.get(name) == Some(&Type::String);
        if (tables || kinds.values().any(|kind| *kind == Type::String)) && self.has_code() {
            texts.extend(self.texts_compared(&strings));
        }
        if tables {
            texts.extend(self.texts_in_tables());
        }
        texts.sort();
        texts.dedup();
        texts.retain(|text| !text.is_empty());
        texts.insert(0, String::new());
        let objects = if tables || kinds.values().any(|kind| matches!(kind, Type::Object(_))) { self.instances.iter().map(|instance| instance.name.clone()).collect() } else { Vec::new() };
        let (names, kinds) = kinds.into_iter().unzip();
        AttributeTable { names, kinds, texts, objects }
    }

    /// Every text a line, an unload entry or an expectation compares one of the attributes `of` with,
    /// and every one a line compares a table's cell with or looks a row up by, which code may write
    /// there.
    fn texts_compared(&self, of: &dyn Fn(&str) -> bool) -> Vec<String> {
        use crate::expect::{Check, Target};
        use crate::rules::Cond;
        // What it is compared with, and the rows it looks up if it is a table's cell.
        let value_texts = |value: String| match crate::Lookup::parse(&value) {
            Some(Ok(lookup)) => lookup.rows_written().into_iter().chain([value]).collect(),
            _ => vec![value],
        };
        let mut texts = Vec::new();
        for attributes in self.classes.iter().map(|class| &class.attributes).chain(self.instances.iter().map(|instance| &instance.attributes)) {
            let time_lines: Vec<_> = attributes.process_time_rules.iter().flatten().filter_map(|text| crate::rules::TimeLine::parse(text).ok()).collect();
            texts.extend(time_lines.iter().filter_map(|line| line.cell()).flat_map(crate::Lookup::rows_written));
            let rules = match &attributes.distribution {
                Some(crate::DistributionStrategy::Rules(rules)) => &rules.lines[..],
                _ => &[],
            };
            let when = rules.iter().filter_map(|text| Some(crate::rules::Line::parse(text).ok()?.when)).chain(time_lines.into_iter().map(|line| line.when));
            for condition in when.flatten().flatten() {
                match condition {
                    Cond::Cell { lookup, value, .. } => {
                        texts.extend(lookup.rows_written());
                        texts.extend(value_texts(value));
                    }
                    Cond::Attribute { name, value, .. } | Cond::Own { name, value, .. } => texts.extend(value_texts(value).into_iter().filter(|text| of(&name) || text.ends_with(']'))),
                    Cond::Compare { right: crate::rules::Against::Cell(lookup), .. } => texts.extend(lookup.rows_written()),
                    _ => {}
                }
            }
            texts.extend(attributes.unload.iter().flatten().filter_map(|line| match &line.choose {
                UnloadChoose::Where { attribute, equals: OwnValue::Text(text) } if of(attribute) => Some(text.clone()),
                _ => None,
            }));
        }
        texts.extend(self.lines().into_iter().filter_map(|line| Check::parse(&line.expectation.text).ok()).filter_map(|check| match (check.read, check.target) {
            (Some(name), Target::Typed(text)) if of(&name) => Some(text),
            _ => None,
        }));
        texts
    }

    /// Everything wrong with the model's carriers, joining and attributes of the user's own.
    pub(crate) fn carrying_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let table = self.attribute_table();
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

    /// An attribute with a name it can't have, such as `load`, one of a type the model doesn't have
    /// or with a starting value that isn't of it, and one name declared with two types.
    fn declaration_problems(&self, problems: &mut Vec<Problem>) {
        let mut first: BTreeMap<&str, (&Type, &str)> = BTreeMap::new();
        for (index, class) in self.classes.iter().enumerate() {
            let built_in = self.chain(&class.name).map(|(_, built_in)| built_in);
            for attribute in class.attributes.own_attributes.iter().flatten() {
                let pointer = format!("/classes/{index}/attributes/own_attributes/{}", crate::escape(&attribute.name));
                let name = Some(class.name.clone());
                if let Some(message) = name_problem(&attribute.name, built_in) {
                    problems.push(Problem { pointer, name, message });
                    continue;
                }
                if let Some(message) = self.unknown_type(&attribute.kind) {
                    problems.push(Problem { pointer: format!("{pointer}/type"), name, message });
                    continue;
                }
                if matches!(attribute.kind, Type::Table | Type::List(_)) {
                    problems.extend(self.own_table_problems(attribute, built_in).into_iter().map(|(at, message)| Problem { pointer: format!("{pointer}{at}"), name: name.clone(), message }));
                } else if let Some(message) = attribute.default.as_ref().and_then(|value| self.unfit_value(value, &attribute.kind)) {
                    problems.push(Problem { pointer: format!("{pointer}/default"), name, message });
                    continue;
                }
                match first.get(attribute.name.as_str()) {
                    Some(&(kind, declared_by)) if !same_type(kind, &attribute.kind) => problems.push(Problem {
                        pointer,
                        name,
                        message: format!(
                            "`{}` is {} in class `{declared_by}`: an attribute has one type in the whole model, on objects and MUs alike",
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

    /// The values the class or instance `own` (made from the classes of `chain`, its own first for a
    /// class) gives attributes by name: each one its classes declare, a value of its type. `unread`
    /// are the names given what no attribute's value is, such as a list. Each with the pointer below
    /// `/attributes`. Without a chain, which is a problem of its own, only names no class declares.
    pub(crate) fn given_problems(&self, own: &Attributes, chain: Option<&[&crate::Class]>, built_in: Option<&str>, unread: &[(String, serde_json::Value)]) -> Vec<(String, String)> {
        let mut problems = Vec::new();
        let declared: Vec<&OwnAttribute> = chain.into_iter().flatten().flat_map(|class| class.attributes.own_attributes.iter().flatten()).collect();
        let mut problem = |name: &str, message: String| problems.push((format!("/{name}"), message));
        let unknown = |name: &str| {
            if let Some(message) = crate::observe::read_only_problem(name) {
                return Some(message);
            }
            let elsewhere = self.classes.iter().find(|class| class.attributes.own_attributes.iter().flatten().any(|attribute| attribute.name == name));
            match (elsewhere, built_in) {
                (Some(_), None) => None,
                (Some(class), Some(_)) => Some(format!("unknown attribute `{name}`: class `{}` declares it, which this isn't of", class.name)),
                (None, _) => {
                    let known = crate::form::ATTRIBUTES.into_iter().chain(declared.iter().map(|attribute| attribute.name.as_str()));
                    Some(format!("unknown attribute `{name}`{}", crate::suggest::did_you_mean(name, known)))
                }
            }
        };
        for (name, value) in &own.own_values {
            match declared.iter().find(|attribute| &attribute.name == name) {
                Some(_) if own.own_attributes.iter().flatten().any(|attribute| &attribute.name == name) => {
                    problem(&crate::escape(name), format!("this class declares `{name}` itself: give its value as the `default` there"));
                }
                Some(attribute) if matches!(attribute.kind, Type::Table | Type::List(_)) => {
                    for (at, message) in self.table_value_problems(value, &attribute.kind, attribute.table.as_deref()) {
                        problem(&format!("{}{at}", crate::escape(name)), message);
                    }
                }
                Some(attribute) => {
                    if let Some(message) = self.unfit_value(value, &attribute.kind) {
                        problem(&crate::escape(name), message);
                    }
                }
                None => {
                    if let Some(message) = unknown(name) {
                        problem(&crate::escape(name), message);
                    }
                }
            }
        }
        for (name, written) in unread {
            match declared.iter().find(|attribute| &attribute.name == name) {
                Some(attribute) => problem(&crate::escape(name), self.own_not_a(&attribute.kind, written)),
                None => {
                    if let Some(message) = unknown(name) {
                        problem(&crate::escape(name), message);
                    }
                }
            }
        }
        problems
    }

    /// What is wrong with an attribute of type `Table` or `List` as a class declares it, each with the
    /// pointer below the declaration.
    fn own_table_problems(&self, attribute: &OwnAttribute, built_in: Option<&str>) -> Vec<(String, String)> {
        let table = attribute.table.as_deref().cloned().unwrap_or_default();
        if built_in == Some(BUILT_IN_MU_CLASS) {
            return vec![("/type".into(), format!("an MU's attribute can't be {}: give an object one, or the model a table of its own, and the MU the entry it is looked up by", with_article(&attribute.kind)))];
        }
        let mut problems = self.column_problems(&table.columns);
        problems.extend(table.row_limit.and_then(crate::tables::row_limit_problem).map(|message| ("/row_limit".into(), message)));
        if problems.is_empty()
            && let Some(rows) = &attribute.default
        {
            problems.extend(self.table_value_problems(rows, &attribute.kind, Some(&table)).into_iter().map(|(at, message)| (format!("/default{at}"), message)));
        }
        problems
    }

    /// Why `value` can't be given for an attribute of type `kind`, `None` when it can: it isn't of
    /// it, or names an object or class the model doesn't have.
    pub fn unfit_value(&self, value: &OwnValue, kind: &Type) -> Option<String> {
        self.own_value_problem(value, kind).or_else(|| self.object_problem(value, kind)).or_else(|| self.class_problem(value, kind))
    }

    /// Why the object `value` names can't be one of type `kind`: there is none of that name, or it is
    /// of another class. `None` for an empty text, which is no object.
    fn object_problem(&self, value: &OwnValue, kind: &Type) -> Option<String> {
        let (Type::Object(class), OwnValue::Text(name)) = (kind, value) else { return None };
        if name.is_empty() {
            return None;
        }
        if self.instances.is_empty() {
            return Some(format!("there is no object `{name}` here: leave it out until a model has one"));
        }
        let Some(instance) = self.instances.iter().find(|instance| &instance.name == name) else {
            return Some(format!("there is no object `{name}`{}", crate::suggest::did_you_mean(name, self.instances.iter().map(|instance| instance.name.as_str()))));
        };
        let class = class.as_ref()?;
        (&instance.class != class && !self.is_of_class(&instance.class, class)).then(|| format!("`{name}` is of class `{}`, not {}", instance.class, with_article(kind)))
    }

    /// Why the class `value` names can't be one of type `kind`: there is none of that name, or it isn't
    /// the one asked for or derived from it.
    fn class_problem(&self, value: &OwnValue, kind: &Type) -> Option<String> {
        let (Type::Class(of), OwnValue::Text(name)) = (kind, value) else { return None };
        if let Some(message) = self.no_class(name) {
            return Some(message);
        }
        let of = of.as_ref().filter(|of| *of != name && !self.is_of_class(name, of))?;
        Some(if of == BUILT_IN_MU_CLASS { not_an_mu_class(self, name) } else { format!("`{name}` is not `{of}` or a class derived from it") })
    }

    /// A Source's values for attributes its MU class has, each of its type.
    fn source_problems(&self, index: usize, resolved: &Resolved) -> Vec<Problem> {
        let mut problems = Vec::new();
        let Some(values) = &resolved.attributes.mu_values else { return problems };
        let (at, prefix) = self.pointer(index, resolved, Attribute::MuValues);
        let (declared, what) = match (&resolved.attributes.orders, self.source_mu_class(index)) {
            (Some(orders), _) => {
                let given = [("length", values.length.is_some()), ("width", values.width.is_some()), ("booking_point", values.booking_point.is_some()), ("work_plan", values.work_plan.is_some())];
                for (key, _) in given.into_iter().filter(|(_, given)| *given) {
                    let message = format!("its MUs are its orders', each with the `{key}` of its class: leave it out here, or give the classes theirs");
                    problems.push(self.problem(index, format!("{at}/{key}"), &prefix, message));
                }
                // A list that isn't one is a problem already.
                if self.orders_of(index).is_none_or(|list| self.resolve(list).is_none_or(|list| self.order_columns(&list.attributes.table_columns(list.built_in), &AttributeTable::default()).is_err())) {
                    return problems;
                }
                (self.attributes_of_orders(orders), "no MU class its orders can be of has an attribute".to_string())
            }
            (None, Some(class)) => (self.mu_attributes_of(&class), format!("MU class `{class}` has no attribute")),
            (None, None) => return problems,
        };
        for (name, value) in &values.attributes {
            let message = match (declared.iter().find(|attribute| &attribute.name == name), value) {
                (None, _) => {
                    let own = ["length", "width", "booking_point", "work_plan"];
                    let guess = crate::suggest::did_you_mean(name, declared.iter().map(|attribute| attribute.name.as_str()).chain(own));
                    format!("{what} `{name}`{guess}")
                }
                (Some(attribute), SourceMuValue::Sequence) if attribute.kind != Type::Int => {
                    format!("only an Int attribute counts {{\"from\": \"sequence\"}}, and `{name}` is {}", with_article(&attribute.kind))
                }
                (Some(attribute), SourceMuValue::Value(value)) => match self.unfit_value(value, &attribute.kind) {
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
                    let message = match self.mu_kind(table, attribute) {
                        None => Some(format!("no MU class has an attribute `{attribute}`{}", crate::suggest::did_you_mean(attribute, table.names.iter().map(String::as_str).filter(|name| self.mus_have(name))))),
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
                let message = if self.mu_kind(table, attribute).is_none() {
                    Some(format!("no MU class has an attribute `{attribute}`{}", crate::suggest::did_you_mean(attribute, table.names.iter().map(String::as_str).filter(|name| self.mus_have(name)))))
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
                UnloadChoose::Where { attribute, equals } => match self.mu_kind(table, attribute) {
                    None => Some(format!("no MU class has an attribute `{attribute}`{}", crate::suggest::did_you_mean(attribute, table.names.iter().map(String::as_str).filter(|name| self.mus_have(name))))),
                    Some(kind) => match equals {
                        OwnValue::Text(text) if matches!(kind, Type::String | Type::Enum(_)) => self.text_problem(attribute, kind, text),
                        _ if self.own_value_problem(equals, kind).is_none() => self.object_problem(equals, kind),
                        _ => self.own_value_problem(equals, kind).map(|_| format!("{} is not a value of `{attribute}`, which is {}", crate::write::own_value(equals), with_article(kind))),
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
            return self.own_value_problem(&OwnValue::Text(text.to_string()), kind);
        }
        // Code can give a String any text.
        if self.has_code() {
            return None;
        }
        let guess = crate::suggest::did_you_mean(text, texts.iter().map(String::as_str).filter(|known| !known.is_empty()));
        let what = if self.mus_have(attribute) { "MU" } else { "object" };
        Some(format!("no {what} ever has `{attribute}` `{text}`: its default and the values given in the model are the only texts it holds{guess}"))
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

/// Why an attribute of the user's own can't be called `name` on a class of the built-in class
/// `built_in`, when it is known: lines, expectations or the file read that name as something else.
pub(crate) fn name_problem(name: &str, built_in: Option<&str>) -> Option<String> {
    let mus = built_in == Some(BUILT_IN_MU_CLASS);
    if name == "load" {
        return Some("an attribute can't be called `load`: `mu.load` is what an MU carries".into());
    }
    if RESERVED.contains(&name) {
        return Some(format!("an attribute can't be called `{name}`: expectations read the MU's own `{name}` as `entering_mu.{name}`"));
    }
    // `entering_mu.` and `Weld 1.` read a figure's name as that figure, never as an attribute.
    if crabsim::figures::Figure::named(name).is_some() {
        return Some(format!("an attribute can't be called `{name}`, a figure's name, which `entering_mu.` would read as the figure: give it another, such as `{name}_value`"));
    }
    // An MU's attributes are told apart from an object's by the class, so only its own are taken there.
    let built_in_attribute = Attribute::ALL.into_iter().find(|attribute| attribute.name() == name).filter(|attribute| !mus || attribute.applies_to(BUILT_IN_MU_CLASS));
    if built_in_attribute.is_some() || name == OLDER_NAME {
        return Some(format!("an attribute can't be called `{name}`, the name of a built-in one: give it another, such as `own_{name}`"));
    }
    if !mus && Changeable::ALL.iter().any(|changeable| changeable.name() == name) {
        return Some(format!("an attribute can't be called `{name}`, by which a scenario changes an object's failure profiles: give it another, such as `own_{name}`"));
    }
    if !mus && crate::observe::is_read_only(name) {
        return Some(format!("an attribute can't be called `{name}`, which every object has as crabsim's own: give it another, such as `own_{name}`"));
    }
    None
}

/// What files written before ADR 0044 call the attributes an MU class declares.
pub(crate) const OLDER_NAME: &str = "mu_attributes";

/// Whether two declarations are of one type: also an enum of a library in two versions of it, a
/// model keeping both (ADR 0040), each value checked against its own.
pub(crate) fn same_type(one: &Type, other: &Type) -> bool {
    let of_library = |kind: &Type| match kind {
        Type::Enum(name) => name.split_once(crate::PATH_SEPARATOR).map(|(library, name)| (crate::using::plain_name(library).to_string(), name.to_string())),
        _ => None,
    };
    one == other || of_library(one).is_some_and(|one| of_library(other) == Some(one))
}
