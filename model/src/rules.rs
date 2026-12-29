//! Rules in a model file (ADR 0030): an object's distribution as when/then lines, read in order,
//! the first that holds deciding where the MU goes, its `default` strategy deciding when none
//! does or a line says so:
//!
//! ```json
//! "distribution": { "rules": [
//!     "when class = Frame then smallest working_share last 30min of Line A, Line B among those free",
//!     "when time of day >= 22:00 or time of day < 06:00 then to Night shift",
//!     "otherwise default"
//! ], "default": "round_robin" }
//! ```
//!
//! A line is `when <conditions> then <action>`, or `otherwise <action>` for one that always holds.
//! Conditions join with `and`, which binds first, and `or`. A condition is `class = <MU class>`
//! (or `!=`, a comma-separated list for any of them), `destination = <destination>` (or `!=`),
//! `time of day <comparison> <hh:mm>`, `<instance>.state now = <state>` (or `!=`), or a figure
//! `<instance>.<figure> <now|since start|last <time>>` compared with a value with its unit or
//! another figure. The MU's attributes are read as `mu.<attribute>` (ADR 0036) and an object's own
//! as `this.<attribute>`, the object deciding, or `<instance>.<attribute>` (ADR 0044), compared
//! with a value or with another attribute or figure of the same type. A table's cell
//! (`crate::lookup`) stands wherever an attribute does, `Limits[Weight, this]`. An action is `to <successor>`, `smallest` or `largest <figure> <scope>`, `of`
//! some successors or all, `among those free` (the default: the best free one takes it) or
//! `and wait` (only the best, waited for), `round robin` among some or all, `weighted among`
//! some (by the object's own weighted ranking), or `default`.
//!
//! This module reads and writes lines, checks them against the model and builds them into the
//! engine's `crabsim::rules`, which never sees names.

use crate::expect::{target, time_value, Comparison, Target};
use crate::lookup::{Built, Facts, Lookup, Missing};
use crate::shapes::What;
use crate::{DistributionStrategy, Model, Origin, Problem, Shapes, State};
use crabsim::figures::{Figure, Scope, Subject};
use crabsim::rules::{Action, Compare, Condition, Operand, Reading, RuleLine, RuleScope, Rules, StateName, TimeRules};
use crabsim::{DestinationId, MuKindId, SimTime};
use std::collections::HashMap;

/// Whether `text` can name an MU attribute: letters, digits and `_`, starting with a letter.
pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An object's rules and the strategy they hand the choice back to.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleDistribution {
    /// Each line in its canonical form once it reads.
    pub lines: Vec<String>,
    /// Round robin, weighted or by destination: what `default` means, and what decides when no
    /// line holds.
    pub default: DistributionStrategy,
}

/// A figure of an instance, as a rule names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub figure: Figure,
    pub scope: Scope,
    /// How a `last` scope's length is written, such as `30min`.
    last_written: Option<String>,
}

impl Named {
    fn text(&self) -> String {
        format!("{}.{} {}", self.name, self.figure.name(), scope_text(self.scope, self.last_written.as_deref()))
    }
}

/// What a figure is compared with.
#[derive(Debug, Clone, PartialEq)]
pub enum Against {
    Value(Target),
    Figure(Named),
    /// An attribute of the user's own (ADR 0044): the instance `object`'s, the deciding object's
    /// for `this`, or the MU's for `mu`.
    Own { object: String, name: String },
    /// A table's cell.
    Cell(Lookup),
}

/// One condition, by name.
#[derive(Debug, Clone, PartialEq)]
pub enum Cond {
    Class { names: Vec<String>, equal: bool },
    Destination { name: String, equal: bool },
    /// The MU's current step names one of these classes or instances (ADR 0030).
    Step { names: Vec<String>, equal: bool },
    /// How the MU lies, `lengthwise` or `crosswise` (ADR 0034).
    Orientation { crosswise: bool, equal: bool },
    TimeOfDay { comparison: Comparison, time: SimTime },
    Compare { left: Named, comparison: Comparison, right: Against },
    /// The MU's value of one of its attributes, `mu.<attribute>`, against a value as written, read
    /// by the attribute's type once checked (ADR 0036).
    Attribute { name: String, comparison: Comparison, value: String },
    /// An object's value of an attribute of the user's own (ADR 0044), `this.<attribute>` for the
    /// object deciding or `<instance>.<attribute>`, against a value as written, read as
    /// `Attribute`'s is.
    Own { object: String, name: String, comparison: Comparison, value: String },
    /// A table's cell, against a value as written, read as `Attribute`'s is.
    Cell { lookup: Lookup, comparison: Comparison, value: String },
    /// How many MUs the MU carries, `mu.load`, or how many of an MU class and those derived from
    /// it, `mu.load.<class>` (ADR 0036).
    Load { class: Option<String>, comparison: Comparison, count: u32 },
}

/// One action, by name.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    To(String),
    Best { figure: Figure, scope: Scope, last_written: Option<String>, largest: bool, of: Vec<String>, wait: bool },
    RoundRobin { among: Vec<String> },
    Weighted { among: Vec<String> },
    Default,
}

/// A line, read.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Groups joined by `or`, conditions within one by `and`. Empty for `otherwise`.
    pub when: Vec<Vec<Cond>>,
    pub then: Act,
}

const COMPARISONS: [(&str, Comparison); 6] = [
    (">=", Comparison::AtLeast),
    ("<=", Comparison::AtMost),
    ("!=", Comparison::NotEqual),
    (">", Comparison::Above),
    ("<", Comparison::Below),
    ("=", Comparison::Equal),
];

const FORM: &str = "write a rule as `when <conditions> then <action>` or `otherwise <action>`, such as `when class = Frame then smallest working_share last 30min of Line A, Line B among those free`";

fn scope_text(scope: Scope, last: Option<&str>) -> String {
    match scope {
        Scope::Now => "now".into(),
        Scope::SinceStart => "since start".into(),
        Scope::Last(_) => format!("last {}", last.unwrap_or_default()),
        Scope::Always => "always".into(),
    }
}

fn list(text: &str) -> Vec<String> {
    text.split(',').map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).collect()
}

/// Where `text` holds what `of` finds, outside the brackets of a lookup: a table's column may be
/// called `Load and unload`. A bracket no other closes counts as none.
fn outside<'t>(text: &'t str, of: impl Fn(&'t str) -> Option<usize>) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = of(&text[from..]).map(|at| from + at) {
        let within = text[..at].rfind('[').filter(|open| !text[*open..at].contains(']')).and_then(|_| text[at..].find(']')).filter(|close| !text[at..at + close].contains('['));
        match within {
            None => return Some(at),
            Some(close) => from = at + close,
        }
    }
    None
}

/// Splits `text` at every ` <word> ` standing alone, such as ` or `.
fn split_word<'t>(text: &'t str, word: &str) -> Vec<&'t str> {
    let word = format!(" {word} ");
    let (mut parts, mut rest) = (Vec::new(), text);
    while let Some(at) = outside(rest, |text| text.find(&word)) {
        parts.push(rest[..at].trim());
        rest = &rest[at + word.len()..];
    }
    parts.push(rest.trim());
    parts
}

/// A time of day as `h:mm` or `h:mm:ss`, from 0:00 to 24:00.
fn time_of_day(typed: &str) -> Option<SimTime> {
    let parts: Vec<&str> = typed.split(':').collect();
    if !(2..=3).contains(&parts.len()) || parts.iter().any(|part| part.is_empty() || !part.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let numbers: Vec<u64> = parts.iter().map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let (hours, minutes, seconds) = (numbers[0], numbers[1], numbers.get(2).copied().unwrap_or(0));
    let total = (hours * 3600 + minutes * 60 + seconds) * 1000;
    (minutes < 60 && seconds < 60 && total <= 86_400_000).then(|| SimTime::from_millis(total))
}

pub(crate) fn time_of_day_text(time: SimTime) -> String {
    let seconds = time.as_millis() / 1000;
    if seconds.is_multiple_of(60) {
        format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60)
    } else {
        format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }
}

