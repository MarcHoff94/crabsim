//! The decision record in words (ADR 0030, spec issue 162's PR 6): a decision a run recorded, with
//! names for what the run knows by id, the line that held as the model writes it, and every value
//! in its figure's own unit, for the operation that reads the record and for the window.

use crate::rules::{Line, TimeLine};
use crate::{DistributionStrategy, Model};
use crabsim::decisions::{Answer, Builtin, BuiltinAnswer, DecidedBy, Listed, Made, Readout, Refused};
use crabsim::rules::{RuleScope, StateName};
use crabsim::hooks::{Observed, Value};
use crabsim::{Type, NO_DESTINATION, SimTime};

/// One decision in words.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisionWords {
    /// When it was made, in simulated time since Init.
    pub time: SimTime,
    /// The object deciding: the one passing the MU on, or the Station whose process time it is.
    pub object: String,
    pub mu: u32,
    /// The MU's class.
    pub class: String,
    /// The MU's current step, where it was going next, if it had one.
    pub step: Option<String>,
    /// What decided: `rules`, `process_time`, `code` or `strategy`, the object's own built-in one.
    pub by: &'static str,
    /// The line that held, numbered from 1, as the model writes it: `None` when none did, and for
    /// code.
    pub line: Option<(usize, String)>,
    /// What it read, in the order it read it, each line's reading begun with its number, such as
    /// `line 2: Line A.working_share last 30min = 62.5%`.
    pub read: Vec<String>,
    /// What it answered, such as `to Line B`.
    pub answer: String,
    /// Where the MU went from the deciding object after it, if it moved before the next decision
    /// there.
    pub went_to: Option<String>,
}

/// An observer's call in words: which attribute changed, from what to what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeWords {
    /// The row's attribute as the file names it, such as `failed`, `mus` or `quality`.
    pub attribute: String,
    pub old: String,
    pub new: String,
}

/// What words a model's decisions take: the names of its instances, MU classes and destinations,
/// and the lines each object decides by. Worked out once per model.
#[derive(Debug, Clone)]
pub struct DecisionNames {
    instances: Vec<String>,
    /// Each instance's built-in class, for a state's word (a Buffer is holding, not busy).
    built_ins: Vec<&'static str>,
    mu_classes: Vec<String>,
    destinations: Vec<String>,
    /// Each instance's distribution rules, canonical, if it has any.
    rules: Vec<Vec<String>>,
    /// Each instance's process-time lines, canonical, if it has any.
    times: Vec<Vec<String>>,
    /// MU attributes' names, types and the model's texts, by their ids in a run (ADR 0036).
    attributes: crate::AttributeTable,
    /// The MU kinds each MU class stands for, sorted, in the order of `Model::mu_classes`: how a
    /// rule's `mu.load.<class>` reads.
    classes_by_kinds: Vec<(Vec<crabsim::MuKindId>, String)>,
    /// Each table's name and columns, a heading and a type each, by its id (ADR 0044).
    tables: Vec<(String, Vec<(String, Type)>)>,
    /// The classes a cell may name, by their ids in a run.
    classes: Vec<String>,
}

impl Model {
    /// The names its decisions are worded with, as the run built from it knows them by id.
    pub fn decision_names(&self) -> DecisionNames {
        let (description, ids) = crate::build::build_with_ids(self);
        let columns = |table: &crabsim::TableDescription| table.rows.shape().columns().iter().map(|column| (column.label.clone(), column.ty.clone())).collect();
        let tables = description.tables().iter().map(|table| (table.name.clone(), columns(table))).collect();
        let canonical = |text: &String, read: &dyn Fn(&str) -> Option<String>| read(text).unwrap_or_else(|| text.clone());
        let (mut rules, mut times) = (Vec::new(), Vec::new());
        for index in 0..self.instances.len() {
            let resolved = self.resolve(index);
            let attributes = resolved.as_ref().map(|resolved| &resolved.attributes);
            rules.push(match attributes.and_then(|attributes| attributes.distribution.as_ref()) {
                Some(DistributionStrategy::Rules(distribution)) => distribution.lines.iter().map(|text| canonical(text, &|text| Line::parse(text).ok().map(|line| line.text()))).collect(),
                _ => Vec::new(),
            });
            times.push(match attributes.and_then(|attributes| attributes.process_time_rules.as_ref()) {
                Some(lines) => lines.iter().map(|text| canonical(text, &|text| TimeLine::parse(text).ok().map(|line| line.text()))).collect(),
                None => Vec::new(),
            });
        }
        DecisionNames {
            instances: self.instances.iter().map(|instance| instance.name.clone()).collect(),
            built_ins: self.instances.iter().map(|instance| self.chain(&instance.class).map_or("", |(_, built_in)| built_in)).collect(),
            mu_classes: ids.mu_classes.clone(),
            destinations: ids.destination_names(),
            rules,
            times,
            attributes: self.attribute_table(),
            classes_by_kinds: self
                .mu_classes()
                .into_iter()
                .filter_map(|class| {
                    let mut kinds = ids.kinds.get(class)?.clone();
                    kinds.sort_unstable();
                    Some((kinds, class.to_string()))
                })
                .collect(),
            tables,
            classes: ids.classes.names.clone(),
        }
    }
}

