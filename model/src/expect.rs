//! Expectations (ADR 0030): checks of a model that crabsim judges on its own, each one line of
//! text in a fixed form, such as `every Press.working_share since start >= 60%` or
//! `Buffer X.mus always <= 20`, kept in the model file's top-level `expectations`.
//!
//! A line names its subject (an instance, a class with `every` or `mean`, or `model`), a figure of
//! the vocabulary (`crabsim::figures`), the time scope it is read over, a comparison and a value
//! with an explicit unit. This module parses and writes lines, checks them against a model, reads
//! their values from a run's states and judges them over the observations of an experiment.

use crate::{Model, Problem, State};
use crabsim::figures::{state_name, Figure, Scope, Subject as FigureSubject, Unit};
use crabsim::time::{format_time, format_time_exact};
use crabsim::{ModelDescription, ObjectKind, OccurrenceKind, OccurrenceType, Recording, RunState, SimTime};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;

/// One expectation, as a model file holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Expectation {
    /// Unique among the model's expectations, such as `presses-busy`: how requests, verdicts
    /// and people refer to it.
    pub id: String,
    /// The check as one line, such as `every Press.working_share since start >= 60%`. Saved in its
    /// canonical form once it parses.
    pub text: String,
    /// The scenarios it counts in, by name, at least one (ADR 0043).
    pub scenarios: Vec<String>,
    /// What it takes for granted, such as "two shifts a day".
    pub assumptions: Option<String>,
    /// Where it comes from: a SysML element, a document or a person.
    pub source: Option<String>,
    /// As an agreed line, the request it came from, or none for the user's own. A draft names
    /// none: its request holds it.
    pub request: Option<String>,
    /// The stage it belonged to and how it was checked there, for a draft of a request answered
    /// before models had scenarios, whose drafts stay as written, as its record.
    pub in_stage: Option<crate::InStage>,
}

impl Expectation {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Expectation {
        Expectation {
            id: id.into(),
            text: text.into(),
            scenarios: Vec::new(),
            assumptions: None,
            source: None,
            request: None,
            in_stage: None,
        }
    }
}

/// How a line takes its subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Aggregate {
    /// One instance, or the model.
    One,
    /// Each instance of a class, every one of which must meet it.
    Every,
    /// The mean over a class's instances.
    Mean,
}

/// What a line is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckSubject {
    /// An instance, by its name; with `every` or `mean`, a class.
    Named(String),
    /// The model as a whole.
    Model,
}

/// How a line compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub enum Comparison {
    #[serde(rename = ">=")]
    AtLeast,
    #[serde(rename = "<=")]
    AtMost,
    #[serde(rename = ">")]
    Above,
    #[serde(rename = "<")]
    Below,
    #[serde(rename = "=")]
    Equal,
    #[serde(rename = "!=")]
    NotEqual,
    /// Each MU entering is one of the listed classes or steps (ADR 0030).
    #[serde(rename = "in")]
    In,
    /// No MU entering is one of them.
    #[serde(rename = "not in")]
    NotIn,
}

impl Comparison {
    /// The comparisons of a number, in the order a line is read for them.
    const ALL: [Comparison; 6] = [Comparison::AtLeast, Comparison::AtMost, Comparison::NotEqual, Comparison::Above, Comparison::Below, Comparison::Equal];

    pub fn written(self) -> &'static str {
        match self {
            Comparison::AtLeast => ">=",
            Comparison::AtMost => "<=",
            Comparison::Above => ">",
            Comparison::Below => "<",
            Comparison::Equal => "=",
            Comparison::NotEqual => "!=",
            Comparison::In => "in",
            Comparison::NotIn => "not in",
        }
    }

    /// Whether `value` meets it against `limit`. For `in` and `not in`, the value is how many MUs
    /// broke it, and the limit none.
    pub fn holds(self, value: f64, limit: f64) -> bool {
        match self {
            Comparison::AtLeast => value >= limit,
            Comparison::AtMost => value <= limit,
            Comparison::Above => value > limit,
            Comparison::Below => value < limit,
            Comparison::Equal => value == limit,
            Comparison::NotEqual => value != limit,
            Comparison::In | Comparison::NotIn => value <= limit,
        }
    }

    /// An upper limit, which the most a figure reached is compared with: the MUs that broke an
    /// `in` or `not in` are too.
    fn upper(self) -> bool {
        matches!(self, Comparison::AtMost | Comparison::Below | Comparison::In | Comparison::NotIn)
    }

    /// A limit on which MUs an object takes.
    pub fn of_names(self) -> bool {
        matches!(self, Comparison::In | Comparison::NotIn)
    }
}

/// The value a line compares with.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A number in the figure's own unit (a share from 0 to 1, MUs an hour, seconds, a count), and
    /// how the line writes it, such as `60%`.
    Number { value: f64, written: String },
    /// A state's name.
    State(State),
    /// Classes or instances, for `in` and `not in`: MU classes for `class`, classes of objects
    /// and instances for `step`.
    Names(Vec<String>),
    /// For a "needed" line (spec issue 255), the rate and mix the Stations of its class are
    /// sized for: `needed for 60/h, 30% Frame`.
    Needed(crate::needed::Needed),
    /// Each entering MU's attribute or load is compared with this value, as the line writes it
    /// (ADR 0036): its type is the attribute's, which only the model knows, so `Model` reads it.
    Typed(String),
    /// For an object's own attribute (ADR 0044), what `Typed` is once bound to its model.
    Own(OwnTarget),
}

/// The value an object's own attribute (ADR 0044) is compared with, read by the attribute's type.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnTarget {
    pub attribute: crabsim::AttributeId,
    pub kind: crate::Type,
    /// As figures are judged: a time in seconds, a text or an object as the run holds it.
    pub value: f64,
    /// How the line writes it.
    pub written: String,
}

impl OwnTarget {
    /// Whether its type has no order, such as an enum: a value is then this one or not, as a state
    /// is, 1 or 0.
    pub fn is_one_of(&self) -> bool {
        matches!(self.kind, crate::Type::Bool | crate::Type::String | crate::Type::Enum(_) | crate::Type::Object(_))
    }

    /// A value the run holds, as it is judged.
    fn judged(&self, held: f64) -> f64 {
        match self.kind {
            _ if self.is_one_of() => f64::from(u8::from(held == self.value)),
            crate::Type::Time => held / 1000.0,
            _ => held,
        }
    }

    /// A judged value in words by the attribute's type, such as `62.5%`.
    fn written_value(&self, value: f64) -> String {
        match self.kind {
            crate::Type::Share => written(Unit::Share, value),
            crate::Type::Time => written(Unit::Time, value),
            _ => plain(crate_round(value)),
        }
    }
}

impl Target {
    fn written(&self) -> String {
        match self {
            Target::Number { written, .. } => written.clone(),
            Target::State(state) => state.name().to_string(),
            Target::Names(names) => names.join(", "),
            Target::Needed(needed) => needed.text(),
            Target::Typed(written) => written.clone(),
            Target::Own(own) => own.written.clone(),
        }
    }
}

/// How far from an `=` line's value a figure may lie, such as a reference figure's `± 3%`: in
/// the figure's own unit, or for a figure not counted in shares, a percentage of the value.
#[derive(Debug, Clone, PartialEq)]
pub struct Tolerance {
    /// In the figure's own unit, or as a share of the value when `relative`.
    pub amount: f64,
    /// A share of the value, such as `± 3%` on a rate, rather than an amount in its unit.
    pub relative: bool,
    /// How the line writes it, such as `3%` or `30s`.
    written: String,
}

impl Tolerance {
    /// How the line writes it, such as `3%`, without the `±`.
    pub fn written(&self) -> &str {
        &self.written
    }
}

/// A line, parsed.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub aggregate: Aggregate,
    pub subject: CheckSubject,
    pub figure: Figure,
    pub scope: Scope,
    /// How a `last` scope's length is written, such as `1h`.
    last_written: Option<String>,
    pub comparison: Comparison,
    pub target: Target,
    /// With `=`, how far from the value it may lie: a reference figure's tolerance (ADR 0030).
    pub tolerance: Option<Tolerance>,
    /// For each entering MU's attribute (`Figure::MuAttribute`) or an object's own
    /// (`Figure::OwnAttribute`), the attribute's name; for its
    /// load (`Figure::Load`), the MU class it counts, `None` for every MU on it (ADR 0036).
    pub read: Option<String>,
}

/// Why a line doesn't parse, and where, counting characters from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineError {
    pub at: usize,
    pub message: String,
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at character {}: {}", self.at, self.message)
    }
}

const FORM: &str = "write it as `[every|mean] <instance, class or model>.<figure> <now|since start|last <time>|always> <comparison> <value>`, such as `every Press.working_share since start >= 60%`, with `=` and a tolerance, such as `Drain.throughput_per_hour since start = 4100/d ± 3%`, or about each MU entering an object, such as `Weld 1.entering_mu.class = Frame`";

/// How a line about each MU entering an object is written (spec issue 172's PR 3).
const ENTERING_FORM: &str = "a line about each MU entering an object is `[every] <instance or class>.entering_mu.<class, step, orientation, lead_time_s, load[.<class>] or an attribute> <comparison> <value>`, with no scope word, such as `Weld 1.entering_mu.class = Frame`, `Press.entering_mu.class in Frame, Door`, `Mill.entering_mu.step != Deburr`, `Weld.entering_mu.orientation = lengthwise`, `Shipping.entering_mu.lead_time_s <= 1h`, `Disassembly.entering_mu.load.Part >= 2` or `Assembly.entering_mu.order >= 1`";

/// What names a line about each MU entering an object, after its subject.
const ENTERING: &str = ".entering_mu";

/// How an MU can lie as it enters an object (ADR 0034).
pub const ORIENTATIONS: [&str; 2] = ["lengthwise", "crosswise"];

/// The figures read of each MU as it enters an object.
const ENTERING_FIGURES: [Figure; 4] = [Figure::MuClass, Figure::Step, Figure::Orientation, Figure::LeadTime];

/// How a tolerance may be typed after an `=` line's value; the first is how it is written.
const PLUS_MINUS: [&str; 3] = ["±", "+/-", "+-"];