/// `<name>.<figure> <scope>` at the start of `text`, and what follows it.
fn reading(text: &str) -> Result<(Named, &str), String> {
    let text = text.trim_start();
    // The name runs to the last `.` that a figure's name follows.
    let mut found = None;
    for (dot, _) in text.match_indices('.') {
        let rest = &text[dot + 1..];
        let word = rest.split_whitespace().next().unwrap_or_default();
        if let Some(figure) = Figure::named(word) {
            found = Some((dot, figure, dot + 1 + word.len()));
        }
    }
    let Some((dot, figure, after)) = found else {
        return Err(format!("no figure after a `.` in `{}`: a figure is read as `<instance>.<figure> <now|since start|last <time>>`, such as `Line A.working_share last 30min`", text.trim()));
    };
    let name = text[..dot].trim();
    if name.is_empty() {
        return Err(format!("`.{}` names no instance before it", figure.name()));
    }
    if figure.subject() == Subject::Mu {
        return Err(format!("`{}` is an MU's figure: a rule reads the MU's class and destination as `class = …` and `destination = …`", figure.name()));
    }
    let rest = text[after..].trim_start();
    let (scope, last_written, rest) = if let Some(rest) = rest.strip_prefix("now") {
        (Scope::Now, None, rest)
    } else if let Some(rest) = rest.strip_prefix("since start") {
        (Scope::SinceStart, None, rest)
    } else if let Some(rest) = rest.strip_prefix("last ") {
        let typed = rest.split_whitespace().next().unwrap_or_default();
        let Some((length, written)) = time_value(typed) else {
            return Err(format!("`last` takes a length of time, such as `300s`, `30min`, `1h` or `8:00:00`, not `{typed}`"));
        };
        if length == SimTime::ZERO {
            return Err("`last` takes a length longer than 0".into());
        }
        (Scope::Last(length), Some(written), &rest.trim_start()[typed.len()..])
    } else if rest.starts_with("always") {
        return Err(format!("a rule reads `{}` now, since start or over the last stretch: `always` is for expectations", figure.name()));
    } else {
        return Err(format!("a scope comes after `{}`: `now`, `since start` or `last <time>`", figure.name()));
    };
    if !crabsim::rules::readable(figure) {
        return Err(format!("a rule can't read `{}`: it reads figures the statistics keep as the run goes, such as working_share, mus or throughput_per_hour", figure.name()));
    }
    if !figure.has_scope(scope.kind()) {
        let scopes: Vec<&str> = figure.scopes().iter().filter(|kind| **kind != crabsim::figures::ScopeKind::Always).map(|kind| kind.written()).collect();
        return Err(format!("`{}` is read {}, not {}", figure.name(), scopes.join(" or "), scope.kind().written()));
    }
    Ok((Named { name: name.to_string(), figure, scope, last_written }, rest))
}

/// `<object>.<attribute>` as an attribute of the user's own is read, if `text` has its form: `this`,
/// `mu` or an instance's name, and a name an attribute can have, which no figure's is.
fn own_read(text: &str) -> Option<(&str, &str)> {
    let (object, name) = text.trim().rsplit_once('.')?;
    (!object.is_empty() && is_name(name) && Figure::named(name).is_none()).then(|| (object.trim_end(), name))
}

pub(crate) fn comparison(text: &str) -> Option<(Comparison, &str)> {
    let text = text.trim_start();
    COMPARISONS.iter().find(|(written, _)| text.starts_with(written)).map(|(written, comparison)| (*comparison, text[written.len()..].trim()))
}

pub(crate) fn written(comparison: Comparison) -> &'static str {
    COMPARISONS.iter().find(|(_, found)| *found == comparison).map(|(written, _)| *written).expect("every comparison is written")
}

fn condition(text: &str) -> Result<Cond, String> {
    let text = text.trim();
    for (word, example) in [("class", "Frame"), ("destination", "Shipping"), ("step", "Welding")] {
        if let Some(rest) = text.strip_prefix(word).filter(|rest| rest.starts_with([' ', '=', '!'])) {
            let Some((comparison, value)) = comparison(rest).filter(|(comparison, _)| matches!(comparison, Comparison::Equal | Comparison::NotEqual)) else {
                return Err(format!("`{word}` is compared with = or !=, such as `{word} = {example}`"));
            };
            let equal = comparison == Comparison::Equal;
            if value.is_empty() {
                return Err(format!("`{word} {}` names nothing", written(comparison)));
            }
            return Ok(match word {
                "class" => Cond::Class { names: list(value), equal },
                "step" => Cond::Step { names: list(value), equal },
                _ => Cond::Destination { name: value.to_string(), equal },
            });
        }
    }
    if let Some(rest) = text.strip_prefix("orientation").filter(|rest| rest.starts_with([' ', '=', '!'])) {
        let Some((comparison, value)) = comparison(rest).filter(|(comparison, _)| matches!(comparison, Comparison::Equal | Comparison::NotEqual)) else {
            return Err("`orientation` is compared with = or !=, such as `orientation = crosswise`".into());
        };
        let crosswise = match value {
            "crosswise" => true,
            "lengthwise" => false,
            _ => return Err(format!("an MU lies `lengthwise` or `crosswise`, not `{value}`")),
        };
        return Ok(Cond::Orientation { crosswise, equal: comparison == Comparison::Equal });
    }
    // `mu.` always means the MU (ADR 0036): an instance's figure is never read this way.
    if let Some(rest) = text.strip_prefix("mu.") {
        return mu_condition(rest);
    }
    if let Some(rest) = text.strip_prefix("time of day") {
        let Some((comparison, value)) = comparison(rest) else {
            return Err("`time of day` is compared with >=, <=, >, <, = or !=, such as `time of day >= 06:00`".into());
        };
        let Some(time) = time_of_day(value) else {
            return Err(format!("a time of day is written as hours and minutes, such as `06:00` or `22:30`, not `{value}`"));
        };
        return Ok(Cond::TimeOfDay { comparison, time });
    }
    // The figure read runs to the first comparison.
    let Some(at) = outside(text, |text| text.find(['<', '>', '=', '!'])) else {
        if own_read(text).is_some() || Lookup::parse(text).is_some() {
            return Err(format!("a comparison comes after `{text}`: >=, <=, >, <, = or !="));
        }
        let (left, _) = reading(text)?;
        return Err(format!("a comparison comes after `{}`: >=, <=, >, <, = or !=", left.text()));
    };
    if let Some(lookup) = Lookup::parse(&text[..at]) {
        let lookup = lookup?;
        let Some((comparison, value)) = comparison(&text[at..]) else {
            return Err(format!("a comparison comes after `{}`: >=, <=, >, <, = or !=", lookup.text()));
        };
        if value.is_empty() {
            return Err(format!("`{} {}` compares with nothing", lookup.text(), written(comparison)));
        }
        return Ok(Cond::Cell { lookup, comparison, value: compared_text(value)? });
    }
    if let Some((object, name)) = own_read(&text[..at]) {
        let Some((comparison, value)) = comparison(&text[at..]) else {
            return Err(format!("a comparison comes after `{object}.{name}`: >=, <=, >, <, = or !="));
        };
        if value.is_empty() {
            return Err(format!("`{object}.{name} {}` compares with nothing", written(comparison)));
        }
        return Ok(Cond::Own { object: object.to_string(), name: name.to_string(), comparison, value: compared_text(value)? });
    }
    let (left, rest) = reading(&text[..at])?;
    if !rest.trim().is_empty() {
        return Err(format!("`{}` is followed by `{}` before its comparison", left.text(), rest.trim()));
    }
    let Some((comparison, right)) = comparison(&text[at..]) else {
        return Err(format!("a comparison comes after `{}`: >=, <=, >, <, = or !=", left.text()));
    };
    if right.is_empty() {
        return Err(format!("`{} {}` compares with nothing", left.text(), written(comparison)));
    }
    let unit = left.figure.unit();
    let right = if let Some(lookup) = Lookup::parse(right).filter(|_| unit != crabsim::figures::Unit::State) {
        Against::Cell(lookup?)
    } else if right.contains('.') && right.split('.').next_back().and_then(|word| word.split_whitespace().next()).is_some_and(|word| Figure::named(word).is_some()) {
        let (named, rest) = reading(right)?;
        if !rest.trim().is_empty() {
            return Err(format!("`{}` is followed by `{}`", named.text(), rest.trim()));
        }
        if named.figure.unit() != unit || unit == crabsim::figures::Unit::State {
            return Err(format!("`{}` and `{}` aren't in the same unit", left.figure.name(), named.figure.name()));
        }
        Against::Figure(named)
    } else if let Some((object, name)) = own_read(right).filter(|_| unit != crabsim::figures::Unit::State) {
        Against::Own { object: object.to_string(), name: name.to_string() }
    } else {
        Against::Value(target(unit, right)?)
    };
    if unit == crabsim::figures::Unit::State && !matches!(comparison, Comparison::Equal | Comparison::NotEqual) {
        return Err("a state is compared with = or !=".into());
    }
    Ok(Cond::Compare { left, comparison, right })
}