impl DecisionNames {
    /// The instance's name, by its id in a run.
    pub fn object(&self, id: u32) -> String {
        self.instances.get(id as usize).cloned().unwrap_or_else(|| format!("object {id}"))
    }

    pub fn class(&self, kind: crabsim::MuKindId) -> String {
        self.mu_classes.get(usize::from(kind)).filter(|class| !class.is_empty()).cloned().unwrap_or_else(|| format!("MU kind {kind}"))
    }

    pub fn destination(&self, destination: crabsim::DestinationId) -> Option<String> {
        (destination != NO_DESTINATION).then(|| self.destinations.get(usize::from(destination)).cloned().unwrap_or_else(|| format!("destination {destination}")))
    }

    /// An MU attribute's name, by its id in a run.
    pub fn attribute(&self, id: crabsim::AttributeId) -> String {
        self.attributes.names.get(usize::from(id)).cloned().unwrap_or_else(|| format!("attribute {id}"))
    }

    /// A value of an MU attribute in words by its type, such as `true`, `0:01:30` or `red`.
    pub fn attribute_value(&self, id: crabsim::AttributeId, value: f64) -> String {
        self.attributes.word(id, value)
    }

    /// An observer's call in words (ADR 0038 amended): the row's attribute as the file names it,
    /// and its old and new value as the attribute is written, a state by its name, `mus` as a
    /// count, a time as times are written and an MU attribute by its type. `object` is the call's
    /// object, the one observed or the one holding the MU.
    pub fn change(&self, object: u32, attribute: Observed, old: &Value, new: &Value) -> ChangeWords {
        let built_in = self.built_ins.get(object as usize).copied().unwrap_or_default();
        let state = |state: StateName| if state == StateName::Busy && built_in == "Buffer" { "holding" } else { state_word(state) };
        let value = |value: &Value| match (attribute, value) {
            (_, Value::State(name)) => state(*name).to_string(),
            (_, Value::Bool(holds)) => holds.to_string(),
            (_, Value::Int(count)) => count.to_string(),
            (_, Value::Time(time)) => crabsim::time::format_time_exact(*time),
            (Observed::Attribute(id), Value::Number(number)) => self.attribute_value(id, *number),
            (_, Value::Number(number)) => number.to_string(),
        };
        let attribute_name = match attribute {
            Observed::State => crate::observe::STATE.to_string(),
            Observed::Is(name) => state(name).to_string(),
            Observed::Mus => crate::observe::MUS.to_string(),
            Observed::ProcessTime => "process_time".to_string(),
            Observed::Attribute(id) => self.attribute(id),
        };
        ChangeWords { attribute: attribute_name, old: value(old), new: value(new) }
    }

    /// The MU class a rule named for these kinds, `mu.load.<class>`, if one stands for exactly
    /// them.
    fn class_of_kinds(&self, kinds: &[crabsim::MuKindId]) -> Option<&str> {
        let mut sorted = kinds.to_vec();
        sorted.sort_unstable();
        self.classes_by_kinds.iter().find(|(known, _)| *known == sorted).map(|(_, class)| class.as_str())
    }

    fn objects(&self, ids: &[u32]) -> String {
        ids.iter().map(|&id| self.object(id)).collect::<Vec<_>>().join(", ")
    }