impl Check {
    /// Reads a line. Names aren't looked up: that's `Model::expectation_problems`.
    pub fn parse(text: &str) -> Result<Check, LineError> {
        let error = |at: usize, message: String| Err(LineError { at: at + 1, message });
        if let Some(rule) = crate::LayoutRule::parse(text) {
            return match rule {
                Ok(_) => error(0, "this is a layout rule, about the model itself: crabsim judges it without a run, so it counts in no scenario".into()),
                Err(wrong) => Err(wrong),
            };
        }
        // Characters, so a position counts as people do, whatever the letters.
        let chars: Vec<char> = text.chars().collect();
        let mut at = skip_spaces(&chars, 0);
        let word_end = |from: usize| (from..chars.len()).find(|&i| chars[i].is_whitespace()).unwrap_or(chars.len());
        let first: String = chars[at..word_end(at)].iter().collect();
        let aggregate = match first.as_str() {
            "every" => Aggregate::Every,
            "mean" => Aggregate::Mean,
            _ => Aggregate::One,
        };
        if aggregate != Aggregate::One {
            at = skip_spaces(&chars, word_end(at));
        }
        if let Some(dot) = entering_at(&chars, at) {
            return parse_entering(&chars, at, aggregate, dot);
        }
        // The address runs to the first space after the last `.` that a figure's name follows.
        let mut found = None;
        for dot in (at..chars.len()).filter(|&i| chars[i] == '.') {
            let name: String = chars[dot + 1..word_end(dot + 1)].iter().collect();
            if let Some(figure) = Figure::named(&name).filter(|figure| *figure != Figure::OwnAttribute) {
                found = Some((dot, figure));
            }
        }
        // An object's own attribute (ADR 0044) is read now, and by its name alone: `Weld 1.tool_wear
        // now <= 80%`.
        let own = (at..chars.len()).filter(|&i| chars[i] == '.').find(|&dot| {
            let (end, name) = (word_end(dot + 1), chars[dot + 1..word_end(dot + 1)].iter().collect::<String>());
            let next = skip_spaces(&chars, end);
            crate::rules::is_name(&name) && Figure::named(&name).is_none_or(|figure| figure == Figure::OwnAttribute) && chars[next..word_end(next)].iter().collect::<String>() == "now"
        });
        if let Some(dot) = own.filter(|own| found.is_none_or(|(figure, _)| *own < figure)) {
            return parse_own(&chars, at, aggregate, dot);
        }
        let Some((dot, figure)) = found else {
            let names: Vec<&str> = Figure::ALL.iter().filter(|figure| figure.subject() != FigureSubject::Mu && **figure != Figure::OwnAttribute).map(|figure| figure.name()).collect();
            // One word off a layout figure, `model.curve = 0`, it is a layout rule that was meant.
            let of_layout = (at..chars.len()).filter(|&i| chars[i] == '.').find_map(|dot| {
                let name: String = chars[dot + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect();
                crate::suggest::closest(&name, crate::LayoutFigure::ALL.map(crate::LayoutFigure::name)).map(|close| (dot + 1, name, close))
            });
            if let Some((name_at, name, close)) = of_layout {
                return error(name_at, format!("there is no figure `{name}`: did you mean `{close}`? {}", crate::layout_rule::FORM));
            }
            return error(at, format!("no figure after a `.`: {FORM}. The figures are {}; an object's own attribute is read `now`, such as `Weld 1.tool_wear now <= 80%`. A layout rule, about the model itself, has no scope, such as `model.curves = 0`", names.join(", ")));
        };
        if figure == Figure::Count {
            return parse_needed(&chars, at, aggregate, dot);
        }
        let name: String = chars[at..dot].iter().collect();
        if name.trim().is_empty() {
            return error(at, format!("the line names no instance, class or model before `.{}`", figure.name()));
        }
        if name.trim() != name {
            return error(at, "a name can't start or end with spaces".into());
        }
        let subject = if name == "model" { CheckSubject::Model } else { CheckSubject::Named(name) };
        if figure.subject() == FigureSubject::Mu && !figure.of_entering() {
            return error(dot + 1, format!("`{}` is an MU's figure, for rules and code: an expectation names an object, a class or the model", figure.name()));
        }
        if figure.of_entering() && subject == CheckSubject::Model {
            return error(0, format!("the model has no `{}`: {ENTERING_FORM}", figure.name()));
        }
        match (&subject, aggregate) {
            (CheckSubject::Model, Aggregate::Every | Aggregate::Mean) => return error(0, "`every` and `mean` take a class, not the model".into()),
            (CheckSubject::Model, _) if !figure.of_model() => {
                let names: Vec<&str> = Figure::ALL.iter().filter(|figure| figure.of_model()).map(|figure| figure.name()).collect();
                return error(dot + 1, format!("the model has no `{}`: its figures are {}", figure.name(), names.join(", ")));
            }
            _ => {}
        }
        at = skip_spaces(&chars, word_end(dot + 1));
        let word = |from: usize| -> String { chars[from..word_end(from)].iter().collect() };
        let scope_at = at;
        let (scope, last_written) = match word(at).as_str() {
            "now" => {
                at = word_end(at);
                (Scope::Now, None)
            }
            "always" => {
                at = word_end(at);
                (Scope::Always, None)
            }
            "since" => {
                let next = skip_spaces(&chars, word_end(at));
                if word(next) != "start" {
                    return error(next, "`since` goes on with `start`: statistics begin at Init, or at the end of the warm-up".into());
                }
                at = word_end(next);
                (Scope::SinceStart, None)
            }
            "last" => {
                let next = skip_spaces(&chars, word_end(at));
                let typed = word(next);
                let Some((length, written)) = time_value(&typed) else {
                    return error(next, format!("`last` takes a length of time, such as `300s`, `30min`, `1h` or `8:00:00`, not `{typed}`"));
                };
                if length == SimTime::ZERO {
                    return error(next, "`last` takes a length longer than 0".into());
                }
                at = word_end(next);
                (Scope::Last(length), Some(written))
            }
            other => return error(at, format!("a time scope comes after the figure: `now`, `since start`, `last <time>` or `always`, not `{other}`")),
        };
        if (figure.of_entering() || figure == Figure::LeadTime) && scope != Scope::Always {
            return error(scope_at, format!("an expectation reads `{}` of each MU as it enters: {ENTERING_FORM}", figure.name()));
        }
        if !figure.has_scope(scope.kind()) {
            let scopes: Vec<&str> = figure.scopes().iter().map(|scope| scope.written()).collect();
            return error(scope_at, format!("`{}` is read {}, not {}", figure.name(), scopes.join(" or "), scope.kind().written()));
        }
        if scope == Scope::Always && aggregate == Aggregate::Mean {
            return error(scope_at, "a limit with `always` holds for each instance: write `every`, not `mean`".into());
        }
        at = skip_spaces(&chars, at);
        let rest: String = chars[at..].iter().collect();
        let names = [Comparison::NotIn, Comparison::In].into_iter().find(|comparison| rest.strip_prefix(comparison.written()).is_some_and(|after| after.starts_with(char::is_whitespace)));
        if figure.of_entering() || names.is_some() {
            let Some(comparison) = names.filter(|_| figure.of_entering()) else {
                let message = if figure.of_entering() { format!("each entering MU's `{}` is compared with `=` or `!=` for one name, `in` or `not in` for several: {ENTERING_FORM}", figure.name()) } else { format!("`in` and `not in` are for which MUs an object takes: {ENTERING_FORM}") };
                return error(at, message);
            };
            let value_at = skip_spaces(&chars, at + comparison.written().chars().count());
            let listed: Vec<String> = chars[value_at..].iter().collect::<String>().split(',').map(|name| name.trim().to_string()).collect();
            if listed.iter().any(String::is_empty) {
                return error(value_at, format!("`{}` lists names separated by commas, such as `Welding, Deburr`", comparison.written()));
            }
            return Ok(Check { aggregate, subject, figure, scope, last_written, comparison, target: Target::Names(listed), tolerance: None, read: None });
        }
        let Some(comparison) = Comparison::ALL.into_iter().find(|comparison| rest.starts_with(comparison.written())) else {
            return error(at, format!("a comparison comes after the scope: >=, <=, >, <, = or !=, not `{}`", rest.trim()));
        };
        let value_at = skip_spaces(&chars, at + comparison.written().len());
        let rest: String = chars[value_at..].iter().collect();
        // A tolerance follows the value, after `±`.
        let marked = PLUS_MINUS.iter().filter_map(|mark| rest.find(mark).map(|byte| (byte, mark.len()))).min();
        let (value, tolerance_at) = match marked {
            Some((byte, length)) => {
                let before = rest[..byte].chars().count();
                let after = rest[byte + length..].chars().count();
                (rest[..byte].trim_end().to_string(), Some((value_at + before, chars.len() - after)))
            }
            None => (rest.trim_end().to_string(), None),
        };
        if value.is_empty() {
            return error(value_at, "the line ends before its value".into());
        }
        let unit = figure.unit();
        if unit == Unit::State && !matches!(comparison, Comparison::Equal | Comparison::NotEqual) {
            return error(at, "a state is compared with = or !=".into());
        }
        if scope == Scope::Always && !comparison.upper() && !(figure == Figure::LeadTime && matches!(comparison, Comparison::AtLeast | Comparison::Above)) {
            return error(at, format!("a limit on `{}` with `always` is an upper one: <= or <", figure.name()));
        }
        let target = match target(unit, &value) {
            Ok(target) => target,
            Err(message) => return error(value_at, message),
        };
        let tolerance = match tolerance_at {
            None => None,
            Some((mark_at, _)) if comparison != Comparison::Equal => {
                return error(mark_at, "a tolerance goes with `=`, such as `= 4100/d ± 3%`: other comparisons say on which side the value must lie".into());
            }
            Some((mark_at, _)) if scope == Scope::Always => return error(mark_at, "a limit with `always` takes no tolerance: it is an upper one, <= or <".into()),
            Some((mark_at, _)) if unit == Unit::State => return error(mark_at, "a state takes no tolerance".into()),
            Some((_, from)) => {
                let from = skip_spaces(&chars, from);
                let typed: String = chars[from..].iter().collect::<String>().trim_end().to_string();
                if typed.is_empty() {
                    return error(from, "the line ends before its tolerance, such as `3%`".into());
                }
                match tolerance(unit, &typed) {
                    Ok(tolerance) => Some(tolerance),
                    Err(message) => return error(from, message),
                }
            }
        };
        Ok(Check { aggregate, subject, figure, scope, last_written, comparison, target, tolerance, read: None })
    }

    /// The line in its canonical form.
    pub fn text(&self) -> String {
        let aggregate = match self.aggregate {
            Aggregate::One => "",
            Aggregate::Every => "every ",
            Aggregate::Mean => "mean ",
        };
        let subject = match &self.subject {
            CheckSubject::Named(name) => name.as_str(),
            CheckSubject::Model => "model",
        };
        if self.about_entering() {
            // One name with `=` or `!=`, several with `in` or `not in`.
            let comparison = match (&self.target, self.comparison) {
                (Target::Names(names), Comparison::In) if names.len() == 1 => "=",
                (Target::Names(names), Comparison::NotIn) if names.len() == 1 => "!=",
                (_, comparison) => comparison.written(),
            };
            return format!("{aggregate}{subject}{ENTERING}.{} {comparison} {}", self.read_name(), self.value_text());
        }
        let tolerance = self.tolerance.as_ref().map_or_else(String::new, |tolerance| format!(" {} {}", PLUS_MINUS[0], tolerance.written));
        if self.is_needed() {
            return format!("{subject}.count = {}{tolerance}", self.value_text());
        }
        format!("{aggregate}{subject}.{} {} {} {}{tolerance}", self.read_name(), self.scope_text(), self.comparison.written(), self.value_text())
    }

    /// What a line reads, as written after its subject or `entering_mu.`: its figure, an
    /// attribute's name, or `load` with the class it counts.
    pub fn read_name(&self) -> String {
        match (self.figure, &self.read) {
            (Figure::MuAttribute | Figure::OwnAttribute, Some(name)) => name.clone(),
            (Figure::Load, Some(class)) => format!("load.{class}"),
            (figure, _) => figure.name().to_string(),
        }
    }

    /// A "needed" line (spec issue 255): `Weld.count = needed for 60/h, 30% Frame ± 2%`.
    pub fn is_needed(&self) -> bool {
        matches!(self.target, Target::Needed(_))
    }

    /// For a "needed" line, how far a class's share of the MUs entering may drift from the line's,
    /// as a share: its tolerance in percentage points, 5 by default.
    pub fn drift(&self) -> f64 {
        self.tolerance.as_ref().map_or(crate::needed::DEFAULT_DRIFT, |tolerance| tolerance.amount)
    }

    /// For `=` with a tolerance, the lowest and highest values that meet it, in the figure's unit.
    pub fn band(&self) -> Option<(f64, f64)> {
        let tolerance = self.tolerance.as_ref()?;
        let Target::Number { value, .. } = self.target else { return None };
        let amount = if tolerance.relative { value.abs() * tolerance.amount } else { tolerance.amount };
        Some((value - amount, value + amount))
    }

    /// The values that meet it, as the lowest and highest with whether each is included, `None`
    /// for no limit on that side; for `!=` and a state, every value but one, which this can't
    /// say, so `None`.
    pub fn accepted(&self) -> Option<(Option<(f64, bool)>, Option<(f64, bool)>)> {
        if let Some((low, high)) = self.band() {
            return Some((Some((low, true)), Some((high, true))));
        }
        let Target::Number { value, .. } = self.target else { return None };
        Some(match self.comparison {
            Comparison::AtLeast => (Some((value, true)), None),
            Comparison::Above => (Some((value, false)), None),
            Comparison::AtMost => (None, Some((value, true))),
            Comparison::Below => (None, Some((value, false))),
            Comparison::Equal => (Some((value, true)), Some((value, true))),
            Comparison::NotEqual | Comparison::In | Comparison::NotIn => return None,
        })
    }

    /// Its scope as the line writes it, such as `last 1h`.
    pub fn scope_text(&self) -> String {
        match self.scope {
            Scope::Now => "now".to_string(),
            Scope::SinceStart => "since start".to_string(),
            Scope::Last(_) => format!("last {}", self.last_written.as_deref().unwrap_or_default()),
            Scope::Always => "always".to_string(),
        }
    }

    /// The value it compares with as the line writes it, such as `60%`.
    pub fn value_text(&self) -> String {
        self.target.written()
    }

    /// The limit it compares with, as a number: a state's is 1, for "in that state", and for
    /// which MUs an object takes, no MU breaking it.
    fn limit(&self) -> f64 {
        match &self.target {
            Target::Number { value, .. } => *value,
            Target::State(_) => 1.0,
            Target::Own(own) if own.is_one_of() => 1.0,
            Target::Own(own) => own.value,
            Target::Names(_) | Target::Needed(_) | Target::Typed(_) => 0.0,
        }
    }

    /// The comparison a value is judged by: a state's value is 1 in it and 0 otherwise, and the
    /// MUs that broke an `in` or `not in` at most none.
    fn judged_by(&self) -> Comparison {
        match (&self.target, self.comparison) {
            (Target::State(_), Comparison::NotEqual) => Comparison::NotEqual,
            (Target::State(_), _) => Comparison::Equal,
            (Target::Own(own), comparison) if own.is_one_of() => if comparison == Comparison::NotEqual { Comparison::NotEqual } else { Comparison::Equal },
            (Target::Names(_) | Target::Needed(_) | Target::Typed(_), _) => Comparison::AtMost,
            (_, comparison) => comparison,
        }
    }

    /// A line about each MU entering an object, written `<subject>.entering_mu.<figure>`: a limit
    /// on which MUs it takes, or on each MU's lead time as it enters a Drain.
    pub fn about_entering(&self) -> bool {
        self.figure.of_entering() || (self.figure == Figure::LeadTime && self.scope == Scope::Always)
    }

    /// A limit on which MUs an object takes, checked as each enters, which the run counts
    /// itself (`Model::entry_watches`) rather than a replay finding where it was broken.
    pub fn on_entry(&self) -> bool {
        self.figure.of_entering()
    }

    /// A limit during the run, whose first violation a replay can find.
    pub fn is_limit(&self) -> bool {
        self.scope == Scope::Always
    }

    /// Whether a value meets the line, as it is judged: a state's or a word's is 1 where it is the
    /// line's, 0 otherwise.
    pub fn holds(&self, value: f64) -> bool {
        if let Some((low, high)) = self.accepted() {
            let above = low.is_none_or(|(low, included)| value > low || (included && value == low));
            let below = high.is_none_or(|(high, included)| value < high || (included && value == high));
            return above && below;
        }
        self.judged_by().holds(value, self.limit())
    }

    /// The word a line compares with, where its figure is it or isn't rather than more or less: a
    /// state, or the value of an own attribute that is a Bool, a String, an enum or an object.
    pub fn word(&self) -> Option<&str> {
        match &self.target {
            Target::State(state) => Some(state.name()),
            Target::Own(own) if own.is_one_of() => Some(&own.written),
            _ => None,
        }
    }

    /// How its value is written in the line's own unit, such as `62.5%`.
    pub fn written_value(&self, value: f64) -> String {
        if let Target::Own(own) = &self.target { own.written_value(value) } else { written(self.figure.unit(), value) }
    }

    /// The subject's name, if it names one.
    pub fn named(&self) -> Option<&str> {
        match &self.subject {
            CheckSubject::Named(name) => Some(name),
            CheckSubject::Model => None,
        }
    }

    /// The same line about another subject.
    pub fn with_subject(&self, subject: CheckSubject) -> Check {
        Check { subject, ..self.clone() }
    }

    /// The same line about the MU class `to` where it was about the MU class `from`, for a rename
    /// of a class no instance shares its name with: a line about one names it with no `every` or
    /// `mean`, as a line about an instance does, so only its caller can tell them apart.
    pub fn renamed_mu_class(&self, from: &str, to: &str) -> Option<Check> {
        (self.named() == Some(from) && self.aggregate == Aggregate::One && !self.is_needed() && !self.on_entry()).then(|| self.with_subject(CheckSubject::Named(to.to_string())))
    }

    /// The same line comparing with the instance `to` where it compared with `from`, for a rename,
    /// for a line that compares with an object ([`Model::compares_object`]).
    pub fn renamed_value(&self, from: &str, to: &str) -> Option<Check> {
        let written = match &self.target {
            Target::Typed(written) => written,
            Target::Own(own) => &own.written,
            _ => return None,
        };
        (written == from).then(|| Check { target: Target::Typed(to.to_string()), ..self.clone() })
    }

    /// The same line naming `to` where it named the instance `from`, or with `class` the class
    /// or MU class `from`, for a rename: its subject, and the classes or instances it lists.
    pub fn renamed(&self, from: &str, to: &str, class: bool) -> Option<Check> {
        self.renamed_with(from, to, class, true)
    }

    /// The same, and without `places` a step isn't renamed, as for a class where an instance has the
    /// name, which the step then names.
    pub(crate) fn renamed_with(&self, from: &str, to: &str, class: bool, places: bool) -> Option<Check> {
        let mut check = self.clone();
        let mut changed = false;
        if self.named() == Some(from) && (self.aggregate != Aggregate::One) == class && !self.is_needed() {
            check.subject = CheckSubject::Named(to.to_string());
            changed = true;
        }
        if let Target::Needed(needed) = &mut check.target {
            if self.named() == Some(from) && class {
                check.subject = CheckSubject::Named(to.to_string());
                changed = true;
            }
            for share in needed.mix.iter_mut().filter(|share| class && share.class == from) {
                share.class = to.to_string();
                changed = true;
            }
            return changed.then_some(check);
        }
        // A load counting the MUs of a class (ADR 0036).
        if class && check.figure == Figure::Load && check.read.as_deref() == Some(from) {
            check.read = Some(to.to_string());
            changed = true;
        }
        if let Target::Names(names) = &mut check.target {
            // A step names a class or an instance; a class an MU class; an orientation neither.
            let named = match self.figure {
                Figure::Orientation => false,
                Figure::MuClass => class,
                _ => places,
            };
            if named {
                for name in names.iter_mut().filter(|name| name.as_str() == from) {
                    *name = to.to_string();
                    changed = true;
                }
            }
        }
        changed.then_some(check)
    }
}

pub(crate) fn skip_spaces(chars: &[char], from: usize) -> usize {
    (from..chars.len()).find(|&i| !chars[i].is_whitespace()).unwrap_or(chars.len())
}

/// Where a line about each entering MU has `.entering_mu` after its subject, starting at `from`.
fn entering_at(chars: &[char], from: usize) -> Option<usize> {
    let marker: Vec<char> = ENTERING.chars().collect();
    (from..chars.len()).find(|&i| chars[i..].starts_with(&marker) && chars.get(i + marker.len()).is_none_or(|&c| c == '.' || c.is_whitespace()))
}

/// Reads a line about each MU entering an object, whose subject runs from `at` to the `.entering_mu`
/// at `dot`: `[every] <subject>.entering_mu.<class, step, orientation, lead_time_s, load[.<MU class>]
/// or an attribute> <comparison> <value>`,
/// with no scope word, meaning what `class` and `step` with `always` and `in` or `not in`, and
/// `lead_time_s always`, meant before.
fn parse_entering(chars: &[char], at: usize, aggregate: Aggregate, dot: usize) -> Result<Check, LineError> {
    let error = |at: usize, message: String| Err(LineError { at: at + 1, message });
    let word_end = |from: usize| (from..chars.len()).find(|&i| chars[i].is_whitespace()).unwrap_or(chars.len());
    let name: String = chars[at..dot].iter().collect();
    if name.trim().is_empty() {
        return error(at, format!("the line names no instance, class or model before `{ENTERING}`: {ENTERING_FORM}"));
    }
    if name.trim() != name {
        return error(at, "a name can't start or end with spaces".into());
    }
    let subject = if name == "model" { CheckSubject::Model } else { CheckSubject::Named(name) };
    let after = dot + ENTERING.chars().count();
    if chars.get(after) != Some(&'.') {
        return error(after, format!("`entering_mu` goes on with `.` and what it reads of each MU: class, step, orientation, lead_time_s, load[.<MU class>] or one of its attributes: {ENTERING_FORM}"));
    }
    let figure_at = after + 1;
    let typed: String = chars[figure_at..word_end(figure_at)].iter().collect();
    let Some(figure) = ENTERING_FIGURES.into_iter().find(|figure| figure.name() == typed) else {
        // Its load, of every class or one, or one of its attributes (ADR 0036). A class's name
        // may hold spaces, so it runs up to the comparison.
        let load: Vec<char> = "load.".chars().collect();
        let (read, end) = if typed == "load" {
            (Some((Figure::Load, None)), word_end(figure_at))
        } else if chars[figure_at..].starts_with(&load) {
            let from = figure_at + load.len();
            let end = (from..chars.len()).find(|&i| matches!(chars[i], '<' | '>' | '=' | '!')).unwrap_or(chars.len());
            let class: String = chars[from..end].iter().collect::<String>().trim().to_string();
            if let Some(word) = ["now", "always", "since start", "last"].into_iter().find(|word| class.ends_with(&format!(" {word}")) || class.contains(&format!(" {word} "))) {
                return error(from, format!("a line about each entering MU has no scope word, not `{word}`: it reads every MU as it enters, such as `Unload.entering_mu.load.Part = 2`"));
            }
            if class.is_empty() {
                return error(figure_at, "`load.` goes on with the MU class it counts, such as `load.Part`".into());
            }
            (Some((Figure::Load, Some(class))), end)
        } else if crate::rules::is_name(&typed) && Figure::named(&typed).is_none() {
            (Some((Figure::MuAttribute, Some(typed.clone()))), word_end(figure_at))
        } else {
            (None, figure_at)
        };
        let Some((figure, read)) = read else {
            let typed = if typed.is_empty() { "nothing".to_string() } else { format!("`{typed}`") };
            return error(figure_at, format!("each entering MU is read by its class, step, orientation, lead_time_s, load[.<MU class>] or one of its attributes, not {typed}: {ENTERING_FORM}"));
        };
        return parse_entering_value(chars, figure_at, end, aggregate, subject, figure, read);
    };
    if aggregate == Aggregate::Mean {
        return error(0, "a line about each entering MU holds for each instance: write `every`, not `mean`".into());
    }
    if subject == CheckSubject::Model {
        if figure != Figure::LeadTime {
            return error(0, format!("the model has no `{}`: of the model, a line reads each MU entering any of its Drains, `model.entering_mu.lead_time_s`", figure.name()));
        }
        if aggregate == Aggregate::Every {
            return error(0, "`every` and `mean` take a class, not the model".into());
        }
    }
    let at = skip_spaces(chars, word_end(figure_at));
    if at == chars.len() {
        return error(at, format!("the line ends before its comparison: {ENTERING_FORM}"));
    }
    let word: String = chars[at..word_end(at)].iter().collect();
    if ["now", "always", "since", "last"].contains(&word.as_str()) {
        return error(at, format!("a line about each entering MU has no scope word: it reads every MU as it enters, such as `Weld 1.entering_mu.{} …`", figure.name()));
    }
    let rest: String = chars[at..].iter().collect();
    let starts_word = |written: &str| rest.strip_prefix(written).is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace));
    if figure == Figure::Orientation {
        // One of two ways an MU lies, `=` or `!=`.
        let (comparison, written) = if rest.starts_with("!=") {
            (Comparison::NotIn, "!=")
        } else if rest.starts_with('=') {
            (Comparison::In, "=")
        } else {
            return error(at, "each entering MU's `orientation` is compared with `=` or `!=`, such as `Weld.entering_mu.orientation = lengthwise`".into());
        };
        let value_at = skip_spaces(chars, at + written.chars().count());
        let typed: String = chars[value_at..].iter().collect::<String>().trim_end().to_string();
        if !ORIENTATIONS.contains(&typed.as_str()) {
            let typed = if typed.is_empty() { "nothing".to_string() } else { format!("`{typed}`") };
            return error(value_at, format!("an MU lies `lengthwise` or `crosswise`, not {typed}"));
        }
        return Ok(Check { aggregate, subject, figure, scope: Scope::Always, last_written: None, comparison, target: Target::Names(vec![typed]), tolerance: None, read: None });
    }
    if figure.unit() == Unit::Name {
        // `=` and `!=` for one name, `in` and `not in` for several.
        let (comparison, written, one) = if starts_word("not in") {
            (Comparison::NotIn, "not in", false)
        } else if starts_word("in") {
            (Comparison::In, "in", false)
        } else if rest.starts_with("!=") {
            (Comparison::NotIn, "!=", true)
        } else if rest.starts_with('=') {
            (Comparison::In, "=", true)
        } else {
            return error(at, format!("each entering MU's `{}` is compared with `=` or `!=` for one name, `in` or `not in` for several, such as `Press.entering_mu.class in Frame, Door`", figure.name()));
        };
        let value_at = skip_spaces(chars, at + written.chars().count());
        let typed: String = chars[value_at..].iter().collect();
        if typed.trim().is_empty() {
            let names = if figure == Figure::MuClass { "MU classes" } else { "classes or instances" };
            return error(value_at, format!("the line ends before its value: the {names} each MU's `{}` is compared with", figure.name()));
        }
        let listed: Vec<String> = typed.split(',').map(|name| name.trim().to_string()).collect();
        if listed.iter().any(String::is_empty) {
            return error(value_at, format!("`{written}` lists names separated by commas, such as `Frame, Door`"));
        }
        if one && listed.len() > 1 {
            let several = if comparison == Comparison::In { "in" } else { "not in" };
            return error(value_at, format!("`{written}` takes one name: for several, write `{several}`, such as `Press.entering_mu.{} {several} {}`", figure.name(), listed.join(", ")));
        }
        return Ok(Check { aggregate, subject, figure, scope: Scope::Always, last_written: None, comparison, target: Target::Names(listed), tolerance: None, read: None });
    }
    // Each MU's lead time as it enters a Drain, a limit either way.
    let comparison = Comparison::ALL.into_iter().find(|comparison| rest.starts_with(comparison.written()));
    let Some(comparison) = comparison.filter(|comparison| matches!(comparison, Comparison::AtMost | Comparison::Below | Comparison::AtLeast | Comparison::Above)) else {
        return error(at, "each entering MU's `lead_time_s` is compared with <=, <, >= or >, such as `Shipping.entering_mu.lead_time_s <= 1h`".into());
    };
    let value_at = skip_spaces(chars, at + comparison.written().len());
    let typed: String = chars[value_at..].iter().collect();
    if let Some(byte) = PLUS_MINUS.iter().filter_map(|mark| typed.find(mark)).min() {
        return error(value_at + typed[..byte].chars().count(), "a line about each entering MU takes no tolerance: it says on which side each MU's value must lie".into());
    }
    let value = typed.trim_end();
    if value.is_empty() {
        return error(value_at, "the line ends before its value, a time such as `1h` or `300s`".into());
    }
    match target(figure.unit(), value) {
        Ok(target) => Ok(Check { aggregate, subject, figure, scope: Scope::Always, last_written: None, comparison, target, tolerance: None, read: None }),
        Err(message) => error(value_at, message),
    }
}