/// `mu.<attribute> <comparison> <value>`, `mu.load` or `mu.load.<class>` compared with a count.
fn mu_condition(rest: &str) -> Result<Cond, String> {
    let at = rest.find(['<', '>', '=', '!']).ok_or_else(|| format!("a comparison comes after `mu.{}`: >=, <=, >, <, = or !=", rest.trim()))?;
    let (read, rest) = (rest[..at].trim(), &rest[at..]);
    let Some((comparison, value)) = comparison(rest) else {
        return Err(format!("a comparison comes after `mu.{read}`: >=, <=, >, <, = or !="));
    };
    if value.is_empty() {
        return Err(format!("`mu.{read} {}` compares with nothing", written(comparison)));
    }
    let class = match read.strip_prefix("load") {
        Some("") => Some(None),
        Some(class) => class.strip_prefix('.').map(|class| Some(class.trim().to_string())),
        None => None,
    };
    if let Some(class) = class {
        if class.as_deref() == Some("") {
            return Err("`mu.load.` names no MU class: write `mu.load` for every MU it carries or `mu.load.<class>`".into());
        }
        let count = value.parse::<u32>().map_err(|_| format!("`mu.load` is compared with a number of MUs, such as `mu.load >= 4`, not `{value}`"))?;
        return Ok(Cond::Load { class, comparison, count });
    }
    if !is_name(read) {
        return Err(format!("`mu.{read}` names no attribute: an attribute's name is letters, digits and _, starting with a letter"));
    }
    Ok(Cond::Attribute { name: read.to_string(), comparison, value: compared_text(value)? })
}

/// What a condition compares with, a table's cell in its one form.
fn compared_text(value: &str) -> Result<String, String> {
    Ok(match Lookup::parse(value) {
        Some(Ok(lookup)) => lookup.text(),
        // Any text may end in brackets.
        _ => value.to_string(),
    })
}

/// A rule's value for an attribute of `kind`, as the run holds it, or why it isn't one.
/// `named` is how the line reads the attribute: `mu.variant` in a rule, `entering_mu.variant` in an
/// expectation, `variant` in an observer's row.
pub(crate) fn attribute_value(named: &str, kind: &crate::Type, comparison: Comparison, value: &str, table: &crate::AttributeTable) -> Result<f64, String> {
    use crate::{OwnValue, Type};
    ordered(named, kind, comparison)?;
    let read = match kind {
        Type::Int | Type::Float => value.parse::<f64>().ok().filter(|number| number.is_finite()).map(OwnValue::Number),
        Type::Bool => value.parse().ok().map(OwnValue::Bool),
        kind => crate::coerce(&OwnValue::Text(value.to_string()), kind),
    };
    read.map(|read| table.engine_value(&read, kind)).ok_or_else(|| format!("`{value}` is not a value of `{named}`, which is {}", crate::types::with_article(kind)))
}

/// Whether values of `kind` have an order, so `comparison` can compare them: the others are only
/// equal or not.
fn ordered(named: &str, kind: &crate::Type, comparison: Comparison) -> Result<(), String> {
    use crate::Type;
    if matches!(kind, Type::Bool | Type::String | Type::Enum(_) | Type::Object(_)) && !matches!(comparison, Comparison::Equal | Comparison::NotEqual) {
        return Err(format!("`{named}` is {}, compared with = or !=", crate::types::with_article(kind)));
    }
    Ok(())
}

fn action(text: &str) -> Result<Act, String> {
    let text = text.trim();
    if text == "default" {
        return Ok(Act::Default);
    }
    if let Some(name) = text.strip_prefix("to ") {
        return Ok(Act::To(name.trim().to_string()));
    }
    if let Some(rest) = text.strip_prefix("round robin") {
        let rest = rest.trim();
        if rest.is_empty() {
            return Ok(Act::RoundRobin { among: Vec::new() });
        }
        let Some(among) = rest.strip_prefix("among ") else {
            return Err(format!("`round robin` goes on with `among <successors>` or nothing, not `{rest}`"));
        };
        return Ok(Act::RoundRobin { among: list(among) });
    }
    if let Some(among) = text.strip_prefix("weighted among ") {
        return Ok(Act::Weighted { among: list(among) });
    }
    for (word, largest) in [("smallest ", false), ("largest ", true)] {
        let Some(rest) = text.strip_prefix(word) else { continue };
        // The figure is each successor's: read as if of a successor named `_`.
        let as_read = format!("_.{rest}");
        let (named, rest) = reading(&as_read)?;
        let mut rest = rest.trim();
        let wait = if let Some(before) = rest.strip_suffix("and wait") {
            rest = before.trim();
            true
        } else {
            if let Some(before) = rest.strip_suffix("among those free") {
                rest = before.trim();
            }
            false
        };
        let of = if rest.is_empty() {
            Vec::new()
        } else if let Some(names) = rest.strip_prefix("of ") {
            list(names)
        } else {
            return Err(format!("after the scope come `of <successors>`, then `among those free` or `and wait`, not `{rest}`"));
        };
        if named.figure == Figure::State {
            return Err("a state has no smallest or largest: choose by a figure, such as working_share or mus".into());
        }
        return Ok(Act::Best { figure: named.figure, scope: named.scope, last_written: named.last_written, largest, of, wait });
    }
    Err(format!("`{text}` isn't an action: `to <successor>`, `smallest` or `largest <figure> <scope> [of <successors>] [among those free|and wait]`, `round robin [among <successors>]`, `weighted among <successors>` or `default`"))
}

/// A line's conditions and its action's text: `when <conditions> then <action>`, or
/// `otherwise <action>` with no conditions. `form` says how to write one.
fn when_then<'t>(text: &'t str, form: &str) -> Result<(Vec<Vec<Cond>>, &'t str), String> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("otherwise ") {
        return Ok((Vec::new(), rest));
    }
    let Some(rest) = text.strip_prefix("when ") else {
        return Err(form.to_string());
    };
    let Some((conditions, then)) = outside(rest, |text| text.find(" then ")).map(|at| (&rest[..at], &rest[at + " then ".len()..])) else {
        return Err(format!("a rule's conditions are followed by ` then <action>`: {form}"));
    };
    let when = split_word(conditions, "or").into_iter().map(|group| split_word(group, "and").into_iter().map(condition).collect::<Result<Vec<_>, _>>()).collect::<Result<Vec<_>, _>>()?;
    Ok((when, then))
}

/// A line as written from its conditions and its action's text.
fn when_then_text(when: &[Vec<Cond>], then: &str) -> String {
    if when.is_empty() {
        return format!("otherwise {then}");
    }
    let condition = |condition: &Cond| match condition {
        Cond::Class { names, equal } => format!("class {} {}", if *equal { "=" } else { "!=" }, names.join(", ")),
        Cond::Destination { name, equal } => format!("destination {} {name}", if *equal { "=" } else { "!=" }),
        Cond::Step { names, equal } => format!("step {} {}", if *equal { "=" } else { "!=" }, names.join(", ")),
        Cond::Orientation { crosswise, equal } => format!("orientation {} {}", if *equal { "=" } else { "!=" }, if *crosswise { "crosswise" } else { "lengthwise" }),
        Cond::TimeOfDay { comparison, time } => format!("time of day {} {}", written(*comparison), time_of_day_text(*time)),
        Cond::Compare { left, comparison, right } => {
            let right = match right {
                Against::Value(Target::Number { written, .. }) => written.clone(),
                Against::Value(Target::State(state)) => state.name().to_string(),
                Against::Value(Target::Names(names)) => names.join(", "),
                Against::Value(Target::Needed(needed)) => needed.text(),
                Against::Value(Target::Typed(written)) => written.clone(),
                Against::Value(Target::Own(own)) => own.written.clone(),
                Against::Figure(named) => named.text(),
                Against::Own { object, name } => format!("{object}.{name}"),
                Against::Cell(lookup) => lookup.text(),
            };
            format!("{} {} {right}", left.text(), written(*comparison))
        }
        Cond::Attribute { name, comparison, value } => format!("mu.{name} {} {value}", written(*comparison)),
        Cond::Own { object, name, comparison, value } => format!("{object}.{name} {} {value}", written(*comparison)),
        Cond::Cell { lookup, comparison, value } => format!("{} {} {value}", lookup.text(), written(*comparison)),
        Cond::Load { class: None, comparison, count } => format!("mu.load {} {count}", written(*comparison)),
        Cond::Load { class: Some(class), comparison, count } => format!("mu.load.{class} {} {count}", written(*comparison)),
    };
    let when: Vec<String> = when.iter().map(|group| group.iter().map(condition).collect::<Vec<_>>().join(" and ")).collect();
    format!("when {} then {then}", when.join(" or "))
}