    /// The decision in words.
    pub fn words(&self, made: &Made) -> DecisionWords {
        let decision = &made.decision;
        let lines = match decision.by {
            DecidedBy::Rules => self.rules.get(decision.object as usize),
            DecidedBy::ProcessTime => self.times.get(decision.object as usize),
            DecidedBy::Code | DecidedBy::ProcessTimeCode | DecidedBy::Builtin => None,
        };
        let line = decision.line.map(|at| (at + 1, lines.and_then(|lines| lines.get(at)).cloned().unwrap_or_default()));
        let mut read: Vec<String> = decision
            .read
            .iter()
            .map(|read| {
                let what = self.readout(&read.what);
                match read.line {
                    Some(at) => format!("line {}: {what}", at + 1),
                    None => what,
                }
            })
            .collect();
        // A built-in strategy reads no lines: what it found is who refused the MU and why.
        if let Answer::Builtin(builtin) = &decision.answer {
            read.extend(builtin.refused.iter().map(|(object, why)| format!("{} refused it: {}", self.object(*object), refusal_words(*why))));
        }
        DecisionWords {
            time: made.time,
            object: self.object(decision.object),
            mu: decision.mu,
            class: self.class(decision.kind),
            step: self.destination(decision.step),
            by: match decision.by {
                DecidedBy::Rules => "rules",
                DecidedBy::ProcessTime => "process_time",
                DecidedBy::Code => "code",
                DecidedBy::ProcessTimeCode => "process_time_code",
                DecidedBy::Builtin => "strategy",
            },
            line,
            read,
            answer: self.answer(&decision.answer),
            went_to: made.went_to.map(|id| self.object(id)),
        }
    }

    pub fn readout(&self, what: &Readout) -> String {
        let none = || "none".to_string();
        match what {
            Readout::Class(kind) => format!("class = {}", self.class(*kind)),
            Readout::Destination(destination) => format!("destination = {}", self.destination(*destination).unwrap_or_else(none)),
            Readout::Step(step) => format!("step = {}", self.destination(*step).unwrap_or_else(none)),
            Readout::Orientation(crosswise) => format!("orientation = {}", if *crosswise { "crosswise" } else { "lengthwise" }),
            Readout::TimeOfDay(time) => format!("time of day = {}", crate::rules::time_of_day_text(*time)),
            Readout::State { object, state } => format!("{}.state now = {}", self.object(*object), state_word(*state)),
            Readout::Figure { object, figure, scope, value } => {
                let value = value.map_or_else(none, |value| crate::expect::written(figure.unit(), value));
                format!("{}.{} {} = {value}", self.object(*object), figure.name(), scope_words(*scope))
            }
            Readout::ProcessTime { object, time } => format!("{}.process_time = {}", self.object(*object), time.map_or_else(none, crabsim::time::format_time_exact)),
            Readout::Attribute { attribute, value } => format!("mu.{} = {}", self.attribute(*attribute), value.map_or_else(none, |value| self.attribute_value(*attribute, value))),
            Readout::ObjectAttribute { object, attribute, value } => {
                format!("{}.{} = {}", self.object(*object), self.attribute(*attribute), value.map_or_else(none, |value| self.attribute_value(*attribute, value)))
            }
            Readout::Cell { table, column, row, value } => self.cell(*table, *column, *row, *value),
            Readout::Load { kinds, count } => match (kinds.as_slice(), self.class_of_kinds(kinds)) {
                ([], _) => format!("mu.load = {count}"),
                (_, Some(class)) => format!("mu.load.{class} = {count}"),
                ([kind], None) => format!("mu.load.{} = {count}", self.class(*kind)),
                (several, None) => format!("mu.load of {} = {count}", several.iter().map(|&kind| self.class(kind)).collect::<Vec<_>>().join(", ")),
            },
        }
    }

    /// A table's cell and what it held: its column by its heading, its row by its place, which is
    /// where it stood then, `Cycle times[Weld 1, #2] = 0:00:45`.
    fn cell(&self, table: crabsim::TableId, column: u32, row: u32, value: f64) -> String {
        let named = self.tables.get(table as usize);
        let name = named.map_or_else(|| format!("table #{}", table + 1), |(name, _)| name.clone());
        let its = named.and_then(|(_, columns)| columns.get(column as usize));
        let value = match its {
            Some((_, Type::Class(_))) => self.classes.get(value as usize).filter(|_| value >= 0.0).cloned().unwrap_or_else(|| value.to_string()),
            Some((_, kind)) => self.attributes.word_of(kind, value),
            None => value.to_string(),
        };
        match its {
            // A list has one column, without a heading.
            Some((heading, _)) if heading.is_empty() => format!("{name}[#{}] = {value}", row + 1),
            Some((heading, _)) => format!("{name}[{heading}, #{}] = {value}", row + 1),
            None => format!("{name}[#{}, #{}] = {value}", column + 1, row + 1),
        }
    }