/// Reads the rest of a line about each entering MU's attribute or load (ADR 0036), from the end of
/// what it reads at `from`: a comparison and a value, which `Model` reads by the attribute's type.
fn parse_entering_value(chars: &[char], read_at: usize, from: usize, aggregate: Aggregate, subject: CheckSubject, figure: Figure, read: Option<String>) -> Result<Check, LineError> {
    let error = |at: usize, message: String| Err(LineError { at: at + 1, message });
    let word_end = |from: usize| (from..chars.len()).find(|&i| chars[i].is_whitespace()).unwrap_or(chars.len());
    let what = match (figure, &read) {
        (Figure::MuAttribute, Some(name)) => name.clone(),
        (_, Some(class)) => format!("load.{class}"),
        _ => "load".to_string(),
    };
    if aggregate == Aggregate::Mean {
        return error(0, "a line about each entering MU holds for each instance: write `every`, not `mean`".into());
    }
    if subject == CheckSubject::Model {
        return error(read_at, format!("the model has no `{what}`: a line reads each MU entering an object, such as `Assembly.entering_mu.{what} …`"));
    }
    let at = skip_spaces(chars, from);
    let word: String = chars[at..word_end(at)].iter().collect();
    if ["now", "always", "since", "last"].contains(&word.as_str()) {
        return error(at, format!("a line about each entering MU has no scope word: it reads every MU as it enters, such as `Assembly.entering_mu.{what} …`"));
    }
    let rest: String = chars[at..].iter().collect();
    let comparison = Comparison::ALL.into_iter().filter(|comparison| !comparison.of_names()).find(|comparison| rest.starts_with(comparison.written()));
    let Some(comparison) = comparison else {
        let example = if figure == Figure::Load { format!("`Unload.entering_mu.{what} >= 2`") } else { format!("`Assembly.entering_mu.{what} = <a value of its type>`") };
        return error(at, format!("each entering MU's `{what}` is compared with >=, <=, >, <, = or !=, such as {example}"));
    };
    let value_at = skip_spaces(chars, at + comparison.written().len());
    let typed: String = chars[value_at..].iter().collect();
    if let Some(byte) = PLUS_MINUS.iter().filter_map(|mark| typed.find(mark)).min() {
        return error(value_at + typed[..byte].chars().count(), "a line about each entering MU takes no tolerance: it says on which side each MU's value must lie".into());
    }
    let value = typed.trim_end().to_string();
    if value.is_empty() {
        return error(value_at, format!("the line ends before its value, which each entering MU's `{what}` is compared with"));
    }
    if figure == Figure::Load && !value.parse::<u32>().is_ok_and(|count| count.to_string() == value) {
        return error(value_at, format!("a load is a whole number of MUs, such as `2`, not `{value}`"));
    }
    Ok(Check { aggregate, subject, figure, scope: Scope::Always, last_written: None, comparison, target: Target::Typed(value), tolerance: None, read })
}