/// Renames in what an attribute is compared with, if it reads a table's cell. `None` if it doesn't.
fn rename_cell(value: &mut String, from: &str, to: &str, what: What<'_>, shapes: &Shapes) -> Option<bool> {
    let mut lookup = Lookup::parse(value)?.ok()?;
    let changed = lookup.rename(from, to, what, shapes);
    if changed {
        *value = lookup.text();
    }
    Some(changed)
}

/// Renames in every table's cell that conditions read, saying whether any named it.
pub(crate) fn rename_in_cells(when: &mut [Vec<Cond>], from: &str, to: &str, what: What<'_>, shapes: &Shapes) -> bool {
    let mut changed = false;
    for condition in when.iter_mut().flatten() {
        if let Cond::Attribute { value, .. } | Cond::Own { value, .. } | Cond::Cell { value, .. } = condition {
            changed |= rename_cell(value, from, to, what, shapes).unwrap_or(false);
        }
        // A cell compared with an object, a class or a word by name.
        if let Cond::Cell { lookup, value, .. } = condition
            && value == from
            && lookup.kinds(shapes).iter().any(|kind| what.is_in(kind))
        {
            *value = to.to_string();
            changed = true;
        }
        if let Cond::Cell { lookup, .. } | Cond::Compare { right: Against::Cell(lookup), .. } = condition {
            changed |= lookup.rename(from, to, what, shapes);
        }
    }
    changed
}

/// Renames the instance an attribute is compared with an attribute or figure of, if `value` reads
/// one.
fn rename_read(value: &mut String, rename: &mut impl FnMut(&mut String)) {
    if Lookup::parse(value).is_some() {
        return;
    }
    let read = own_read(value).map(|(object, name)| (object.to_string(), format!(".{name}")));
    let read = read.or_else(|| {
        let (mut named, rest) = reading(value).ok()?;
        let object = std::mem::take(&mut named.name);
        rest.trim().is_empty().then(|| (object, named.text()))
    });
    if let Some((mut object, rest)) = read {
        let before = object.clone();
        rename(&mut object);
        if object != before {
            *value = format!("{object}{rest}");
        }
    }
}

fn what(class: bool) -> What<'static> {
    if class { What::Class } else { What::Object }
}

/// Renames the instance `from`, or with `class` the class or MU class `from`, in conditions,
/// saying whether any named it. Without `places` it isn't what a destination or a step names, as
/// for a class where an instance has the name.
fn rename_conditions(when: &mut [Vec<Cond>], from: &str, to: &str, class: bool, places: bool, shapes: &Shapes) -> bool {
    let mut changed = rename_in_cells(when, from, to, what(class), shapes);
    let mut rename = |name: &mut String| {
        if name == from {
            *name = to.to_string();
            changed = true;
        }
    };
    for condition in when.iter_mut().flatten() {
        match condition {
            Cond::Own { object, value, .. } if !class => {
                rename(object);
                rename_read(value, &mut rename);
            }
            Cond::Attribute { value, .. } | Cond::Cell { value, .. } if !class => rename_read(value, &mut rename),
            Cond::Class { names, .. } if class => names.iter_mut().for_each(&mut rename),
            Cond::Load { class: Some(name), .. } if class => rename(name),
            // A destination or a step names an instance or a class.
            Cond::Destination { name, .. } if places => rename(name),
            Cond::Step { names, .. } if places => names.iter_mut().for_each(&mut rename),
            Cond::Compare { left, right, .. } if !class => {
                rename(&mut left.name);
                match right {
                    Against::Figure(named) => rename(&mut named.name),
                    Against::Own { object, .. } => rename(object),
                    Against::Value(_) | Against::Cell(_) => {}
                }
            }
            _ => {}
        }
    }
    changed
}

impl Line {
    /// Reads a line. Names aren't looked up: that's `Model::rule_problems`.
    pub fn parse(text: &str) -> Result<Line, String> {
        let (when, then) = when_then(text, FORM)?;
        Ok(Line { when, then: action(then)? })
    }

    /// The line in its canonical form.
    pub fn text(&self) -> String {
        let then = match &self.then {
            Act::To(name) => format!("to {name}"),
            Act::Best { figure, scope, last_written, largest, of, wait } => {
                let of = if of.is_empty() { String::new() } else { format!(" of {}", of.join(", ")) };
                let how = if *wait { "and wait" } else { "among those free" };
                format!("{} {} {}{of} {how}", if *largest { "largest" } else { "smallest" }, figure.name(), scope_text(*scope, last_written.as_deref()))
            }
            Act::RoundRobin { among } if among.is_empty() => "round robin".into(),
            Act::RoundRobin { among } => format!("round robin among {}", among.join(", ")),
            Act::Weighted { among } => format!("weighted among {}", among.join(", ")),
            Act::Default => "default".into(),
        };
        when_then_text(&self.when, &then)
    }

    /// The same line naming `to` where it named the instance `from`, or with `class` the class or
    /// MU class `from`, for a rename. `None` if it doesn't name it.
    pub fn renamed(&self, from: &str, to: &str, class: bool) -> Option<Line> {
        self.renamed_with(from, to, class, true, &Shapes::default())
    }

    /// The same in a model whose tables have these columns, which say what a lookup's entries name.
    /// Without `places` a destination or a step isn't renamed, as for a class where an instance has
    /// the name.
    pub(crate) fn renamed_with(&self, from: &str, to: &str, class: bool, places: bool, shapes: &Shapes) -> Option<Line> {
        let mut line = self.clone();
        let mut changed = rename_conditions(&mut line.when, from, to, class, places, shapes);
        let mut rename = |name: &mut String| {
            if name == from {
                *name = to.to_string();
                changed = true;
            }
        };
        if !class {
            match &mut line.then {
                Act::To(name) => rename(name),
                Act::Best { of: names, .. } | Act::RoundRobin { among: names } | Act::Weighted { among: names } => names.iter_mut().for_each(&mut rename),
                Act::Default => {}
            }
        }
        changed.then_some(line)
    }
}

// ---------- A Station's process time by MU ----------

const TIME_FORM: &str = "write a line of a process time as `when <conditions> then <time>` or `otherwise <time>`, a time, such as `30s`, `2min`, `1:20` or a number of seconds, or `default` for the Station's own, such as `when class = Frame then 30s` or `when step = Deburr then 1:20`, or a table's cell, such as `otherwise Cycle times[this, mu.class]`";

/// A line of a Station's process time by MU (ADR 0030), read: the conditions a distribution
/// rule has, without the next destination, and a time.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeLine {
    /// Groups joined by `or`, conditions within one by `and`. Empty for `otherwise`.
    pub when: Vec<Vec<Cond>>,
    pub then: LineTime,
}

/// The time a line gives.
#[derive(Debug, Clone, PartialEq)]
pub enum LineTime {
    /// The Station's own, `default`.
    Own,
    /// This, and how the line writes it, such as `30s`.
    Fixed(SimTime, String),
    /// A table's cell.
    Cell(Lookup),
}

impl TimeLine {
    /// Reads a line. Names aren't looked up: that's `Model::rule_problems`.
    pub fn parse(text: &str) -> Result<TimeLine, String> {
        let (when, then) = when_then(text, TIME_FORM)?;
        let then = then.trim();
        if then == "default" {
            return Ok(TimeLine { when, then: LineTime::Own });
        }
        if let Some(lookup) = Lookup::parse(then) {
            return Ok(TimeLine { when, then: LineTime::Cell(lookup?) });
        }
        match time_value(then) {
            Some((time, written)) => Ok(TimeLine { when, then: LineTime::Fixed(time, written) }),
            None => Err(format!("`{then}` isn't a time: {TIME_FORM}")),
        }
    }

    /// The line in its canonical form.
    pub fn text(&self) -> String {
        let then = match &self.then {
            LineTime::Own => "default".to_string(),
            LineTime::Fixed(_, written) => written.clone(),
            LineTime::Cell(lookup) => lookup.text(),
        };
        when_then_text(&self.when, &then)
    }

    /// The same line naming `to` where it named `from`, as `Line::renamed` does.
    pub fn renamed(&self, from: &str, to: &str, class: bool) -> Option<TimeLine> {
        self.renamed_with(from, to, class, true, &Shapes::default())
    }