    pub fn answer(&self, answer: &Answer) -> String {
        match answer {
            Answer::Offered(successors) => match successors.as_slice() {
                [] => "to none of its successors".to_string(),
                [only] => format!("to {}", self.object(*only)),
                several => format!("to the first that takes it of {}", self.objects(several)),
            },
            Answer::RoundRobin(among) => format!("round robin among {}", self.objects(among)),
            Answer::Weighted(among) => format!("weighted among {}", self.objects(among)),
            Answer::OwnStrategy => "its own strategy".to_string(),
            Answer::Time(time) => format!("a process time of {}", crabsim::time::format_time_exact(*time)),
            Answer::OwnTime(time) => format!("its own process time, {}", crabsim::time::format_time_exact(*time)),
            Answer::PlanStep(time) => format!("its work plan step's own time, {}, which wins over the lines", crabsim::time::format_time_exact(*time)),
            Answer::Successor(to) => format!("to {}", self.object(*to)),
            Answer::Hold => "hold it".to_string(),
            Answer::Builtin(builtin) => self.builtin(builtin),
        }
    }

    /// A built-in strategy's decision, such as `round robin: offered to Mill 1, refused, then
    /// Mill 2, which took it`.
    fn builtin(&self, builtin: &BuiltinAnswer) -> String {
        let strategy = match builtin.strategy {
            Builtin::RoundRobin => "round robin".to_string(),
            Builtin::Weighted => "weighted".to_string(),
            Builtin::ByDestination { weighted } => format!("by destination, then {}", if weighted { "weighted" } else { "round robin" }),
        };
        let mut words = strategy;
        match &builtin.listed {
            Some(Listed::Exits(exits)) => words += &format!(", among the exits listing its destination: {}", self.objects(exits)),
            Some(Listed::StraightAcross) => words += ", straight across, since no exit lists its destination",
            None => {}
        }
        if builtin.retry
            && let Some(&only) = builtin.offered.first()
        {
            words += &format!(", answering {}'s retry", self.object(only));
        }
        let took = builtin.offered.len() > builtin.refused.len();
        let offered: Vec<String> = builtin
            .offered
            .iter()
            .map(|&object| match builtin.refused.iter().find(|(refused, _)| *refused == object) {
                Some((_, why)) => format!("{} ({})", self.object(object), refusal_words(*why)),
                None => format!("{}, which took it", self.object(object)),
            })
            .collect();
        match (offered.is_empty(), took) {
            (true, _) => words + ": no successor could be offered it",
            (false, true) => format!("{words}: offered to {}", offered.join(", then ")),
            (false, false) => format!("{words}: offered to {}, none taking it, so it waits", offered.join(", then ")),
        }
    }
}

/// Why a successor refused an MU, in words.
fn refusal_words(why: Refused) -> &'static str {
    match why {
        Refused::Full => "full",
        Refused::Locked => "its entrance closed",
        Refused::Interrupted => "failed, stopped or paused",
        Refused::OthersWaiting => "others waiting for it first",
    }
}

/// A state as lines write it.
pub fn state_word(state: StateName) -> &'static str {
    match state {
        StateName::Busy => "busy",
        StateName::Blocked => "blocked",
        StateName::Idle => "idle",
        StateName::Receiving => "receiving",
        StateName::Loading => "loading",
        StateName::Unloading => "unloading",
        StateName::Failed => "failed",
        StateName::Paused => "paused",
        StateName::WaitingForParts => "waiting_for_parts",
    }
}

/// A scope as lines write it, a stretch with the largest unit that divides it.
fn scope_words(scope: RuleScope) -> String {
    match scope {
        RuleScope::Now => "now".to_string(),
        RuleScope::SinceStart => "since start".to_string(),
        RuleScope::Last(length) => format!("last {}", with_unit(length)),
    }
}

fn with_unit(time: SimTime) -> String {
    let millis = time.as_millis();
    match crabsim::time::TIME_UNITS.iter().rev().find(|(_, unit)| millis > 0 && millis.is_multiple_of(*unit)) {
        Some((name, unit)) => format!("{}{name}", millis / unit),
        None => format!("{}s", millis as f64 / 1000.0),
    }
}