/// Reads a line about an object's own attribute (ADR 0044), whose subject runs from `at` to the
/// `dot` before its name: `Weld 1.tool_wear now <= 80%`. Its value is read by the attribute's type,
/// which only the model knows.
fn parse_own(chars: &[char], at: usize, aggregate: Aggregate, dot: usize) -> Result<Check, LineError> {
    let error = |at: usize, message: String| Err(LineError { at: at + 1, message });
    let word_end = |from: usize| (from..chars.len()).find(|&i| chars[i].is_whitespace()).unwrap_or(chars.len());
    let subject: String = chars[at..dot].iter().collect();
    let name: String = chars[dot + 1..word_end(dot + 1)].iter().collect();
    if subject.trim().is_empty() {
        return error(at, format!("the line names no instance or class before `.{name}`"));
    }
    if subject.trim() != subject {
        return error(at, "a name can't start or end with spaces".into());
    }
    if subject == "model" {
        let names: Vec<&str> = Figure::ALL.iter().filter(|figure| figure.of_model()).map(|figure| figure.name()).collect();
        return error(dot + 1, format!("the model has no `{name}`: its figures are {}", names.join(", ")));
    }
    let at = skip_spaces(chars, word_end(skip_spaces(chars, word_end(dot + 1))));
    let rest: String = chars[at..].iter().collect();
    let Some(comparison) = Comparison::ALL.into_iter().find(|comparison| rest.starts_with(comparison.written())) else {
        return error(at, format!("a comparison comes after `{name} now`: >=, <=, >, <, = or !=, not `{}`", rest.trim()));
    };
    let value_at = skip_spaces(chars, at + comparison.written().len());
    let value = chars[value_at..].iter().collect::<String>().trim_end().to_string();
    if value.is_empty() {
        return error(value_at, "the line ends before its value".into());
    }
    if let Some(byte) = PLUS_MINUS.iter().filter_map(|mark| value.find(mark)).min() {
        return error(value_at + value[..byte].chars().count(), "an object's own attribute takes no tolerance: write its lowest and highest value in two lines, with >= and <=".into());
    }
    Ok(Check { aggregate, subject: CheckSubject::Named(subject), figure: Figure::OwnAttribute, scope: Scope::Now, last_written: None, comparison, target: Target::Typed(value), tolerance: None, read: Some(name) })
}

/// How a "needed" line is written (spec issue 255).
const NEEDED_FORM: &str = "a needed line is `<class>.count = needed for <rate>[, <share> <MU class>]... [± <points>%]`, such as `Weld.count = needed for 60/h, 30% Frame ± 2%`: the Stations of class Weld together pass 60 MUs an hour, 30% of them Frames, and there are exactly as many as that needs";

/// Reads a "needed" line, whose subject runs from `at` to the `.count` at `dot`.
fn parse_needed(chars: &[char], at: usize, aggregate: Aggregate, dot: usize) -> Result<Check, LineError> {
    let error = |at: usize, message: String| Err(LineError { at: at + 1, message });
    let word_end = |from: usize| (from..chars.len()).find(|&i| chars[i].is_whitespace()).unwrap_or(chars.len());
    if aggregate != Aggregate::One {
        return error(0, format!("`count` counts a class's Stations: write it without `every` or `mean`: {NEEDED_FORM}"));
    }
    let name: String = chars[at..dot].iter().collect();
    if name.trim().is_empty() || name == "model" {
        return error(at, format!("the line names no class before `.count`: {NEEDED_FORM}"));
    }
    if name.trim() != name {
        return error(at, "a name can't start or end with spaces".into());
    }
    let mut at = skip_spaces(chars, word_end(dot + 1));
    if chars.get(at) != Some(&'=') || chars.get(at + 1) == Some(&'=') {
        return error(at, format!("`count` is compared with `= needed for …`: {NEEDED_FORM}"));
    }
    at = skip_spaces(chars, at + 1);
    for word in ["needed", "for"] {
        let typed: String = chars[at..word_end(at)].iter().collect();
        if typed != word {
            return error(at, format!("`count =` goes on with `needed for` and a rate: {NEEDED_FORM}"));
        }
        at = skip_spaces(chars, word_end(at));
    }
    // The tolerance, after the last `±`, ends the line.
    let rest: String = chars[at..].iter().collect();
    let marked = PLUS_MINUS.iter().filter_map(|mark| rest.find(mark).map(|byte| (byte, mark.chars().count()))).min();
    let (end, tolerance) = match marked {
        Some((byte, length)) => {
            let mark_at = at + rest[..byte].chars().count();
            let from = skip_spaces(chars, mark_at + length);
            let typed: String = chars[from..].iter().collect::<String>().trim_end().to_string();
            if typed.is_empty() {
                return error(from, "the line ends before its tolerance, in percentage points, such as `2%`".into());
            }
            match tolerance(Unit::Share, &typed) {
                Ok(tolerance) => (mark_at, Some(tolerance)),
                Err(message) => return error(from, format!("{message}: how far a class's share of the MUs entering may drift from the line's")),
            }
        }
        None => (chars.len(), None),
    };
    // The rate, then the shares, separated by commas.
    let mut parts: Vec<(usize, String)> = Vec::new();
    let mut from = at;
    for i in at..=end {
        if i == end || chars[i] == ',' {
            let typed: String = chars[from..i].iter().collect();
            let start = skip_spaces(chars, from).min(i);
            parts.push((start, typed.trim().to_string()));
            from = i + 1;
        }
    }
    let (rate_at, rate_typed) = parts.remove(0);
    if rate_typed.is_empty() {
        return error(rate_at, format!("`needed for` takes the rate the Stations pass together, such as `60/h`: {NEEDED_FORM}"));
    }
    let (rate, rate_written) = match target(Unit::PerHour, &rate_typed) {
        Ok(Target::Number { value, written }) if value > 0.0 => (value, written),
        Ok(_) => return error(rate_at, "the rate is more than 0".into()),
        Err(message) => return error(rate_at, message),
    };
    let mut mix: Vec<crate::needed::Share> = Vec::new();
    let mut total = 0.0;
    for (share_at, typed) in parts {
        let Some((percent, class)) = typed.split_once(char::is_whitespace) else {
            return error(share_at, format!("a share of the mix is a percentage and an MU class, such as `30% Frame`, not `{typed}`"));
        };
        let Some(value) = percent.strip_suffix('%').and_then(number) else {
            return error(share_at, format!("a share of the mix is a percentage, such as `30%`, not `{percent}`"));
        };
        let class = class.trim().to_string();
        if mix.iter().any(|share| share.class == class) {
            return error(share_at, format!("`{class}` has a share already"));
        }
        total += value;
        if total > 100.0 + 1e-9 {
            return error(share_at, format!("the shares add up to {}%, more than 100%", plain(total)));
        }
        mix.push(crate::needed::Share::new(class, value / 100.0, format!("{}%", plain(value))));
    }
    let needed = crate::needed::Needed::new(rate, rate_written, mix);
    Ok(Check { aggregate, subject: CheckSubject::Named(name), figure: Figure::Count, scope: Scope::SinceStart, last_written: None, comparison: Comparison::Equal, target: Target::Needed(needed), tolerance, read: None })
}

/// A number as a line writes it: plain digits with an optional point, so `1.5`, never `1,5`.
pub(crate) fn number(typed: &str) -> Option<f64> {
    (!typed.is_empty() && typed.chars().all(|c| c.is_ascii_digit() || c == '.') && typed.chars().any(|c| c.is_ascii_digit()))
        .then(|| typed.parse::<f64>().ok())
        .flatten()
}

/// `value` as `{}` writes a number, without a trailing `.0`.
pub(crate) fn plain(value: f64) -> String {
    let rounded = (value * 1e9).round() / 1e9;
    format!("{rounded}")
}

/// A length of time as a line takes it, read as everywhere a time is entered (`parse_time`): a
/// number with its unit (`300s`, `5min`, `2h`, `1d`), a bare number of seconds, or as the UI writes
/// time (`1:30`, `2d 06:00:00`). Written back with its unit as typed, a bare number with `s`, so the
/// line's unit is never in doubt, and a clock form as `format_time_exact` writes it.
pub(crate) fn time_value(typed: &str) -> Option<(SimTime, String)> {
    if let Some((amount, unit)) = crabsim::time::split_unit(typed) {
        return Some((crabsim::time::parse_time(typed)?, format!("{}{unit}", plain(amount))));
    }
    if let Some(seconds) = number(typed.trim()) {
        return Some((SimTime::from_secs_f64(seconds), format!("{}s", plain(seconds))));
    }
    let time = crabsim::time::parse_time(typed)?;
    Some((time, format_time_exact(time)))
}

/// The value a line compares with, read in the figure's unit.
pub(crate) fn target(unit: Unit, typed: &str) -> Result<Target, String> {
    let number_target = |value: f64, written: String| Ok(Target::Number { value, written });
    match unit {
        Unit::Share => match typed.strip_suffix('%').and_then(number) {
            Some(percent) => number_target(percent / 100.0, format!("{}%", plain(percent))),
            None => Err(format!("a share is written as a percentage, such as `60%`, not `{typed}`")),
        },
        Unit::PerHour => {
            for (suffix, per_hour) in [("/h", 1.0), ("/min", 60.0), ("/d", 1.0 / 24.0)] {
                if let Some(rate) = typed.strip_suffix(suffix).and_then(number) {
                    return number_target(rate * per_hour, format!("{}{suffix}", plain(rate)));
                }
            }
            Err(format!("a rate is written with its unit, such as `4000/h`, `70/min` or `96000/d`, not `{typed}`"))
        }
        Unit::Time => match time_value(typed) {
            Some((time, written)) => number_target(time.as_secs_f64(), written),
            None => Err(format!("a time is written such as `300s`, `5min`, `2h`, `1d`, `1:30` or a number of seconds, not `{typed}`")),
        },
        Unit::Count | Unit::Mus => match number(typed) {
            Some(value) => number_target(value, plain(value)),
            None => Err(format!("a number of MUs is written plainly, such as `20`, not `{typed}`")),
        },
        Unit::State => match State::from_name(typed) {
            Some(state) => Ok(Target::State(state)),
            None => Err(format!("`{typed}` isn't a state: busy, holding, blocked, idle, receiving, loading, unloading, failed, stopped or paused")),
        },
        Unit::Name => Err("an expectation can't compare a name".into()),
    }
}

/// A tolerance as a line writes it after `±`: in the figure's own unit, such as `100/d`, `30s` or,
/// for a share, `5%` (percentage points), or for any other figure a percentage of the value, such
/// as `3%`.
pub(crate) fn tolerance(unit: Unit, typed: &str) -> Result<Tolerance, String> {
    let relative = unit != Unit::Share && typed.ends_with('%');
    let amount = if relative {
        match typed.strip_suffix('%').and_then(number) {
            Some(percent) => Tolerance { amount: percent / 100.0, relative: true, written: format!("{}%", plain(percent)) },
            None => return Err(format!("a tolerance is written in the figure's unit or as a percentage of the value, such as `3%`, not `{typed}`")),
        }
    } else {
        match target(unit, typed) {
            Ok(Target::Number { value, written }) => Tolerance { amount: value, relative: false, written },
            Ok(Target::State(_) | Target::Names(_) | Target::Needed(_) | Target::Typed(_) | Target::Own(_)) => return Err("a state takes no tolerance".into()),
            Err(message) => {
                let also = if unit == Unit::Share { "; for a share, in percentage points" } else { ", or as a percentage of the value, such as `3%`" };
                return Err(format!("{message}{also}"));
            }
        }
    };
    if amount.amount <= 0.0 {
        return Err("a tolerance is more than 0: leave it out for an exact value".into());
    }
    Ok(amount)
}

/// `value`, in a figure's own unit, as a line would write it.
pub fn written(unit: Unit, value: f64) -> String {
    match unit {
        Unit::Share => format!("{}%", plain(crate_round(value * 100.0))),
        Unit::PerHour => format!("{}/h", plain(crate_round(value))),
        Unit::Time => format_time_exact(SimTime::from_secs_f64(value.max(0.0))),
        _ => plain(crate_round(value)),
    }
}

/// `value` to 4 significant digits, written plainly.
pub(crate) fn plain_rounded(value: f64) -> String {
    plain(crate_round(value))
}

/// To 4 significant digits, as results show figures.
fn crate_round(value: f64) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    let decimals = 3 - value.abs().log10().floor() as i32;
    if decimals <= 0 {
        return value.round();
    }
    let scale = 10f64.powi(decimals);
    (value * scale).round() / scale
}