    /// As [`Line::renamed_with`].
    pub(crate) fn renamed_with(&self, from: &str, to: &str, class: bool, places: bool, shapes: &Shapes) -> Option<TimeLine> {
        let mut line = self.clone();
        let mut changed = rename_conditions(&mut line.when, from, to, class, places, shapes);
        changed |= line.rename_cell(from, to, what(class), shapes);
        changed.then_some(line)
    }

    /// Renames in every table's cell the line reads, its time included, saying whether any named it.
    pub(crate) fn rename_in_cells(&mut self, from: &str, to: &str, what: What<'_>, shapes: &Shapes) -> bool {
        let changed = rename_in_cells(&mut self.when, from, to, what, shapes);
        self.rename_cell(from, to, what, shapes) || changed
    }

    fn rename_cell(&mut self, from: &str, to: &str, what: What<'_>, shapes: &Shapes) -> bool {
        match &mut self.then {
            LineTime::Cell(lookup) => lookup.rename(from, to, what, shapes),
            _ => false,
        }
    }

    /// The time it gives by itself, `None` for the Station's own or a table's.
    pub fn time(&self) -> Option<SimTime> {
        match &self.then {
            LineTime::Fixed(time, _) => Some(*time),
            _ => None,
        }
    }

    /// The table's cell its time is in, if it is in one.
    pub fn cell(&self) -> Option<&Lookup> {
        match &self.then {
            LineTime::Cell(lookup) => Some(lookup),
            _ => None,
        }
    }
}

// ---------- Against the model ----------

/// What an instance's rules are checked and built against.
struct Context<'m, 'f> {
    model: &'m Model,
    facts: &'f Facts<'m>,
    /// What the run has, once it is built.
    built: Option<&'f Built<'f>>,
    /// The instance deciding, by its place.
    index: usize,
    /// Its successors' names, in exit order.
    successors: Vec<&'m str>,
}

impl<'m, 'f> Context<'m, 'f> {
    fn new(facts: &'f Facts<'m>, index: usize, successors: Vec<&'m str>, built: Option<&'f Built<'f>>) -> Context<'m, 'f> {
        Context { model: facts.model, facts, built, index, successors }
    }

    fn table(&self) -> &crate::AttributeTable {
        self.facts.attributes()
    }

    /// The object an attribute of the user's own is read of, `this` for the one deciding.
    fn object(&self, name: &str) -> Option<usize> {
        if name == "this" { Some(self.index) } else { self.facts.instance(name) }
    }

    /// A table's cell as the run reads it, and its type. The number of a run that isn't built is 0.
    fn cell(&self, lookup: &Lookup) -> Result<(Operand, crate::Type), String> {
        let found = self.facts.find(lookup, self.index)?;
        if matches!(found.kind, crate::Type::Table | crate::Type::List(_)) {
            return Err(format!("`{}` is {}: read a cell of it with another pair of brackets", lookup.text(), crate::types::with_article(&found.kind)));
        }
        Ok((Operand::Cell(self.built.map_or(0, |built| self.facts.build(&found, built))), found.kind))
    }

    /// The attribute `<object>.<name>` of the user's own as the run reads it, and its type: the
    /// MU's for `mu`.
    fn own(&self, object: &str, name: &str) -> Result<(Operand, crate::Type), String> {
        let table = self.table();
        if object == "mu" {
            let declared = table.id(name).zip(table.kind(name)).filter(|_| self.model.mus_have(name));
            return match declared {
                Some((id, kind)) => Ok((Operand::Mu(id), kind.clone())),
                None if matches!(name, "class" | "step" | "orientation") => Err(format!("`{name}` is read without `mu.`: `{name} = …`")),
                None => {
                    let guess = crate::suggest::did_you_mean(name, table.names.iter().map(String::as_str).filter(|name| self.model.mus_have(name)));
                    Err(format!("no MU class has an attribute `{name}`{guess}"))
                }
            };
        }
        let index = self.object(object).ok_or_else(|| format!("there is no instance `{object}`"))?;
        let resolved = self.model.resolve(index).ok_or_else(|| format!("`{object}` has a class that isn't sound"))?;
        match (resolved.own(name), table.id(name)) {
            (Some(own), Some(id)) => Ok((Operand::Object { object: index as u32, attribute: id }, own.kind.clone())),
            _ => {
                let figures: Vec<&str> = Figure::ALL.into_iter().filter(|figure| crate::expect::has_figure(resolved.built_in, *figure)).map(Figure::name).collect();
                let guess = crate::suggest::did_you_mean(name, resolved.own.iter().map(|own| own.name.as_str()).chain(figures.iter().copied()));
                let message = format!("`{}` has no attribute of its own `{name}`{guess}: a class declares one in `own_attributes`", self.model.instances[index].name);
                Err(message)
            }
        }
    }

    /// What the attribute `named`, of `kind`, is compared with in a line: another attribute, a
    /// figure, or a value of its type.
    fn compared(&self, named: &str, kind: &crate::Type, comparison: Comparison, value: &str) -> Result<Operand, String> {
        if let Some(Ok(lookup)) = Lookup::parse(value).filter(|_| *kind != crate::Type::String || self.facts.is_lookup(value, self.index)) {
            let (operand, other) = self.cell(&lookup)?;
            ordered(named, kind, comparison)?;
            if !comparable(kind, &other) {
                return Err(format!("`{named}` is {} and `{}` is {}: a line compares values of one type", crate::types::with_article(kind), lookup.text(), crate::types::with_article(&other)));
            }
            return Ok(operand);
        }
        if let Some((object, name)) = own_read(value).filter(|(object, _)| *object == "mu" || self.object(object).is_some()) {
            let (operand, other) = self.own(object, name)?;
            ordered(named, kind, comparison)?;
            if !comparable(kind, &other) {
                return Err(format!("`{named}` is {} and `{object}.{name}` is {}: a line compares values of one type", crate::types::with_article(kind), crate::types::with_article(&other)));
            }
            return Ok(operand);
        }
        if let Some(named_figure) = reading(value).ok().filter(|(_, rest)| rest.trim().is_empty()).map(|(named, _)| named) {
            fits_figure(named, kind, named_figure.figure)?;
            return Ok(Operand::Figure(self.reading(&named_figure)?));
        }
        let this = matches!(kind, crate::Type::Object(_)) && value == "this";
        let value = if this { &self.model.instances[self.index].name } else { value };
        Ok(Operand::Number(self.model.value_compared(named, kind, comparison, value, self.table())?))
    }

    fn instance(&self, name: &str) -> Result<usize, String> {
        let index = self.object(name).ok_or_else(|| format!("there is no instance `{name}`"))?;
        if index == self.index {
            return Err(format!("`{name}` is the object deciding: a rule reads other objects' figures"));
        }
        Ok(index)
    }

    fn reading(&self, named: &Named) -> Result<Reading, String> {
        let index = self.instance(&named.name)?;
        let built_in = self.model.resolve(index).map_or("Station", |resolved| resolved.built_in);
        if !crate::expect::has_figure(built_in, named.figure) {
            return Err(format!("{} {built_in} has no `{}`", crate::article(built_in), named.figure.name()));
        }
        Ok(Reading { object: index as u32, figure: named.figure, scope: rule_scope(named.scope) })
    }

    fn exit(&self, name: &str) -> Result<usize, String> {
        self.successors.iter().position(|successor| *successor == name).ok_or_else(|| {
            let its = if self.successors.is_empty() { "it has none".to_string() } else { format!("they are {}", self.successors.join(", ")) };
            format!("`{name}` isn't one of the successors: {its}")
        })
    }

    fn exits(&self, names: &[String]) -> Result<Vec<usize>, String> {
        names.iter().map(|name| self.exit(name)).collect()
    }
}

/// Whether values of two types can be compared: of one type, or an Int with a Float.
pub(crate) fn comparable(one: &crate::Type, other: &crate::Type) -> bool {
    use crate::Type;
    let number = |kind: &Type| matches!(kind, Type::Int | Type::Float);
    (number(one) && number(other)) || matches!((one, other), (Type::Object(_), Type::Object(_))) || crate::carrying::same_type(one, other)
}