/// The kind of object a built-in class makes.
pub fn kind_of(built_in: &str) -> Option<ObjectKind> {
    Some(match built_in {
        "Source" => ObjectKind::Source,
        "Station" | "IndexingTable" | "AssemblyStation" | "DisassemblyStation" => ObjectKind::Station,
        "Buffer" => ObjectKind::Buffer,
        "Drain" => ObjectKind::Drain,
        "Conveyor" => ObjectKind::Conveyor,
        "CrossConveyor" => ObjectKind::CrossConveyor,
        _ => return None,
    })
}

/// Whether an object of the built-in class `built_in` has `figure`: its own attributes are its
/// class's, never of a built-in one, and an Indexing table's cycle and
/// dwell only it, though it reports as a Station.
pub fn has_figure(built_in: &str, figure: Figure) -> bool {
    figure != Figure::OwnAttribute && kind_of(built_in).is_some_and(|kind| figure.applies_to(kind)) && (!figure.of_table() || built_in == "IndexingTable")
}

// ---------- Against a model ----------

/// An expectation bound to a valid model: its line and the instances it is about, by id.
#[derive(Debug, Clone)]
pub struct Bound {
    /// Its place in the model's lines (`Model::lines`): its agreed expectations, then the drafts
    /// of its waiting requests.
    pub index: usize,
    pub check: Check,
    /// The instances it reads, in id order: one for an instance, each of a class's, none for the
    /// model.
    pub subjects: Vec<u32>,
    /// For a "needed" line, what the model settles: how many Stations it has and needs, or why it
    /// can't say.
    pub needed: Option<Result<crate::needed::NeededFigures, String>>,
    /// For a line about an MU class (ADR 0036), the class: its MUs in the run, read from a run
    /// counting its classes (`EntryWatches::mu_classes`).
    pub mu_class: Option<String>,
}

impl Model {
    /// The instances of a class, by id: those whose chain of classes holds it, a built-in class
    /// counting as the root of every chain that ends in it.
    pub fn instances_of(&self, class: &str) -> Vec<u32> {
        (0..self.instances.len())
            .filter(|&index| {
                let instance = &self.instances[index];
                instance.class == class || self.chain(&instance.class).is_some_and(|(chain, built_in)| built_in == class || chain.iter().any(|link| link.name == class))
            })
            .map(|index| index as u32)
            .collect()
    }

    /// The problems in the model's lines, its agreed expectations and the drafts of waiting
    /// requests: what can't be read, ids used twice, and names, figures and states that don't fit
    /// the model.
    pub(crate) fn expectation_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut seen: BTreeMap<&str, crate::LinePlace> = BTreeMap::new();
        for line in self.lines() {
            let expectation = line.expectation;
            let pointer = line.place.pointer();
            let mut problem = |at: &str, message: String| problems.push(Problem { pointer: format!("{pointer}{at}"), name: Some(expectation.id.clone()).filter(|id| !id.is_empty()), message });
            if expectation.id.trim().is_empty() {
                problem("/id", "an expectation needs an id, such as `presses-busy`".into());
            } else if expectation.id.trim() != expectation.id || expectation.id.contains(char::is_whitespace) {
                problem("/id", "an expectation's id has no spaces, such as `presses-busy`".into());
            } else if let Some(first) = seen.get(expectation.id.as_str()) {
                let message = match (first, line.place) {
                    (crate::LinePlace::Agreed(first), crate::LinePlace::Agreed(_)) => format!("expectation {first} already has this id"),
                    (crate::LinePlace::Agreed(_), _) => format!("`{}` is an agreed line's id: a draft has an id of its own, and changes an agreed line by naming it in `replaces`", expectation.id),
                    (crate::LinePlace::Draft { request, .. }, _) => format!("a draft of the waiting request `{}` already has this id", self.requests[*request].id),
                };
                problem("/id", message);
            } else {
                seen.insert(&expectation.id, line.place);
            }
            if expectation.text.trim().is_empty() {
                problem("/text", format!("an expectation needs its `text`: {FORM}"));
                continue;
            }
            let read = self.read_layout_rule(&expectation.text).map(|rule| rule.map(drop)).unwrap_or_else(|| self.read_line(&expectation.text).map(drop));
            if let Err(message) = read {
                problem("/text", message);
            }
        }
        problems
    }

    /// Reads a line and checks that it fits this model, without
    /// checking the rest of the model, so a line being written is judged as it will be in the file.
    /// What is wrong with it otherwise, saying at which character where it can't be read. A layout
    /// rule, which no run judges, is for [`Model::read_layout_rule`].
    pub fn read_line(&self, text: &str) -> Result<Check, String> {
        let check = Check::parse(text).map_err(|error| error.to_string())?;
        self.fits(&check)?;
        Ok(check)
    }

    /// Whether a parsed line fits this model: its subject exists and has its figure and state.
    fn fits(&self, check: &Check) -> Result<(), String> {
        let CheckSubject::Named(name) = &check.subject else {
            return Ok(());
        };
        if let Target::Needed(needed) = &check.target {
            if self.instances.iter().any(|instance| &instance.name == name) && self.class(name).is_none() {
                return Err(format!("`{name}` is an instance: a needed line counts the Stations of a class"));
            }
            for share in &needed.mix {
                if !self.is_mu_class(&share.class) {
                    return Err(format!("`{}` isn't an MU class", share.class));
                }
            }
            return self.needed_figures(name, needed).map(|_| ());
        }
        if !self.instances.iter().any(|instance| &instance.name == name) && self.is_mu_class(name) {
            return self.fits_mu_class(check, name);
        }
        let built_in = match check.aggregate {
            Aggregate::One => {
                let Some(index) = self.instances.iter().position(|instance| &instance.name == name) else {
                    let also = if self.class(name).is_some() || crate::BUILT_IN_OBJECT_CLASSES.contains(&name.as_str()) {
                        format!(": `{name}` is a class, which takes `every` or `mean` before it")
                    } else {
                        String::new()
                    };
                    return Err(format!("there is no instance `{name}`{also}"));
                };
                self.chain(&self.instances[index].class).map(|(_, built_in)| built_in)
            }
            Aggregate::Every | Aggregate::Mean => {
                if !crate::BUILT_IN_OBJECT_CLASSES.contains(&name.as_str()) && self.class(name).is_none() {
                    let also = if self.instances.iter().any(|instance| &instance.name == name) { ": it's an instance, which takes no `every` or `mean`" } else { "" };
                    return Err(format!("there is no class `{name}`{also}"));
                }
                self.chain(name).map(|(_, built_in)| built_in)
            }
        };
        // A broken chain is a problem of its own.
        let Some(built_in) = built_in else {
            return Ok(());
        };
        let Some(kind) = kind_of(built_in) else {
            if crate::is_table(built_in) {
                return Err(format!("`{name}` is a table, which has no figures: an expectation names an object MUs go through, a class of them or the model"));
            }
            return Err(format!("`{name}` is an MU class: an expectation names an object, a class of objects or the model"));
        };
        if check.on_entry() {
            return self.fits_entering(check, kind, built_in);
        }
        if check.figure == Figure::OwnAttribute {
            return self.own_target(check).map(|_| ());
        }
        if !has_figure(built_in, check.figure) {
            let names: Vec<&str> = Figure::ALL.iter().filter(|figure| has_figure(built_in, **figure)).map(|figure| figure.name()).collect();
            return Err(format!("{} {built_in} has no `{}`: its figures are {}", crate::article(built_in), check.figure.name(), names.join(", ")));
        }
        if check.is_limit() && !check.figure.limit_kept(kind, check.comparison.upper()) {
            return Err(format!("nothing keeps {} {built_in}'s `{}` at every moment", crate::article(built_in), check.figure.name()));
        }
        if let Target::State(state) = check.target
            && !State::of(built_in).contains(&state) {
                return Err(format!("{} {built_in} is never {}", crate::article(built_in), state.never()));
            }
        Ok(())
    }

    /// Whether a line about an MU class fits (ADR 0036): one of its figures, over a scope it is
    /// read over, the class as a whole.
    fn fits_mu_class(&self, check: &Check, name: &str) -> Result<(), String> {
        if check.aggregate != Aggregate::One {
            return Err(format!("`{name}` is an MU class, whose figures count all its MUs: it takes no `every` or `mean`, such as `{name}.mus now <= 20`"));
        }
        if check.on_entry() {
            return Err(format!("`{name}` is an MU class: `entering_mu` is read on an object MUs enter, such as `Assembly.entering_mu.class = {name}`"));
        }
        if let (Figure::OwnAttribute, Some(read)) = (check.figure, &check.read)
            && self.mu_attributes_of(name).iter().any(|attribute| &attribute.name == read)
        {
            return Err(format!("each MU has a `{read}` of its own: a line reads it as the MU enters an object, such as `Assembly.entering_mu.{read} {} {}`", check.comparison.written(), check.value_text()));
        }
        if !check.figure.of_mu_class() {
            let names: Vec<&str> = Figure::ALL.iter().filter(|figure| figure.of_mu_class()).map(|figure| figure.name()).collect();
            return Err(format!("an MU class has no `{}`: its figures are {}, such as `{name}.mus now <= 20`", check.read_name(), names.join(", ")));
        }
        let scopes = check.figure.mu_class_scopes();
        if !scopes.contains(&check.scope.kind()) {
            let written: Vec<&str> = scopes.iter().map(|scope| scope.written()).collect();
            return Err(format!("an MU class's `{}` is read {}, not {}", check.figure.name(), written.join(" or "), check.scope_text()));
        }
        if check.figure == Figure::EmptyShare && !self.has_carriers(name) {
            return Err(format!("`{name}` carries nothing: neither it nor a class derived from it has a `capacity`, so it has no `empty_share`"));
        }
        Ok(())
    }

    /// Whether a limit on which MUs an object takes fits: MUs enter its object, and it lists MU
    /// classes for `class`, classes of objects or instances for `step`.
    fn fits_entering(&self, check: &Check, kind: ObjectKind, built_in: &str) -> Result<(), String> {
        if kind == ObjectKind::Source {
            return Err(format!("no MU enters a Source, which makes its MUs: `{}` is a limit on the MUs entering a Station, Buffer, Drain or conveyor", check.figure.name()));
        }
        let _ = built_in;
        if matches!(check.figure, Figure::MuAttribute | Figure::Load) {
            return self.entering_value(check).map(|_| ());
        }
        let Target::Names(names) = &check.target else { return Ok(()) };
        if check.figure == Figure::Orientation {
            return Ok(());
        }
        for name in names {
            if check.figure == Figure::MuClass {
                if !self.is_mu_class(name) {
                    return Err(format!("`{name}` isn't an MU class"));
                }
            } else {
                self.step_name(name)?;
            }
        }
        Ok(())
    }

    /// Every line, agreed and drafts alike (`lines`), bound to the model, which must be valid.
    pub fn bound_expectations(&self) -> Vec<Bound> {
        self.lines()
            .into_iter()
            .map(|line| line.expectation)
            .enumerate()
            .filter_map(|(index, expectation)| {
                let mut check = Check::parse(&expectation.text).ok()?;
                if check.figure == Figure::OwnAttribute {
                    check.target = Target::Own(self.own_target(&check).ok()?);
                }
                let needed = match (&check.target, &check.subject) {
                    (Target::Needed(needed), CheckSubject::Named(name)) => Some(self.needed_figures(name, needed)),
                    _ => None,
                };
                let mu_class = match &check.subject {
                    CheckSubject::Named(name) if !self.instances.iter().any(|instance| &instance.name == name) && self.is_mu_class(name) => Some(name.clone()),
                    _ => None,
                };
                let subjects = match (&check.subject, check.aggregate) {
                    _ if mu_class.is_some() => Vec::new(),
                    (CheckSubject::Named(name), _) if needed.is_some() => self.instances_of(name),
                    (CheckSubject::Model, _) => Vec::new(),
                    (CheckSubject::Named(name), Aggregate::One) => self.instances.iter().position(|instance| &instance.name == name).map(|index| index as u32).into_iter().collect(),
                    (CheckSubject::Named(name), _) => self.instances_of(name),
                };
                Some(Bound { index, check, subjects, needed, mu_class })
            })
            .collect()
    }
}

/// What a line about each entering MU's attribute or load compares (ADR 0036), as the engine
/// reads it.
pub(crate) enum EnteringValue {
    Attribute { attribute: crabsim::AttributeId, compare: crabsim::rules::Compare, value: f64 },
    /// The class the load counts, `None` for every MU on it.
    Load { class: Option<String>, compare: crabsim::rules::Compare, value: f64 },
}

impl Model {
    /// Whether a line compares an attribute of the user's own that holds an object (ADR 0044), so
    /// that its value names an instance.
    pub fn compares_object(&self, check: &Check) -> bool {
        matches!(check.figure, Figure::OwnAttribute | Figure::MuAttribute)
            && check.read.as_deref().is_some_and(|name| self.classes.iter().flat_map(|class| class.attributes.own_attributes.iter().flatten()).any(|own| own.name == name && matches!(own.kind, crate::Type::Object(_))))
    }

    /// The value a line about an object's own attribute (ADR 0044) compares it with, read by the
    /// attribute's type, or why it can't be: the subject's class declares no such attribute, or the
    /// value isn't one of its type.
    fn own_target(&self, check: &Check) -> Result<OwnTarget, String> {
        let (Some(subject), Some(read), Target::Typed(value)) = (check.named(), &check.read, &check.target) else { return Err(String::new()) };
        let resolved = match check.aggregate {
            Aggregate::One => self.instances.iter().position(|instance| instance.name == subject).and_then(|index| self.resolve(index)),
            Aggregate::Every | Aggregate::Mean => self.resolve_class(subject),
        };
        // A subject that isn't there, or whose chain of classes is broken, is a problem of its own.
        let Some(resolved) = resolved else { return Err(format!("`{subject}` has no attributes to read")) };
        let table = self.attribute_table();
        let (Some(own), Some(attribute)) = (resolved.own(read), table.id(read)) else {
            let figures: Vec<&str> = Figure::ALL.iter().filter(|figure| has_figure(resolved.built_in, **figure)).map(|figure| figure.name()).collect();
            let guess = crate::suggest::did_you_mean(read, figures.iter().copied().chain(resolved.own.iter().map(|own| own.name.as_str())));
            return Err(format!("`{subject}` has no `{read}`{guess}: it is no figure of {} {}, which are {}, and no class declares it in `own_attributes`", crate::article(resolved.built_in), resolved.built_in, figures.join(", ")));
        };
        if matches!(own.kind, crate::Type::Table | crate::Type::List(_)) {
            return Err(format!("`{read}` is {}, which isn't one value to compare", crate::types::with_article(&own.kind)));
        }
        let held = self.value_compared(&format!("{subject}.{read}"), &own.kind, check.comparison, value, &table)?;
        let mut target = OwnTarget { attribute, kind: own.kind.clone(), value: held, written: value.clone() };
        if target.is_one_of() && check.aggregate == Aggregate::Mean {
            return Err(format!("`{read}` is {}, which has no mean: write `every`", crate::types::with_article(&own.kind)));
        }
        if !target.is_one_of() {
            target.value = target.judged(held);
        }
        Ok(target)
    }

    /// What a line about each entering MU's attribute or load compares, read by the attribute's
    /// type, or why it can't be: no MU class declares the attribute, the value isn't one of its
    /// type, a text no MU holds, a load of a class that isn't one. `Err` with nothing to say for
    /// any other line.
    pub(crate) fn entering_value(&self, check: &Check) -> Result<EnteringValue, String> {
        let Target::Typed(value) = &check.target else { return Err(String::new()) };
        let compare = crate::rules::compare(check.comparison);
        match (check.figure, &check.read) {
            (Figure::MuAttribute, Some(name)) => {
                let table = self.attribute_table();
                let Some((attribute, kind)) = table.id(name).zip(table.kind(name)).filter(|_| self.mus_have(name)) else {
                    // A slip of a read crabsim knows is as likely as one of an attribute's name.
                    let reads = ENTERING_FIGURES.iter().map(|figure| figure.name()).chain(["load"]).chain(table.names.iter().map(String::as_str).filter(|name| self.mus_have(name)));
                    return Err(format!(
                        "no MU class has an attribute `{name}`: `entering_mu.` reads class, step, orientation, lead_time_s, load[.<MU class>] or an attribute{}",
                        crate::suggest::did_you_mean(name, reads)
                    ));
                };
                let value = self.value_compared(&format!("entering_mu.{name}"), kind, check.comparison, value, &table)?;
                Ok(EnteringValue::Attribute { attribute, compare, value })
            }
            (Figure::Load, class) => {
                if let Some(class) = class
                    && !self.is_mu_class(class)
                {
                    return Err(format!("`{class}` isn't an MU class"));
                }
                let count = value.parse::<u32>().map_err(|_| format!("a load is a whole number of MUs, such as `2`, not `{value}`"))?;
                Ok(EnteringValue::Load { class: class.clone(), compare, value: f64::from(count) })
            }
            _ => Err(String::new()),
        }
    }
}

// ---------- Reading values from a run ----------

/// What a run must stop at for its expectations: the start of each `last` stretch, as a time
/// since Init, given the warm-up and the length after it. A stretch longer than the length is
/// left out, and its expectation judged an error.
pub fn snapshot_times(bound: &[Bound], warm_up: SimTime, length: SimTime) -> Vec<SimTime> {
    let mut times: Vec<SimTime> = bound
        .iter()
        .filter_map(|bound| match bound.check.scope {
            Scope::Last(stretch) if stretch <= length => Some((warm_up + length).saturating_sub(stretch)),
            _ => None,
        })
        .collect();
    times.sort();
    times.dedup();
    times
}

/// One expectation's values in one observation: for each subject, by id, or `None` for the model
/// or a class's mean, its value, `None` where it couldn't be read, such as a mean lead time with no
/// MU. A state's value is 1 in the state and 0 otherwise.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Observed {
    pub values: Vec<(Option<u32>, Option<f64>)>,
    /// For a limit, its first violation, once a replay has found it.
    pub violation: Option<Violation>,
}

/// When and by which MU a limit was first broken.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Violation {
    /// The instance's id.
    #[serde(skip)]
    pub object: u32,
    /// Simulated time since Init.
    #[serde(skip)]
    pub time: SimTime,
    /// The MU that broke it, entering the object or leaving into the Drain.
    pub mu: u32,
    /// The value it reached, in the figure's own unit; for which MUs an object takes, 1, the
    /// first MU that broke it.
    pub value: f64,
    /// For which MUs an object takes, the MU's class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// For which MUs an object takes, the MU's current step as it entered, `none` without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// What a run judging a model's expectations watches (ADR 0030): a limit on which MUs an object
/// takes for each subject of each such expectation, which `SimulationRun::watch` takes, and the
/// names to give the first MU that broke one.
#[derive(Debug, Clone, Default)]
pub struct EntryWatches {
    /// The engine's watches, for `SimulationRun::watch`. Empty without such a limit.
    pub list: Vec<crabsim::watch::Watch>,
    /// Each watch's expectation, by its place among those bound, and its subject.
    of: Vec<(usize, u32)>,
    /// Each MU kind's class, by kind.
    classes: Vec<String>,
    /// A name for each destination, by id.
    steps: Vec<String>,
    /// For a "needed" line, by its place among those bound: each count watch's group (a listed
    /// class's place in the mix, or past them every MU) and its place in `list`.
    counted: Vec<(usize, usize, usize)>,
    /// The MU classes the run counts (ADR 0036), for `SimulationRun::count_mu_classes`: every MU
    /// class of a model that carries or has a line about one, the built-in MU first. Empty
    /// otherwise, and the run counts nothing.
    pub mu_classes: Vec<String>,
    /// The MU kinds each of them stands for, its derived classes' included, in the same order.
    pub mu_class_kinds: Vec<Vec<crabsim::MuKindId>>,
}

impl Model {
    /// The watches a run needs for these expectations' limits on which MUs an object takes, in the
    /// order `observe` reads them. Costs building the model once more, and only if there is one.
    pub fn entry_watches(&self, bound: &[Bound]) -> EntryWatches {
        let counts = self.carries_mus() || bound.iter().any(|bound| bound.mu_class.is_some());
        if !counts && !bound.iter().any(|bound| bound.check.on_entry() || bound.check.is_needed()) {
            return EntryWatches::default();
        }
        let ids = crate::build::ids(self);
        let mut watches = EntryWatches { classes: ids.mu_classes.clone(), steps: ids.destination_names(), ..EntryWatches::default() };
        if counts {
            // A class without MUs in this model stands for no kind, and counts nothing.
            watches.mu_classes = self.mu_classes().into_iter().map(str::to_string).collect();
            watches.mu_class_kinds = watches.mu_classes.iter().map(|class| ids.kinds.get(class).cloned().unwrap_or_default()).collect();
        }
        for (place, bound) in bound.iter().enumerate().filter(|(_, bound)| bound.check.is_needed()) {
            let Target::Needed(needed) = &bound.check.target else { continue };
            // Each listed class's MUs entering each Station, then every MU entering it.
            let groups: Vec<Vec<crabsim::MuKindId>> = needed.mix.iter().map(|share| ids.kinds.get(&share.class).cloned().unwrap_or_default()).chain(std::iter::once(Vec::new())).collect();
            for (group, kinds) in groups.into_iter().enumerate() {
                // A class with no MU kind counts nothing: listing a kind no MU has keeps it from
                // counting every MU.
                let kinds = if kinds.is_empty() && group < needed.mix.len() { vec![crabsim::MuKindId::MAX] } else { kinds };
                for &subject in &bound.subjects {
                    watches.list.push(crabsim::watch::Watch { object: subject, watched: crabsim::watch::Watched::Count(kinds.clone()), inside: true });
                    watches.of.push((place, subject));
                    watches.counted.push((place, group, watches.list.len() - 1));
                }
            }
        }
        for (place, bound) in bound.iter().enumerate().filter(|(_, bound)| bound.check.on_entry()) {
            if let Ok(value) = self.entering_value(&bound.check) {
                let watched = match value {
                    EnteringValue::Attribute { attribute, compare, value } => crabsim::watch::Watched::Attribute { attribute, compare, value },
                    // A class without MUs in this model stands for no kind at all.
                    EnteringValue::Load { class, compare, value } => {
                        let kinds = class.map_or_else(Vec::new, |class| ids.kinds.get(&class).cloned().unwrap_or_else(|| vec![crabsim::MuKindId::MAX]));
                        crabsim::watch::Watched::Load { kinds, compare, value }
                    }
                };
                for &subject in &bound.subjects {
                    watches.list.push(crabsim::watch::Watch { object: subject, watched: watched.clone(), inside: true });
                    watches.of.push((place, subject));
                }
                continue;
            }
            let Target::Names(names) = &bound.check.target else { continue };
            if bound.check.figure == crabsim::figures::Figure::Orientation {
                // `= crosswise` and `!= lengthwise` want each MU crosswise, the others lengthwise.
                let crosswise = names.first().is_some_and(|name| name == "crosswise") == (bound.check.comparison == Comparison::In);
                for &subject in &bound.subjects {
                    watches.list.push(crabsim::watch::Watch { object: subject, watched: crabsim::watch::Watched::Crosswise, inside: crosswise });
                    watches.of.push((place, subject));
                }
                continue;
            }
            let watched = if bound.check.figure == crabsim::figures::Figure::MuClass {
                let mut kinds: Vec<crabsim::MuKindId> = names.iter().flat_map(|name| ids.kinds.get(name).cloned().unwrap_or_default()).collect();
                kinds.sort_unstable();
                kinds.dedup();
                crabsim::watch::Watched::Class(kinds)
            } else {
                let destinations = ids.destinations.iter().map(|(name, id)| (name.as_str(), *id)).collect();
                crabsim::watch::Watched::Step(self.step_destinations(names, &destinations))
            };
            for &subject in &bound.subjects {
                watches.list.push(crabsim::watch::Watch { object: subject, watched: watched.clone(), inside: bound.check.comparison == Comparison::In });
                watches.of.push((place, subject));
            }
        }
        watches
    }
}

impl EntryWatches {
    /// What a "needed" line's watches counted over its Stations: each listed class's MUs, then
    /// every MU, `None` where the run wasn't given its watches.
    fn counts(&self, place: usize, groups: usize, end: &RunState) -> Option<Vec<f64>> {
        let mut counts = vec![0.0; groups];
        let mut any = false;
        for &(_, group, at) in self.counted.iter().filter(|(of, _, _)| *of == place) {
            counts[group] += end.watches.get(at)?.breaks as f64;
            any = true;
        }
        any.then_some(counts)
    }

    /// The value of the expectation at `place` for `subject` in a run's end state: the MUs that
    /// broke it, and the first, `None` where the run wasn't given its watch.
    fn read(&self, place: usize, subject: u32, end: &RunState) -> Option<(f64, Option<Violation>)> {
        let at = self.of.iter().position(|&of| of == (place, subject))?;
        let state = end.watches.get(at)?;
        let violation = state.first.map(|first| Violation {
            object: first.object,
            time: first.time,
            mu: first.mu,
            value: 1.0,
            class: Some(self.classes.get(usize::from(first.kind)).cloned().unwrap_or_default()),
            step: Some(self.steps.get(usize::from(first.step)).cloned().unwrap_or_else(|| "none".into())),
        });
        Some((state.breaks as f64, violation))
    }
}

/// Each expectation's values at the end of an observation, from its last state and the states at
/// its `snapshot_times`, by time, and for which MUs an object takes, from what the run's
/// `watches` saw, with the first MU that broke it.
pub fn observe(bound: &[Bound], end: &RunState, snapshots: &BTreeMap<SimTime, RunState>, warm_up: SimTime, length: SimTime, watches: &EntryWatches) -> Vec<Observed> {
    bound
        .iter()
        .enumerate()
        .map(|(place, bound)| {
            let check = &bound.check;
            if let Target::Needed(needed) = &check.target {
                // Each listed class's MUs entering the Stations, then every MU.
                let values = match watches.counts(place, needed.mix.len() + 1, end) {
                    Some(counts) => counts.into_iter().map(|count| (None, Some(count))).collect(),
                    None => vec![(None, None)],
                };
                return Observed { values, violation: None };
            }
            if check.on_entry() {
                let read: Vec<(u32, Option<(f64, Option<Violation>)>)> = bound.subjects.iter().map(|&id| (id, watches.read(place, id, end))).collect();
                let violation = read.iter().filter_map(|(_, read)| read.as_ref()?.1.clone()).min_by_key(|violation| violation.time);
                let values = read.into_iter().map(|(id, read)| (Some(id), read.map(|(value, _)| value))).collect();
                return Observed { values, violation };
            }
            if let Some(class) = &bound.mu_class {
                let figures = watches.mu_classes.iter().position(|counted| counted == class).and_then(|at| end.mu_classes.get(at));
                let value = figures.and_then(|figures| check.figure.mu_class_value(figures, check.scope, check.comparison.upper()));
                return Observed { values: vec![(None, value)], violation: None };
            }
            let start = match check.scope {
                Scope::Last(stretch) if stretch <= length => snapshots.get(&((warm_up + length).saturating_sub(stretch))),
                _ => None,
            };
            let read = |id: u32| -> Option<f64> {
                if let Target::Own(own) = &check.target {
                    let its = end.object_attributes.iter().find(|of| of.object == id)?;
                    return its.values.iter().find(|(attribute, _)| *attribute == own.attribute).map(|(_, held)| own.judged(*held));
                }
                let object = &end.objects[id as usize];
                match check.scope {
                    Scope::SinceStart => check.figure.value(object),
                    Scope::Last(_) => check.figure.value_over(&start?.objects[id as usize], object),
                    Scope::Always => check.figure.extreme(object, check.comparison.upper()),
                    Scope::Now => match &check.target {
                        Target::State(state) => Some(if state_name(object) == state.name() { 1.0 } else { 0.0 }),
                        Target::Number { .. } | Target::Names(_) | Target::Needed(_) | Target::Typed(_) | Target::Own(_) => check.figure.value(object),
                    },
                }
            };
            let values = match (&check.subject, check.aggregate) {
                (CheckSubject::Model, _) => {
                    let value = match check.scope {
                        Scope::SinceStart => check.figure.model_value(&end.objects),
                        Scope::Last(_) => start.and_then(|start| check.figure.model_value_over(&start.objects, &end.objects)),
                        Scope::Always => check.figure.model_extreme(&end.objects, check.comparison.upper()),
                        Scope::Now => None,
                    };
                    vec![(None, value)]
                }
                (_, Aggregate::Mean) => {
                    let values: Vec<f64> = bound.subjects.iter().filter_map(|&id| read(id)).collect();
                    vec![(None, (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64))]
                }
                _ => bound.subjects.iter().map(|&id| (Some(id), read(id))).collect(),
            };
            Observed { values, violation: None }
        })
        .collect()
}