/// Whether the attribute `named`, of `kind`, can be compared with `figure`, or why not: a share
/// with a Share, a count or a rate with a number.
fn fits_figure(named: &str, kind: &crate::Type, figure: Figure) -> Result<(), String> {
    use crate::Type;
    use crabsim::figures::Unit;
    match (figure.unit(), kind) {
        (Unit::Share, Type::Share) | (Unit::Count | Unit::Mus | Unit::PerHour, Type::Int | Type::Float) => Ok(()),
        (Unit::Time, Type::Time) => Err(format!("a line can't compare `{}` with a Time attribute yet: write the time in the line in place of `{named}`", figure.name())),
        _ => Err(format!("`{}` and `{named}`, which is {}, aren't in the same unit", figure.name(), crate::types::with_article(kind))),
    }
}

fn rule_scope(scope: Scope) -> RuleScope {
    match scope {
        Scope::Now | Scope::Always => RuleScope::Now,
        Scope::SinceStart => RuleScope::SinceStart,
        Scope::Last(length) => RuleScope::Last(length),
    }
}

pub(crate) fn compare(comparison: Comparison) -> Compare {
    match comparison {
        Comparison::AtLeast => Compare::AtLeast,
        Comparison::AtMost => Compare::AtMost,
        Comparison::Above => Compare::Above,
        Comparison::Below => Compare::Below,
        Comparison::Equal => Compare::Equal,
        Comparison::NotEqual => Compare::NotEqual,
        Comparison::In | Comparison::NotIn => unreachable!("a rule's line never compares with `in`"),
    }
}

pub(crate) fn state_name(state: State) -> Option<StateName> {
    Some(match state {
        State::Busy | State::Holding => StateName::Busy,
        State::Blocked => StateName::Blocked,
        State::Idle => StateName::Idle,
        State::Receiving => StateName::Receiving,
        State::Loading => StateName::Loading,
        State::Unloading => StateName::Unloading,
        State::WaitingForParts => StateName::WaitingForParts,
        State::Failed | State::Stopped => StateName::Failed,
        State::Paused => StateName::Paused,
    })
}

/// What a line needs from the model as it is built: MU classes' kinds and destinations' ids.
pub(crate) struct Ids<'a> {
    pub kinds: &'a HashMap<String, Vec<MuKindId>>,
    pub destinations: &'a HashMap<&'a str, DestinationId>,
}

/// A line's conditions for the instance `context` names, by id, or why they don't fit the model.
/// With `ids`, ready to run; without, only checked. `times` for a process time's line, which
/// reads the MU's step but not its destination.
fn resolve_when(when: &[Vec<Cond>], context: &Context<'_, '_>, ids: Option<&Ids<'_>>, times: bool) -> Result<Vec<Vec<Condition>>, String> {
    let mut resolved = Vec::new();
    for group in when {
        let mut conditions = Vec::new();
        for condition in group {
            conditions.push(match condition {
                Cond::Class { names, equal } => {
                    for name in names {
                        if !context.model.is_mu_class(name) {
                            return Err(format!("`{name}` isn't an MU class"));
                        }
                    }
                    let kinds = ids.map_or_else(Vec::new, |ids| names.iter().flat_map(|name| ids.kinds.get(name).cloned().unwrap_or_default()).collect());
                    Condition::Class { kinds, equal: *equal }
                }
                Cond::Destination { .. } if times => {
                    return Err("a process time reads where the MU is in its work plan as `step = …`, not its destination".into());
                }
                Cond::Destination { name, equal } => {
                    if context.model.destination_members(name).is_none() || context.model.is_mu_class(name) {
                        return Err(format!("`{name}` isn't a destination: an instance or a class of objects"));
                    }
                    // A destination no plan, detour or exit names is no MU's next one.
                    match ids.and_then(|ids| ids.destinations.get(name.as_str()).copied()) {
                        Some(destination) => Condition::Destination { destination, equal: *equal },
                        None => Condition::Class { kinds: Vec::new(), equal: *equal },
                    }
                }
                Cond::Step { names, equal } => {
                    for name in names {
                        context.model.step_name(name)?;
                    }
                    let destinations = ids.map_or_else(Vec::new, |ids| context.model.step_destinations(names, ids.destinations));
                    Condition::Step { destinations, equal: *equal }
                }
                Cond::Orientation { crosswise, equal } => Condition::Orientation { crosswise: crosswise == equal },
                Cond::Attribute { name, comparison, value } => {
                    let (left, kind) = context.own("mu", name)?;
                    match (left, context.compared(&format!("mu.{name}"), &kind, *comparison, value)?) {
                        (Operand::Mu(attribute), Operand::Number(value)) => Condition::Attribute { attribute, compare: compare(*comparison), value },
                        (left, right) => Condition::Values { left, compare: compare(*comparison), right },
                    }
                }
                Cond::Own { object, name, comparison, value } => {
                    let (left, kind) = context.own(object, name)?;
                    Condition::Values { left, compare: compare(*comparison), right: context.compared(&format!("{object}.{name}"), &kind, *comparison, value)? }
                }
                Cond::Cell { lookup, comparison, value } => {
                    let (left, kind) = context.cell(lookup)?;
                    Condition::Values { left, compare: compare(*comparison), right: context.compared(&lookup.text(), &kind, *comparison, value)? }
                }
                Cond::Load { class, comparison, count } => {
                    let kinds = match class {
                        None => Vec::new(),
                        Some(class) if !context.model.is_mu_class(class) => return Err(format!("`{class}` isn't an MU class")),
                        // A class without MUs in the model stands for no kind at all.
                        Some(class) => ids.map_or_else(Vec::new, |ids| ids.kinds.get(class).cloned().unwrap_or_else(|| vec![MuKindId::MAX])),
                    };
                    Condition::Load { kinds, compare: compare(*comparison), value: f64::from(*count) }
                }
                Cond::TimeOfDay { comparison, time } => Condition::TimeOfDay { compare: compare(*comparison), time: *time },
                Cond::Compare { left, comparison, right: Against::Value(Target::State(state)) } => {
                    let reading = context.reading(left)?;
                    let built_in = context.model.resolve(reading.object as usize).map_or("Station", |resolved| resolved.built_in);
                    if !State::of(built_in).contains(state) {
                        return Err(format!("{} {built_in} is never {}", crate::article(built_in), state.never()));
                    }
                    Condition::State { object: reading.object, state: state_name(*state).expect("every state has a name"), equal: *comparison == Comparison::Equal }
                }
                Cond::Compare { left, comparison, right } => Condition::Compare {
                    left: context.reading(left)?,
                    compare: compare(*comparison),
                    right: match right {
                        Against::Value(Target::Number { value, .. }) => Operand::Number(*value),
                        Against::Value(Target::State(_) | Target::Names(_) | Target::Needed(_) | Target::Typed(_) | Target::Own(_)) => unreachable!("a state is handled above, and a rule compares no names"),
                        Against::Figure(named) => Operand::Figure(context.reading(named)?),
                        Against::Own { object, name } => {
                            let (operand, kind) = context.own(object, name)?;
                            fits_figure(&format!("{object}.{name}"), &kind, left.figure)?;
                            operand
                        }
                        Against::Cell(lookup) => {
                            let (operand, kind) = context.cell(lookup)?;
                            fits_figure(&lookup.text(), &kind, left.figure)?;
                            operand
                        }
                    },
                },
            });
        }
        resolved.push(conditions);
    }
    Ok(resolved)
}

/// Whether conditions hold for every MU of the class, whatever else it is: `None` where that
/// depends on more than its class.
fn class_holds(when: &[Vec<Cond>], class: &str, model: &Model) -> Option<bool> {
    let holds = |condition: &Cond| match condition {
        Cond::Class { names, equal } => Some(names.iter().any(|name| model.is_of_class(class, name)) == *equal),
        _ => None,
    };
    // All of a group, any of the groups.
    let group = |group: &Vec<Cond>| {
        let held: Vec<Option<bool>> = group.iter().map(holds).collect();
        if held.contains(&Some(false)) { Some(false) } else if held.contains(&None) { None } else { Some(true) }
    };
    let held: Vec<Option<bool>> = when.iter().map(group).collect();
    if when.is_empty() || held.contains(&Some(true)) { Some(true) } else if held.contains(&None) { None } else { Some(false) }
}

/// The messages of the cells missing that surely are read, or of those that only may be.
fn told(missing: Vec<Missing>, surely: bool) -> Vec<String> {
    missing.into_iter().filter(|missing| missing.surely == surely).map(|missing| missing.message).collect()
}