/// The limits an observation broke whose first violation a replay must find, by their place in
/// `bound`: those whose value fails, but for which MUs an object takes, which the run found itself.
pub fn broken_limits(bound: &[Bound], observed: &[Observed]) -> Vec<usize> {
    (0..bound.len())
        .filter(|&at| {
            let check = &bound[at].check;
            // Nothing replays a class's MUs to the moment they were too many: its value says it.
            check.is_limit() && !check.on_entry() && bound[at].mu_class.is_none() && observed[at].values.iter().any(|(_, value)| value.is_some_and(|value| !check.judged_by().holds(value, check.limit())))
        })
        .collect()
}

/// Runs an observation again to find where each broken limit was first broken: the same model,
/// seed and warm-up, recording only MUs coming and going, stopping once every one is found or the
/// observation's end is reached. Only an observation that broke a limit pays for this.
pub fn first_violations(description: &ModelDescription, seed: u64, deterministic: bool, warm_up: SimTime, length: SimTime, limits: &[&Bound]) -> Vec<Option<Violation>> {
    let mut found = vec![None; limits.len()];
    if limits.is_empty() {
        return found;
    }
    let mut run = if deterministic { description.build_deterministic(seed) } else { description.build(seed) };
    if run.init().is_err() || run.advance_to(warm_up).is_err() {
        return found;
    }
    if warm_up > SimTime::ZERO {
        run.clear_statistics();
    }
    let state = run.state();
    let mut held: Vec<i64> = state.objects.iter().map(|object| object.contents.len() as i64).collect();
    run.set_recording(Recording::only(&[OccurrenceType::MuCreated, OccurrenceType::MuMoved, OccurrenceType::MuLeft]));
    let end = warm_up + length;
    loop {
        let Ok(advance) = run.advance_bounded(end, 100_000) else {
            return found;
        };
        for occurrence in &advance.occurrences {
            let (mu, entered, lead_time) = match occurrence.kind {
                OccurrenceKind::MuCreated { mu_id, at, .. } => {
                    held[at as usize] += 1;
                    (mu_id, at, None)
                }
                OccurrenceKind::MuMoved { mu_id, from, to } => {
                    held[from as usize] -= 1;
                    held[to as usize] += 1;
                    (mu_id, to, None)
                }
                OccurrenceKind::MuLeft { mu_id, at, lead_time } => {
                    held[at as usize] -= 1;
                    (mu_id, at, Some(lead_time))
                }
                _ => continue,
            };
            for (place, limit) in limits.iter().enumerate() {
                if found[place].is_some() {
                    continue;
                }
                let watched = matches!(limit.check.subject, CheckSubject::Model) || limit.subjects.contains(&entered);
                let value = match (limit.check.figure, lead_time) {
                    (Figure::Mus, None) => held[entered as usize] as f64,
                    (Figure::LeadTime, Some(lead_time)) => lead_time.as_secs_f64(),
                    _ => continue,
                };
                if watched && !limit.check.comparison.holds(value, limit.check.limit()) {
                    found[place] = Some(Violation { object: entered, time: occurrence.time, mu, value, class: None, step: None });
                }
            }
        }
        if advance.reached || found.iter().all(Option::is_some) {
            return found;
        }
    }
}

// ---------- Verdicts ----------

/// What crabsim says of an expectation (ADR 0030), as SysML's verdicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Met,
    /// An experiment's 95% interval straddles the limit: more observations would tell.
    Undecided,
    /// It couldn't be judged, such as a figure with no value.
    Error,
    NotMet,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Met => "met",
            Verdict::Undecided => "undecided",
            Verdict::Error => "error",
            Verdict::NotMet => "not met",
        }
    }
}

/// One subject's judgement over an experiment's observations.
#[derive(Debug, Clone, PartialEq)]
pub struct SubjectJudgement {
    /// The instance's id, or `None` for the model or a class's mean.
    pub subject: Option<u32>,
    pub verdict: Verdict,
    /// The mean over the observations with a value.
    pub mean: Option<f64>,
    /// The mean's 95% interval, from two observations on.
    pub ci95: Option<[f64; 2]>,
    /// For a limit, the extreme it reached in any observation.
    pub extreme: Option<f64>,
    /// Why it is an error.
    pub why: Option<String>,
    /// About how many observations in all would decide an undecided one.
    pub observations_needed: Option<u32>,
}

/// An expectation's judgement.
#[derive(Debug, Clone, PartialEq)]
pub struct Judgement {
    pub verdict: Verdict,
    pub subjects: Vec<SubjectJudgement>,
    /// For a limit, the first violation of the first observation that broke it, with that
    /// observation's number from 1.
    pub violation: Option<(u32, Violation)>,
    /// What to do next, such as running more observations.
    pub advice: Option<String>,
}

/// Judges an expectation over the observations of a run, each with its values, `deterministic`
/// for a run without randomness, where one observation decides. With one observation of a run
/// with randomness the verdict holds for that observation: met so far.
pub fn judge(bound: &Bound, observations: &[Observed], deterministic: bool, length: SimTime) -> Judgement {
    let check = &bound.check;
    if let Target::Needed(needed) = &check.target {
        return judge_needed(bound, needed, observations);
    }
    if let Scope::Last(stretch) = check.scope
        && stretch > length {
            let why = format!("the run measured {} after its warm-up, shorter than the last {}", format_time(length), format_time(stretch));
            return Judgement { verdict: Verdict::Error, subjects: vec![error_judgement(None, why.clone())], violation: None, advice: Some("run it longer, or shorten the stretch".into()) };
        }
    if observations.is_empty() {
        return Judgement { verdict: Verdict::Error, subjects: Vec::new(), violation: None, advice: Some("no observation ran to its end".into()) };
    }
    let subjects: Vec<Option<u32>> = observations[0].values.iter().map(|(subject, _)| *subject).collect();
    if subjects.is_empty() {
        let why = "the class has no instances".to_string();
        return Judgement { verdict: Verdict::Error, subjects: vec![error_judgement(None, why)], violation: None, advice: None };
    }
    let judged: Vec<SubjectJudgement> = subjects
        .iter()
        .enumerate()
        .map(|(place, &subject)| {
            let values: Vec<Option<f64>> = observations.iter().map(|observed| observed.values.get(place).and_then(|(_, value)| *value)).collect();
            judge_subject(check, subject, &values, deterministic)
        })
        .collect();
    // Not met outranks an error, an error being undecided, and that being met.
    let verdict = judged.iter().map(|subject| subject.verdict).max().unwrap_or(Verdict::Error);
    let violation = observations.iter().enumerate().find_map(|(k, observed)| observed.violation.clone().map(|violation| (k as u32 + 1, violation)));
    let advice = match verdict {
        Verdict::Undecided => {
            let needed = judged.iter().filter_map(|subject| subject.observations_needed).max();
            Some(match needed {
                Some(needed) if needed > crate::agree::MAX_OBSERVATIONS => {
                    "its figure lies too close to its limit for 10,000 observations to decide it: change the model, or ask the user about the limit".into()
                }
                Some(needed) => format!("run more observations: about {needed} in all would decide it"),
                None => "run more observations".into(),
            })
        }
        Verdict::Met | Verdict::NotMet if observations.len() == 1 && !deterministic && !check.is_limit() => {
            Some("one observation of a run with randomness: so far. Run an experiment of 10 or more to judge it".into())
        }
        _ => None,
    };
    Judgement { verdict, subjects: judged, violation, advice }
}

/// Judges a "needed" line: not met when the class hasn't exactly as many Stations as needed, or
/// when the mix entering them over every observation drifts from the line's by more than its
/// tolerance, naming both mixes.
fn judge_needed(bound: &Bound, needed: &crate::needed::Needed, observations: &[Observed]) -> Judgement {
    let error = |why: String| Judgement { verdict: Verdict::Error, subjects: vec![error_judgement(None, why)], violation: None, advice: None };
    let figures = match &bound.needed {
        Some(Ok(figures)) => figures,
        Some(Err(why)) => return error(why.clone()),
        None => return error("the model wasn't read for what it needs".into()),
    };
    if observations.is_empty() {
        return Judgement { verdict: Verdict::Error, subjects: Vec::new(), violation: None, advice: Some("no observation ran to its end".into()) };
    }
    let name = bound.check.named().unwrap_or_default();
    let groups = needed.mix.len() + 1;
    let mut counts = vec![0.0; groups];
    for observed in observations {
        if observed.values.len() != groups {
            return error(format!("the MUs entering {name} weren't counted"));
        }
        for (sum, (_, value)) in counts.iter_mut().zip(&observed.values) {
            *sum += value.unwrap_or_default();
        }
    }
    let total = counts[groups - 1];
    let mut findings = Vec::new();
    let mut verdict = Verdict::Met;
    if figures.count as u64 != figures.needed {
        verdict = Verdict::NotMet;
        findings.push(format!("{name} has {} Station{}, {} needed: {}", figures.count, if figures.count == 1 { "" } else { "s" }, figures.needed, figures.working(needed)));
    }
    if total <= 0.0 {
        if verdict == Verdict::Met {
            return error(format!("no MU entered {name}, so its mix can't be judged"));
        }
    } else {
        let listed: f64 = counts[..groups - 1].iter().sum();
        let observed: Vec<f64> = counts[..groups - 1].iter().map(|count| count / total).chain(std::iter::once(((total - listed) / total).max(0.0))).collect();
        let line = crate::needed::NeededFigures::line_shares(needed);
        let drift = observed.iter().zip(&line).map(|(seen, wanted)| (seen - wanted).abs()).fold(0.0, f64::max);
        if drift > bound.check.drift() + 1e-9 {
            verdict = Verdict::NotMet;
            findings.push(format!(
                "the mix entering {name} was {}, the line's is {}: the line may have to change with the input",
                figures.mix_words(needed, &observed),
                figures.mix_words(needed, &line)
            ));
        }
    }
    let advice = (!findings.is_empty()).then(|| findings.join("; "));
    let judged = SubjectJudgement { subject: None, verdict, mean: Some(figures.count as f64), ci95: None, extreme: None, why: None, observations_needed: None };
    Judgement { verdict, subjects: vec![judged], violation: None, advice }
}

fn error_judgement(subject: Option<u32>, why: String) -> SubjectJudgement {
    SubjectJudgement { subject, verdict: Verdict::Error, mean: None, ci95: None, extreme: None, why: Some(why), observations_needed: None }
}