impl Context<'_, '_> {
    /// The cells conditions read that aren't there or are empty: with `surely` those the model alone
    /// names, else those only MUs of some class find so.
    fn missing_in(&self, when: &[Vec<Cond>], surely: bool) -> Vec<String> {
        let mut missing = Vec::new();
        let mut look = |lookup: &Lookup| {
            // A line that can't be read is told as such.
            let Ok(found) = self.facts.find(lookup, self.index) else { return };
            // Whether an MU comes as far as this condition depends on those before it.
            let arriving: Vec<_> = self.facts.arriving(self.index).iter().map(|arriving| crate::lookup::Arriving { surely: false, ..arriving.clone() }).collect();
            missing.extend(told(self.facts.missing(lookup, &found, &arriving), surely));
        };
        for condition in when.iter().flatten() {
            if let Cond::Attribute { value, .. } | Cond::Own { value, .. } | Cond::Cell { value, .. } = condition
                && let Some(Ok(lookup)) = Lookup::parse(value)
            {
                look(&lookup);
            }
            if let Cond::Cell { lookup, .. } | Cond::Compare { right: Against::Cell(lookup), .. } = condition {
                look(lookup);
            }
        }
        missing
    }
}

impl Line {
    /// The line for the instance `context` names, by id, or why it doesn't fit the model. With
    /// `ids`, ready to run; without, only checked.
    fn resolve(&self, context: &Context<'_, '_>, default: &DistributionStrategy, ids: Option<&Ids<'_>>) -> Result<RuleLine, String> {
        let when = resolve_when(&self.when, context, ids, false)?;
        let then = match &self.then {
            Act::To(name) => Action::To(context.exit(name)?),
            Act::Best { figure, scope, of, largest, wait, .. } => {
                let among = context.exits(of)?;
                let exits: Vec<usize> = if among.is_empty() { (0..context.successors.len()).collect() } else { among.clone() };
                for exit in exits {
                    let index = context.model.instances.iter().position(|instance| instance.name == context.successors[exit]).expect("a successor is an instance");
                    let built_in = context.model.resolve(index).map_or("Station", |resolved| resolved.built_in);
                    if !crate::expect::has_figure(built_in, *figure) {
                        return Err(format!("the successor `{}` is {} {built_in}, which has no `{}`", context.successors[exit], crate::article(built_in), figure.name()));
                    }
                }
                Action::Best { figure: *figure, scope: rule_scope(*scope), largest: *largest, among, wait: *wait }
            }
            Act::RoundRobin { among } => Action::RoundRobin { among: context.exits(among)? },
            Act::Weighted { among } => {
                if !matches!(default, DistributionStrategy::Weighted(_)) {
                    return Err("`weighted among` ranks by the object's own weighted strategy: make its `default` {\"weighted\": …}".into());
                }
                Action::Weighted { among: context.exits(among)? }
            }
            Act::Default => Action::Default,
        };
        Ok(RuleLine { when, then })
    }
}

impl Model {
    /// The value a line compares the attribute `named` with, `mu.variant` or `entering_mu.variant`
    /// as it reads it, as the run holds it: a value of its type `kind`, a text it can hold, an
    /// object the model has, `none` for no object. Or why it isn't one.
    pub(crate) fn value_compared(&self, named: &str, kind: &crate::Type, comparison: Comparison, value: &str, table: &crate::AttributeTable) -> Result<f64, String> {
        use crate::{OwnValue, Type};
        ordered(named, kind, comparison)?;
        let problem = match kind {
            Type::Object(_) if value == "none" && !self.instances.iter().any(|instance| instance.name == value) => return Ok(-1.0),
            Type::Object(_) => self.unfit_value(&OwnValue::Text(value.to_string()), kind),
            // A cell's text: whatever a column holds.
            Type::String if named.ends_with(']') => None,
            Type::Enum(_) if named.ends_with(']') => self.unfit_value(&OwnValue::Text(value.to_string()), kind),
            Type::String | Type::Enum(_) => self.text_problem(named.rsplit_once('.').map_or(named, |(_, name)| name), kind, value),
            _ => None,
        };
        match problem {
            Some(problem) => Err(problem),
            None => attribute_value(named, kind, comparison, value, table),
        }
    }