fn judge_subject(check: &Check, subject: Option<u32>, values: &[Option<f64>], deterministic: bool) -> SubjectJudgement {
    let missing = values.iter().filter(|value| value.is_none()).count();
    if missing > 0 {
        let why = if missing == values.len() {
            format!("`{}` has no value: nothing it counts happened", check.read_name())
        } else {
            format!("`{}` has no value in {missing} of {} observations", check.read_name(), values.len())
        };
        return error_judgement(subject, why);
    }
    let values: Vec<f64> = values.iter().map(|value| value.expect("none missing")).collect();
    let (comparison, limit) = (check.judged_by(), check.limit());
    let n = values.len();
    let mean = values.iter().sum::<f64>() / n as f64;
    let judged = |verdict, ci95, extreme, observations_needed| SubjectJudgement { subject, verdict, mean: Some(mean), ci95, extreme, why: None, observations_needed };
    // A limit is broken if any observation broke it, and a state is judged by observation.
    if check.is_limit() {
        let upper = check.comparison.upper();
        let extreme = values.iter().copied().reduce(if upper { f64::max } else { f64::min }).expect("one value at least");
        let verdict = if comparison.holds(extreme, limit) { Verdict::Met } else { Verdict::NotMet };
        return judged(verdict, None, Some(extreme), None);
    }
    // A tolerance's band is met by a value inside it, and over an experiment by an interval inside
    // it: the model's mean is within it, whatever the spread.
    if let Some((low_edge, high_edge)) = check.band() {
        let inside = |value: f64| (low_edge..=high_edge).contains(&value);
        if n == 1 || deterministic {
            let verdict = if values.iter().all(|&value| inside(value)) { Verdict::Met } else { Verdict::NotMet };
            return judged(verdict, None, None, None);
        }
        let half = half_width(&values, mean);
        let (low, high) = (mean - half, mean + half);
        let verdict = if inside(low) && inside(high) {
            Verdict::Met
        } else if high < low_edge || low > high_edge {
            Verdict::NotMet
        } else {
            Verdict::Undecided
        };
        // The nearer edge decides it once the interval no longer reaches across it.
        let distance = if inside(mean) { (mean - low_edge).min(high_edge - mean) } else { (low_edge - mean).max(mean - high_edge) };
        return judged(verdict, Some([low, high]), None, observations_needed(verdict, n, half, distance));
    }
    // Equality is exact, so it is judged observation by observation, as a state is.
    if matches!(check.target, Target::State(_)) || matches!(comparison, Comparison::Equal | Comparison::NotEqual) {
        let holding = values.iter().filter(|&&value| comparison.holds(value, limit)).count();
        let verdict = if holding == n { Verdict::Met } else if holding == 0 { Verdict::NotMet } else { Verdict::Undecided };
        return judged(verdict, None, None, None);
    }
    if n == 1 || deterministic {
        let verdict = if values.iter().all(|&value| comparison.holds(value, limit)) { Verdict::Met } else { Verdict::NotMet };
        return judged(verdict, None, None, None);
    }
    let half = half_width(&values, mean);
    let (low, high) = (mean - half, mean + half);
    let verdict = match comparison {
        Comparison::AtLeast | Comparison::Above if comparison.holds(low, limit) => Verdict::Met,
        Comparison::AtLeast | Comparison::Above if !comparison.holds(high, limit) => Verdict::NotMet,
        Comparison::AtMost | Comparison::Below if comparison.holds(high, limit) => Verdict::Met,
        Comparison::AtMost | Comparison::Below if !comparison.holds(low, limit) => Verdict::NotMet,
        _ => Verdict::Undecided,
    };
    judged(verdict, Some([low, high]), None, observations_needed(verdict, n, half, (mean - limit).abs()))
}

/// Half the width of the 95% interval of the mean of two or more values.
fn half_width(values: &[f64], mean: f64) -> f64 {
    let n = values.len();
    let variance = values.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
    crabsim::statistics::t_quantile(n - 1) * (variance / n as f64).sqrt()
}

/// About how many observations in all would decide an undecided verdict: the interval narrows as
/// one over the root of the observations, so enough of them to bring its half-width under the
/// mean's distance from what decides it. A mean right on it needs more than anyone can run.
fn observations_needed(verdict: Verdict, n: usize, half: f64, distance: f64) -> Option<u32> {
    (verdict == Verdict::Undecided && half > 0.0).then(|| {
        let ratio = half / distance; // Infinite on the limit, and then as many as a u32 holds.
        ((n as f64 * ratio * ratio).ceil().min(f64::from(u32::MAX)) as u32).max(n as u32 + 1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_and_writes_back_in_its_canonical_form() {
        for (typed, canonical) in [
            ("every Press.working_share since start >= 60%", "every Press.working_share since start >= 60%"),
            ("  mean   Press.throughput_per_hour   since  start >=4000/h", "mean Press.throughput_per_hour since start >= 4000/h"),
            ("Buffer X.mus always <= 20", "Buffer X.mus always <= 20"),
            ("Line 1.2 Mill.idle_share last 1h < 12.50%", "Line 1.2 Mill.idle_share last 1h < 12.5%"),
            ("model.mean_lead_time_s since start <= 1:30:00", "model.mean_lead_time_s since start <= 01:30:00"),
            ("Drain.lead_time_s always <= 90s", "Drain.entering_mu.lead_time_s <= 90s"),
            ("Press.mean_lead_time_s since start <= 300", "Press.mean_lead_time_s since start <= 300s"),
            ("Press.mean_lead_time_s since start <= 300s", "Press.mean_lead_time_s since start <= 300s"),
            ("Press.mean_lead_time_s since start <= 5min", "Press.mean_lead_time_s since start <= 5min"),
            ("Press.idle_share last 300 < 20%", "Press.idle_share last 300s < 20%"),
            ("Press.idle_share last 1.5d < 20%", "Press.idle_share last 1.5d < 20%"),
            ("Press.idle_share last 1d < 20%", "Press.idle_share last 1d < 20%"),
            ("Mill.state now != failed", "Mill.state now != failed"),
        ] {
            let check = Check::parse(typed).unwrap_or_else(|error| panic!("{typed}: {error}"));
            assert_eq!(check.text(), canonical);
            assert_eq!(Check::parse(canonical).unwrap(), check);
        }
        let check = Check::parse("Line 1.2 Mill.idle_share last 1h < 12.5%").unwrap();
        assert_eq!(check.subject, CheckSubject::Named("Line 1.2 Mill".into()));
        assert_eq!(check.scope, Scope::Last(SimTime::from_secs(3600)));
        assert_eq!(check.target, Target::Number { value: 0.125, written: "12.5%".into() });
    }

    #[test]
    fn a_line_that_doesnt_read_says_where() {
        for (typed, at, part) in [
            ("Press.working_share since start >= 60", 36, "percentage"),
            ("Press.busy since start >= 60%", 1, "no figure"),
            ("Press.working_share lately >= 60%", 21, "time scope"),
            ("Press.max_mus last 1h <= 3", 15, "read since start"),
            ("mean Buffer.mus always <= 3", 17, "every"),
            ("Mill.state now >= busy", 16, "= or !="),
            ("model.working_share since start >= 50%", 7, "the model has no"),
            ("Mill.working_share since start >= ", 35, "ends before"),
        ] {
            let error = Check::parse(typed).expect_err(typed);
            assert_eq!(error.at, at, "{typed}: {error}");
            assert!(error.message.contains(part), "{typed}: {error}");
        }
    }

    #[test]
    fn a_tolerance_follows_an_equals_value_in_the_figures_unit_or_as_a_share_of_it() {
        for (typed, canonical, band) in [
            ("Drain.throughput_per_hour since start = 4100/d ± 3%", "Drain.throughput_per_hour since start = 4100/d ± 3%", (4100.0 / 24.0 * 0.97, 4100.0 / 24.0 * 1.03)),
            ("Drain.throughput_per_hour since start = 170/h +- 10/h", "Drain.throughput_per_hour since start = 170/h ± 10/h", (160.0, 180.0)),
            ("Press.working_share since start = 70% +/- 5%", "Press.working_share since start = 70% ± 5%", (0.65, 0.75)),
            ("model.mean_lead_time_s last 8h = 5min±30s", "model.mean_lead_time_s last 8h = 5min ± 30s", (270.0, 330.0)),
            ("Drain.mus_in since start = 2000 ± 2.5%", "Drain.mus_in since start = 2000 ± 2.5%", (1950.0, 2050.0)),
            ("Buffer.mean_mus since start = 4 ± 0.5", "Buffer.mean_mus since start = 4 ± 0.5", (3.5, 4.5)),
        ] {
            let check = Check::parse(typed).unwrap_or_else(|error| panic!("{typed}: {error}"));
            assert_eq!(check.text(), canonical);
            assert_eq!(Check::parse(canonical).unwrap(), check);
            let (low, high) = check.band().unwrap();
            assert!((low - band.0).abs() < 1e-9 && (high - band.1).abs() < 1e-9, "{typed}: {low} to {high}");
        }
        assert_eq!(Check::parse("Drain.mus_in since start = 2000").unwrap().band(), None);
        for (typed, at, part) in [
            ("Drain.mus_in since start >= 2000 ± 3%", 34, "goes with `=`"),
            ("Drain.mus_in since start != 2000 ± 3%", 34, "goes with `=`"),
            ("Mill.state now = busy ± 1", 23, "no tolerance"),
            ("Drain.mus_in since start = 2000 ± ", 35, "before its tolerance"),
            ("Drain.mus_in since start = 2000 ± 0", 35, "more than 0"),
            ("Drain.throughput_per_hour since start = 170/h ± 10", 49, "percentage of the value"),
            ("Press.working_share since start = 70% ± 5", 41, "percentage points"),
        ] {
            let error = Check::parse(typed).expect_err(typed);
            assert_eq!(error.at, at, "{typed}: {error}");
            assert!(error.message.contains(part), "{typed}: {error}");
        }
    }

    #[test]
    fn a_reference_figure_is_met_once_its_interval_lies_within_its_tolerance() {
        let day = SimTime::from_secs(86_400);
        let reference = bound("Drain.throughput_per_hour since start = 100/h ± 5%");
        // One observation, or a deterministic run, decides by its value.
        assert_eq!(judge(&reference, &observed(&[104.0]), true, day).verdict, Verdict::Met);
        assert_eq!(judge(&reference, &observed(&[106.0]), true, day).verdict, Verdict::NotMet);
        // The mean inside, its interval too.
        assert_eq!(judge(&reference, &observed(&[99.0, 101.0, 100.5, 99.5, 100.0]), false, day).verdict, Verdict::Met);
        // Wholly outside.
        assert_eq!(judge(&reference, &observed(&[110.0, 112.0, 111.0, 109.0, 110.5]), false, day).verdict, Verdict::NotMet);
        assert_eq!(judge(&reference, &observed(&[88.0, 90.0, 89.0, 91.0, 90.5]), false, day).verdict, Verdict::NotMet);
        // The mean inside but the interval reaching past an edge: more observations would tell.
        let straddling = judge(&reference, &observed(&[96.0, 106.0, 101.0, 98.0, 104.0]), false, day);
        assert_eq!(straddling.verdict, Verdict::Undecided);
        assert!(straddling.subjects[0].observations_needed.unwrap() > 5);
        assert!(straddling.advice.unwrap().contains("more observations"));
        // Equal without a tolerance is still judged observation by observation.
        let exact = bound("Drain.mus_in since start = 3");
        assert_eq!(judge(&exact, &observed(&[3.0, 3.0, 4.0]), false, day).verdict, Verdict::Undecided);
    }

    fn bound(text: &str) -> Bound {
        Bound { index: 0, check: Check::parse(text).unwrap(), subjects: vec![0], needed: None, mu_class: None }
    }

    fn observed(values: &[f64]) -> Vec<Observed> {
        values.iter().map(|&value| Observed { values: vec![(Some(0), Some(value))], violation: None }).collect()
    }

    #[test]
    fn an_experiment_is_undecided_while_its_interval_straddles_the_limit() {
        let day = SimTime::from_secs(86_400);
        let expectation = bound("Mill.working_share since start >= 60%");
        let straddling = judge(&expectation, &observed(&[0.55, 0.62, 0.66, 0.58, 0.64]), false, day);
        assert_eq!(straddling.verdict, Verdict::Undecided);
        assert!(straddling.advice.unwrap().contains("more observations"));
        let needed = straddling.subjects[0].observations_needed.unwrap();
        assert!(needed > 5, "{needed}");
        // The same spread around a mean further above the limit decides it.
        assert_eq!(judge(&expectation, &observed(&[0.65, 0.72, 0.76, 0.68, 0.74]), false, day).verdict, Verdict::Met);
        assert_eq!(judge(&expectation, &observed(&[0.45, 0.52, 0.56, 0.48, 0.54]), false, day).verdict, Verdict::NotMet);
        // One observation decides a deterministic run, and says "so far" for a random one.
        assert_eq!(judge(&expectation, &observed(&[0.61]), true, day), Judgement { advice: None, ..judge(&expectation, &observed(&[0.61]), true, day) });
        assert!(judge(&expectation, &observed(&[0.61]), false, day).advice.unwrap().contains("so far"));
    }

    /// No one can run more than 10,000 observations: beyond that the advice is another one, and a
    /// mean right on its limit is the closest of all.
    #[test]
    fn a_figure_too_close_to_its_limit_isnt_told_to_run_more() {
        let expectation = bound("Mill.working_share since start >= 60%");
        let around = |distance: f64| judge(&expectation, &observed(&[-0.05, 0.02, 0.06, -0.02, -0.01].map(|off| 0.6 + distance + off)), false, SimTime::from_secs(86_400));
        let (below, above, on) = (around(0.00117), around(0.00115), around(0.0));
        assert!((9_000..=10_000).contains(&below.subjects[0].observations_needed.unwrap()), "{below:?}");
        assert!(below.advice.unwrap().starts_with("run more observations: about 9"));
        assert!((10_001..11_000).contains(&above.subjects[0].observations_needed.unwrap()), "{above:?}");
        for too_close in [above, on] {
            assert_eq!(too_close.verdict, Verdict::Undecided);
            assert!(too_close.advice.unwrap().contains("too close to its limit for 10,000 observations"));
        }
    }

    #[test]
    fn a_limit_is_broken_if_any_observation_broke_it() {
        let day = SimTime::from_secs(86_400);
        let limit = bound("Buffer.mus always <= 20");
        assert_eq!(judge(&limit, &observed(&[12.0, 20.0, 15.0]), false, day).verdict, Verdict::Met);
        let broken = judge(&limit, &observed(&[12.0, 21.0, 15.0]), false, day);
        assert_eq!(broken.verdict, Verdict::NotMet);
        assert_eq!(broken.subjects[0].extreme, Some(21.0));
    }

    #[test]
    fn a_missing_value_or_too_long_a_stretch_is_an_error() {
        let hour = SimTime::from_secs(3600);
        let lead = bound("Drain.mean_lead_time_s since start <= 2h");
        let none = vec![Observed { values: vec![(Some(0), None)], violation: None }];
        assert_eq!(judge(&lead, &none, false, hour).verdict, Verdict::Error);
        let stretch = bound("Drain.mus_in last 2h >= 3");
        assert_eq!(judge(&stretch, &observed(&[4.0]), false, hour).verdict, Verdict::Error);
    }
}