    /// Every instance's rules that don't fit the model, pointing at the line where it is set: on
    /// the instance, or in the class it inherits it from, naming the instance.
    pub(crate) fn rule_problems<'m>(&'m self, facts: &Facts<'m>) -> Vec<Problem> {
        let mut problems = Vec::new();
        for index in 0..self.instances.len() {
            let Some(resolved) = self.resolve(index) else { continue };
            let Some(DistributionStrategy::Rules(rules)) = &resolved.attributes.distribution else { continue };
            let name = &self.instances[index].name;
            let at = match resolved.origin(crate::Attribute::Distribution) {
                Origin::Class(class) => match self.classes.iter().position(|found| &found.name == class) {
                    Some(place) => format!("/classes/{place}/attributes/distribution/rules"),
                    None => continue,
                },
                _ => format!("/instances/{index}/attributes/distribution/rules"),
            };
            let context = Context::new(facts, index, self.successors(name), None);
            for (place, text) in rules.lines.iter().enumerate() {
                // A line that doesn't read is a problem where it is read.
                let Ok(line) = Line::parse(text) else { continue };
                let wrong = line.resolve(&context, &rules.default, None).err().into_iter().chain(context.missing_in(&line.when, true));
                for message in wrong {
                    let message = if at.starts_with("/classes") { format!("for its instance `{name}`: {message}") } else { message };
                    problems.push(Problem { pointer: format!("{at}/{place}"), name: Some(name.clone()), message });
                }
            }
        }
        problems
    }

    /// Every Station's process time by MU that doesn't fit the model, pointing at the line where it
    /// is set, as `rule_problems` does. With `surely` false, instead every cell of a table a line may
    /// read that isn't there or is empty, which only ends a run when an MU comes that it is for.
    pub(crate) fn time_rule_problems<'m>(&'m self, facts: &Facts<'m>, surely: bool) -> Vec<Problem> {
        let mut problems = Vec::new();
        for index in 0..self.instances.len() {
            let Some(resolved) = self.resolve(index) else { continue };
            let Some(lines) = &resolved.attributes.process_time_rules else { continue };
            let name = &self.instances[index].name;
            let its = resolved.attributes.process_time_table().is_some();
            let below = |place: usize| if its { "table".to_string() } else { format!("rules/{place}") };
            let at = match resolved.origin(crate::Attribute::ProcessTime) {
                Origin::Class(class) => match self.classes.iter().position(|found| &found.name == class) {
                    Some(place) => format!("/classes/{place}/attributes/process_time"),
                    None => continue,
                },
                _ => format!("/instances/{index}/attributes/process_time"),
            };
            let context = Context::new(facts, index, Vec::new(), None);
            let mut tell = |place: usize, message: String| {
                let message = if at.starts_with("/classes") { format!("for its instance `{name}`: {message}") } else { message };
                problems.push(Problem { pointer: format!("{at}/{}", below(place)), name: Some(name.clone()), message });
            };
            // Which MU classes come as far as the line, and whether they surely do.
            let mut arriving = facts.arriving(index).to_vec();
            for (place, text) in lines.iter().enumerate() {
                let Ok(line) = TimeLine::parse(text) else {
                    // Nobody knows which MUs a line with a mistake lets by.
                    arriving.iter_mut().for_each(|arriving| arriving.surely = false);
                    continue;
                };
                let wrong = resolve_when(&line.when, &context, None, true).map(drop).and_then(|()| match line.cell() {
                    None => Ok(None),
                    Some(lookup) => {
                        let found = facts.find(lookup, index)?;
                        match found.kind {
                            crate::Type::Time => Ok(Some((lookup, found))),
                            kind => Err(format!("`{}` is {}, and a process time is a Time", lookup.text(), crate::types::with_article(&kind))),
                        }
                    }
                });
                match wrong {
                    Err(message) => {
                        arriving.iter_mut().for_each(|arriving| arriving.surely = false);
                        if surely {
                            tell(place, message);
                        }
                    }
                    Ok(found) => {
                        context.missing_in(&line.when, surely).into_iter().for_each(|message| tell(place, message));
                        let holds = |class: &str| class_holds(&line.when, class, self);
                        if let Some((lookup, found)) = found {
                            let read: Vec<_> = arriving.iter().filter(|arriving| holds(&arriving.class) != Some(false)).map(|arriving| crate::lookup::Arriving { surely: arriving.surely && holds(&arriving.class) == Some(true), ..arriving.clone() }).collect();
                            told(facts.missing(lookup, &found, &read), surely).into_iter().for_each(|message| tell(place, message));
                        }
                        arriving.retain(|arriving| holds(&arriving.class) != Some(true));
                        arriving.iter_mut().for_each(|arriving| arriving.surely &= holds(&arriving.class) == Some(false));
                    }
                }
            }
        }
        problems
    }

    /// Every cell of a table a line of an object's distribution may read that isn't there or is empty,
    /// which only ends a run when an MU comes that it is for.
    pub(crate) fn cells_rules_may_miss<'m>(&'m self, facts: &Facts<'m>) -> Vec<Problem> {
        let mut problems = Vec::new();
        for index in 0..self.instances.len() {
            let Some(resolved) = self.resolve(index) else { continue };
            let Some(DistributionStrategy::Rules(rules)) = &resolved.attributes.distribution else { continue };
            let context = Context::new(facts, index, Vec::new(), None);
            for text in &rules.lines {
                let Ok(line) = Line::parse(text) else { continue };
                for message in context.missing_in(&line.when, false) {
                    problems.push(Problem { pointer: format!("/instances/{index}"), name: Some(self.instances[index].name.clone()), message: format!("its line `{text}`: {message}") });
                }
            }
        }
        problems
    }

    /// A Station's process time by MU ready to run, for a valid model.
    pub(crate) fn time_rules_of<'m>(&'m self, index: usize, lines: &[String], ids: &Ids<'_>, facts: &Facts<'m>, built: &Built<'_>) -> TimeRules {
        let context = Context::new(facts, index, Vec::new(), Some(built));
        let read = |line: TimeLine| {
            let when = resolve_when(&line.when, &context, Some(ids), true).ok()?;
            let then = match &line.then {
                LineTime::Own => None,
                LineTime::Fixed(time, _) => Some((*time).into()),
                LineTime::Cell(lookup) => Some(crabsim::rules::LineTime::Cell(facts.build(&facts.find(lookup, index).ok()?, built))),
            };
            Some(crabsim::rules::TimeLine { when, then })
        };
        TimeRules { lines: lines.iter().filter_map(|text| TimeLine::parse(text).ok()).filter_map(read).collect() }
    }

    /// Whether `name` is something a step can name: an instance, also one with an MU class's name, as a
    /// work plan's step names it, or a class of objects.
    pub(crate) fn step_name(&self, name: &str) -> Result<(), String> {
        if self.destination_members(name).is_none() {
            return Err(format!("`{name}` isn't a class of objects or an instance, which a step names"));
        }
        Ok(())
    }

    /// Every destination a step can be on that one of `names` stands for: the destination named
    /// so, and for a class, every class derived from it and every instance of it or of them. A
    /// listed instance stands for itself alone (ADR 0026).
    pub(crate) fn step_destinations(&self, names: &[String], destinations: &HashMap<&str, DestinationId>) -> Vec<DestinationId> {
        let mut found: Vec<DestinationId> = destinations.iter().filter(|(destination, _)| names.iter().any(|name| self.step_covers(name, destination))).map(|(_, id)| *id).collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Whether a step naming `destination` is one `name` stands for.
    pub fn step_covers(&self, name: &str, destination: &str) -> bool {
        if name == destination {
            return true;
        }
        if self.instances.iter().any(|instance| instance.name == name) {
            return false;
        }
        match self.instances.iter().find(|instance| instance.name == destination) {
            Some(instance) => instance.class == name || self.is_of_class(&instance.class, name),
            None => self.is_of_class(destination, name),
        }
    }

    /// An instance's rules ready to run, for a valid model.
    pub(crate) fn rules_of<'m>(&'m self, index: usize, rules: &RuleDistribution, ids: &Ids<'_>, facts: &Facts<'m>, built: &Built<'_>) -> Rules {
        let name = &self.instances[index].name;
        let context = Context::new(facts, index, self.successors(name), Some(built));
        let lines = rules.lines.iter().filter_map(|text| Line::parse(text).ok()).filter_map(|line| line.resolve(&context, &rules.default, Some(ids)).ok()).collect();
        Rules { lines }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_and_writes_back_in_its_canonical_form() {
        for (typed, canonical) in [
            (
                "when class = Frame then smallest working_share last 30min of Line A, Line B",
                "when class = Frame then smallest working_share last 30min of Line A, Line B among those free",
            ),
            ("when time of day >= 22:00 or time of day < 6:00 then to Night shift", "when time of day >= 22:00 or time of day < 06:00 then to Night shift"),
            ("when Buffer 1.mus now >= 10 and destination != Rework then largest idle_share since start and wait", "when Buffer 1.mus now >= 10 and destination != Rework then largest idle_share since start and wait"),
            ("when Line A.working_share last 1h < Line B.working_share last 1h then to Line A", "when Line A.working_share last 1h < Line B.working_share last 1h then to Line A"),
            ("when Mill.state now != failed then round robin among Mill, Saw", "when Mill.state now != failed then round robin among Mill, Saw"),
            ("when class != Frame, Panel then weighted among A, B", "when class != Frame, Panel then weighted among A, B"),
            ("when orientation = crosswise then to Turner", "when orientation = crosswise then to Turner"),
            ("when orientation!=lengthwise and class = Frame then to Turner", "when orientation != lengthwise and class = Frame then to Turner"),
            ("when this.tool_wear>=80% then to Repair", "when this.tool_wear >= 80% then to Repair"),
            ("when mu.weight > this.limit and Line A.partner = this then to A", "when mu.weight > this.limit and Line A.partner = this then to A"),
            ("when Mill.mus now >= Mill.reorder_at then to A", "when Mill.mus now >= Mill.reorder_at then to A"),
            ("otherwise default", "otherwise default"),
            ("otherwise round robin", "otherwise round robin"),
            ("when Mill.working_share last 300 >= 50% then to A", "when Mill.working_share last 300s >= 50% then to A"),
            ("when Mill.working_share last 1d >= 50% then to A", "when Mill.working_share last 1d >= 50% then to A"),
        ] {
            let line = Line::parse(typed).unwrap_or_else(|error| panic!("{typed}: {error}"));
            assert_eq!(line.text(), canonical);
            assert_eq!(Line::parse(canonical).unwrap(), line);
        }
        let line = Line::parse("when class = Frame and time of day < 12:00 or destination = Paint then to A").unwrap();
        assert_eq!(line.when.len(), 2, "and binds first");
        assert_eq!(line.when[0].len(), 2);
    }

    #[test]
    fn a_line_that_doesnt_read_says_why() {
        for (typed, part) in [
            ("class = Frame then to A", "write a rule as"),
            ("when class = Frame to A", "followed by ` then"),
            ("when class > Frame then to A", "= or !="),
            ("when time of day >= 25:00 then to A", "hours and minutes"),
            ("when orientation = sideways then to A", "`lengthwise` or `crosswise`"),
            ("when orientation in crosswise then to A", "= or !="),
            ("when Mill.working_share always >= 50% then to A", "`always` is for expectations"),
            ("when Mill.working_share since start >= 50 then to A", "percentage"),
            ("when Mill.median_mus since start >= 3 then to A", "can't read"),
            ("when Mill.working_share since start >= Mill.mus now then to A", "same unit"),
            ("when this.tool_wear then to A", "a comparison comes after `this.tool_wear`"),
            ("when this.tool_wear >= then to A", "compares with nothing"),
            ("otherwise smallest state now", "no smallest"),
            ("otherwise to", "isn't an action"),
            ("otherwise shortest mus now", "isn't an action"),
        ] {
            let error = Line::parse(typed).expect_err(typed);
            assert!(error.contains(part), "{typed}: {error}");
        }
    }

    #[test]
    fn a_rename_reaches_every_name_of_its_kind() {
        let line = Line::parse("when class = Frame and Line A.working_share last 30min < 80% and destination = Line A then smallest mus now of Line A, Line B among those free").unwrap();
        let renamed = line.renamed("Line A", "Line 1", false).unwrap().text();
        assert_eq!(renamed, "when class = Frame and Line 1.working_share last 30min < 80% and destination = Line 1 then smallest mus now of Line 1, Line B among those free");
        assert_eq!(line.renamed("Frame", "Big frame", true).unwrap().text().split(" and ").next().unwrap(), "when class = Big frame");
        assert!(line.renamed("Saw", "Saw 2", false).is_none());
        let line = Line::parse("when Mill.limit < 3 or mu.weight > Mill.limit or mu.parts >= Mill.mus now or Saw.mus now > Mill.limit then default").unwrap();
        assert_eq!(line.renamed("Mill", "Mill 2", false).unwrap().text(), "when Mill 2.limit < 3 or mu.weight > Mill 2.limit or mu.parts >= Mill 2.mus now or Saw.mus now > Mill 2.limit then default");
    }
}
