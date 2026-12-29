//! An expectation as the fields it is chosen in and the columns it is read in (ADR 0045): what it
//! is about, a figure of that, a comparison, a value and the time it is read over. Fields write
//! the line a person or an agent would type and read one back (`crabsim_model::expect::Check`), so
//! the file, the tools and the window say the same. Plain Rust with no egui types, so it is tested
//! without a window.

use crate::figures;
use crate::pick::Entry;
use crabsim::figures::{Figure, Scope, ScopeKind, Unit};
use crabsim_model::expect::{self, Aggregate, Check, CheckSubject, Comparison};
use crabsim_model::{own_name, Model, State, Type};

/// The model as a whole: every Drain together.
pub const MODEL: &str = "model";

/// What stands before a line's class: each of its objects, or their mean.
const EVERY: &str = "every ";
const MEAN: &str = "mean ";

/// The comparisons in the order the menu gives them.
pub const COMPARISONS: [Comparison; 6] = [Comparison::AtLeast, Comparison::AtMost, Comparison::Above, Comparison::Below, Comparison::Equal, Comparison::NotEqual];

/// A comparison in words.
pub fn in_words(comparison: Comparison) -> &'static str {
    match comparison {
        Comparison::AtLeast => "at least",
        Comparison::AtMost => "at most",
        Comparison::Above => "more than",
        Comparison::Below => "less than",
        Comparison::Equal => "equal to",
        Comparison::NotEqual => "not equal to",
        Comparison::In => "one of",
        Comparison::NotIn => "none of",
    }
}

/// The time a figure is read over, as the menu says it.
pub fn over_in_words(over: ScopeKind) -> &'static str {
    match over {
        ScopeKind::SinceStart => "over the whole run",
        ScopeKind::Always => "at every moment",
        ScopeKind::Last => "in the last",
        ScopeKind::Now => "at the end",
    }
}

/// The times in the order the menu gives them.
const OVERS: [ScopeKind; 4] = [ScopeKind::SinceStart, ScopeKind::Always, ScopeKind::Last, ScopeKind::Now];

/// An attribute of one's own that a line is about (ADR 0044).
#[derive(Debug, Clone, PartialEq)]
pub struct OwnFigure {
    pub name: String,
    /// Its type, as the model has it: unknown for a line just read, until `Fields::settle`.
    pub kind: Option<Type>,
}

/// Whether a value of `kind` has no order, so that it is only equal to another or not.
fn is_one_of(kind: &Type) -> bool {
    matches!(kind, Type::Bool | Type::String | Type::Enum(_) | Type::Object(_))
}

/// A line's fields, as typed and chosen so far.
#[derive(Debug, Clone, PartialEq)]
pub struct Fields {
    /// What it is about, as the line writes it: `model`, `every Press`, `mean Press` or a name.
    pub subject: String,
    pub figure: Option<Figure>,
    /// The attribute of one's own, where the figure is `Figure::OwnAttribute`.
    pub own: Option<OwnFigure>,
    pub comparison: Comparison,
    /// As typed: a bare number means the unit beside the field (`unit_beside`). A state's name.
    pub value: String,
    /// For `=`, how far off it may be, or empty.
    pub tolerance: String,
    pub over: ScopeKind,
    /// How long `Last` is.
    pub last: String,
}

impl Default for Fields {
    fn default() -> Fields {
        Fields { subject: String::new(), figure: None, own: None, comparison: Comparison::AtLeast, value: String::new(), tolerance: String::new(), over: ScopeKind::SinceStart, last: String::new() }
    }
}

impl Fields {
    /// About `subject`, with nothing else said.
    pub fn about(subject: impl Into<String>) -> Fields {
        Fields { subject: subject.into(), ..Fields::default() }
    }

    /// The fields that write `text`, or why there are none for it.
    pub fn of(text: &str) -> Result<Fields, String> {
        let check = Check::parse(text).map_err(|error| format!("Fields can't show a line that can't be read. At character {}: {}", error.at, error.message))?;
        if check.about_entering() {
            return Err("There are no fields for a limit on each MU entering an object: it is written as text".to_string());
        }
        if check.is_needed() {
            return Err("There are no fields for how many Stations a rate needs: it is written as text".to_string());
        }
        let unit = check.figure.unit();
        let bare = |written: &str, unit: &str| written.strip_suffix(unit).filter(|number| is_number(number)).unwrap_or(written).to_string();
        Ok(Fields {
            subject: subject_text(&check),
            figure: Some(check.figure),
            own: own_of_line(&check).map(|name| OwnFigure { name: name.to_string(), kind: None }),
            comparison: check.comparison,
            value: bare(&check.value_text(), unit_of(unit)),
            tolerance: check.tolerance.as_ref().map(|tolerance| bare(tolerance.written(), tolerance_unit_of(unit))).unwrap_or_default(),
            over: check.scope.kind(),
            last: last_text(&check).unwrap_or_default(),
        })
    }

    /// The line they write, in its canonical form, or what is still missing or wrong.
    pub fn line(&self) -> Result<String, Unready> {
        if self.subject.is_empty() {
            return Err(Unready::Missing("Choose an object or a class"));
        }
        let Some(figure) = self.figure else { return Err(Unready::Missing("Choose a figure")) };
        let value = self.value.trim();
        if value.is_empty() {
            return Err(Unready::Missing(match self.unit(figure) {
                _ if matches!(self.own_kind(), Some(Type::Bool | Type::Enum(_))) => "Choose a value",
                _ if matches!(self.own_kind(), Some(Type::Object(_))) => "Choose an object",
                _ if matches!(self.own_kind(), Some(Type::String)) => "Type a text",
                Unit::State => "Choose a state",
                Unit::Share => "Type a value, such as 80",
                Unit::PerHour => "Type a value, such as 60",
                Unit::Time => "Type a value, such as 5min",
                Unit::Count | Unit::Mus | Unit::Name => "Type a value, such as 20",
            }));
        }
        let over = match self.over {
            ScopeKind::SinceStart => "since start".to_string(),
            ScopeKind::Always => "always".to_string(),
            ScopeKind::Now => "now".to_string(),
            ScopeKind::Last if self.last.trim().is_empty() => return Err(Unready::Missing("Type how long the last stretch is, such as 8h")),
            // One word, as the line has it.
            ScopeKind::Last => format!("last {}", self.last.split_whitespace().collect::<String>()),
        };
        let name = self.name().unwrap_or_default();
        // A text or a name is written as it is, however it is spaced.
        let value = if self.own_kind().is_some_and(is_one_of) { value.to_string() } else { with_unit(value, unit_of(self.unit(figure))) };
        let mut text = format!("{}.{name} {over} {} {value}", self.subject, self.comparison.written());
        let tolerance = self.tolerance.trim().trim_start_matches('±').trim();
        if self.takes_tolerance() && !tolerance.is_empty() {
            text += &format!(" ± {}", with_unit(tolerance, tolerance_unit_of(figure.unit())));
        }
        let check = Check::parse(&text).map_err(|error| Unready::Wrong(capitalised(&error.message)))?;
        // A name with a figure's in it could be read as another line.
        if check.figure != figure || own_of_line(&check) != self.own.as_ref().map(|own| own.name.as_str()) || subject_text(&check) != self.subject {
            return Err(Unready::Wrong(format!("`{}` can't be chosen here: write the line as text", self.subject)));
        }
        Ok(check.text())
    }

    /// Whether anything is chosen or typed.
    pub fn begun(&self) -> bool {
        *self != Fields::default()
    }

    /// The name of what it measures, as the line writes it.
    pub fn name(&self) -> Option<&str> {
        self.own.as_ref().map(|own| own.name.as_str()).or(self.figure.map(Figure::name))
    }

    /// The type of the attribute of one's own it is about, where that is known.
    pub fn own_kind(&self) -> Option<&Type> {
        self.own.as_ref()?.kind.as_ref()
    }

    /// The unit of what it measures: for an attribute of one's own, by its type.
    fn unit(&self, figure: Figure) -> Unit {
        match (self.own.is_some(), self.own_kind()) {
            (false, _) => figure.unit(),
            (true, Some(Type::Share)) => Unit::Share,
            (true, Some(Type::Time)) => Unit::Time,
            (true, _) => Unit::Count,
        }
    }

    /// Whether what it measures has no order: it is equal to a value or it isn't.
    fn one_of(&self) -> bool {
        self.figure.is_some_and(|figure| figure.unit() == Unit::State) || self.own_kind().is_some_and(is_one_of)
    }

    /// Finds the type of the attribute of one's own in `model`, for a line that was read.
    pub fn settle(&mut self, model: &Model) {
        let Some(own) = self.own.as_mut().filter(|own| own.kind.is_none()) else { return };
        own.kind = own_figures(&self.subject, model).into_iter().find(|known| known.name == own.name).and_then(|known| known.kind);
    }

    pub fn takes_tolerance(&self) -> bool {
        self.comparison == Comparison::Equal && self.over != ScopeKind::Always && self.own.is_none() && self.figure.is_some_and(|figure| figure.unit() != Unit::State)
    }

    /// The unit a bare number in the value's field has, shown beside it: none once the text says
    /// another, such as `1440/d`.
    pub fn unit_beside(&self) -> &'static str {
        let Some(figure) = self.figure else { return "" };
        let counts = self.own_kind().map_or_else(|| counted(figure), crate::value_types::unit);
        beside(&self.value, unit_of(self.unit(figure)), counts)
    }

    pub fn tolerance_beside(&self) -> &'static str {
        let Some(figure) = self.figure else { return "" };
        beside(&self.tolerance, tolerance_unit_of(self.unit(figure)), counted(figure))
    }

    /// Takes another subject, and lets go of a figure it doesn't have.
    pub fn choose_subject(&mut self, subject: String, model: &Model) {
        self.subject = subject;
        let has = |figure: Figure| match &self.own {
            Some(own) => own_figures(&self.subject, model).iter().any(|known| known.name == own.name),
            None => figures_of(&self.subject, model).contains(&figure),
        };
        if self.figure.is_some_and(|figure| !has(figure)) {
            (self.figure, self.own) = (None, None);
            self.value.clear();
            self.tolerance.clear();
        }
        self.keep_within(model);
    }

    /// Takes what is measured by its name: a figure, or an attribute of one's own.
    pub fn choose(&mut self, name: &str, model: &Model) {
        if let Some(figure) = Figure::named(name).filter(|figure| *figure != Figure::OwnAttribute) {
            return self.choose_figure(figure, model);
        }
        let Some(own) = own_figures(&self.subject, model).into_iter().find(|own| own.name == name) else { return };
        if self.own.as_ref().is_none_or(|before| before.kind != own.kind) {
            self.value.clear();
        }
        self.tolerance.clear();
        (self.figure, self.own) = (Some(Figure::OwnAttribute), Some(own));
        self.keep_within(model);
    }

    /// Takes another figure: what is typed stays where it is in the same unit.
    pub fn choose_figure(&mut self, figure: Figure, model: &Model) {
        let before = self.figure.replace(figure);
        if self.own.take().is_some() || before.is_none_or(|before| before.unit() != figure.unit()) {
            self.value.clear();
            self.tolerance.clear();
        }
        // "Never holds more than": what `mus` is asked for most.
        if figure == Figure::Mus && before != Some(figure) && self.value.is_empty() {
            (self.over, self.comparison) = (ScopeKind::Always, Comparison::AtMost);
        }
        self.keep_within(model);
    }

    /// Moves the time and the comparison to ones the figure takes.
    fn keep_within(&mut self, model: &Model) {
        let Some(figure) = self.figure else { return };
        let overs = overs(&self.subject, figure, model);
        if !overs.contains(&self.over)
            && let Some(first) = overs.first()
        {
            self.over = *first;
        }
        if self.why_not(self.comparison).is_some()
            && let Some(first) = COMPARISONS.into_iter().find(|comparison| self.why_not(*comparison).is_none())
        {
            self.comparison = first;
        }
    }

    /// The comparisons the menu lists: a state is only equal to one or not.
    pub fn comparisons(&self) -> &'static [Comparison] {
        if self.one_of() { &COMPARISONS[4..] } else { &COMPARISONS }
    }

    /// Why `comparison` can't be chosen now, `None` where it can.
    pub fn why_not(&self, comparison: Comparison) -> Option<&'static str> {
        if !self.comparisons().contains(&comparison) {
            return Some(if self.own.is_some() { "It is equal to a value or it isn't" } else { "A state is equal to one or it isn't" });
        }
        (self.over == ScopeKind::Always && !upper(comparison)).then_some("At every moment there can only be an upper limit: at most, or less than")
    }

    /// Why `over` can't be chosen now, `None` where it can.
    pub fn why_not_over(&self, over: ScopeKind) -> Option<&'static str> {
        (over == ScopeKind::Always && !upper(self.comparison)).then_some("At every moment there can only be an upper limit: choose at most or less than first")
    }
}

/// Why fields don't write a line yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unready {
    /// Something isn't said yet: what stands beside Save while it is greyed.
    Missing(&'static str),
    /// Something typed is wrong.
    Wrong(String),
}

impl Unready {
    pub fn words(&self) -> &str {
        match self {
            Unready::Missing(what) => what,
            Unready::Wrong(why) => why,
        }
    }
}

fn upper(comparison: Comparison) -> bool {
    matches!(comparison, Comparison::AtMost | Comparison::Below)
}

/// The unit a bare number gets: the one a line writes it with.
fn unit_of(unit: Unit) -> &'static str {
    match unit {
        Unit::Share => "%",
        Unit::PerHour => "/h",
        Unit::Time => "s",
        Unit::Count | Unit::Mus | Unit::State | Unit::Name => "",
    }
}

/// As `unit_of`, for a tolerance: percent, of the value for a rate or a time and in points for a
/// share, or for a count a number of its own.
fn tolerance_unit_of(unit: Unit) -> &'static str {
    match unit {
        Unit::Share | Unit::PerHour | Unit::Time => "%",
        Unit::Count | Unit::Mus | Unit::State | Unit::Name => "",
    }
}

/// What a count counts, beside its field, though the line doesn't write it.
fn counted(figure: Figure) -> &'static str {
    match figure.unit() {
        Unit::Count | Unit::Mus if figure != Figure::Failures => "MUs",
        _ => "",
    }
}

fn is_number(typed: &str) -> bool {
    typed.chars().any(|c| c.is_ascii_digit()) && typed.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn with_unit(typed: &str, unit: &str) -> String {
    // A share as `80 %`, a rate as `60 /h`: the line writes them without the space, which only a
    // time such as `2d 06:00:00` keeps.
    let spaced = !typed.contains(|c: char| c.is_ascii_digit()) || typed.contains(':');
    let typed = typed.split_whitespace().collect::<Vec<_>>().join(if spaced { " " } else { "" });
    if is_number(&typed) { format!("{typed}{unit}") } else { typed }
}

fn beside(typed: &str, unit: &'static str, counts: &'static str) -> &'static str {
    let typed = typed.trim();
    if !typed.is_empty() && !is_number(typed) {
        return "";
    }
    if unit.is_empty() { counts } else { unit }
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().collect::<String>() + letters.as_str()).unwrap_or_default()
}

/// What a line is about, as it writes it.
pub fn subject_text(check: &Check) -> String {
    let name = match &check.subject {
        CheckSubject::Model => MODEL,
        CheckSubject::Named(name) => name,
    };
    match check.aggregate {
        Aggregate::One => name.to_string(),
        Aggregate::Every => format!("{EVERY}{name}"),
        Aggregate::Mean => format!("{MEAN}{name}"),
    }
}

/// The attribute of one's own a line is about.
fn own_of_line(check: &Check) -> Option<&str> {
    check.read.as_deref().filter(|_| check.figure == Figure::OwnAttribute)
}

fn last_text(check: &Check) -> Option<String> {
    matches!(check.scope, Scope::Last(_)).then(|| check.scope_text().trim_start_matches("last ").to_string())
}

// ---------- What is offered ----------

/// What a line can be about: the model, then each class with objects as `every` and `mean`, then
/// the objects, then the MU classes. `counts` gives how many objects each class has.
pub fn subjects(model: &Model, counts: &[(String, usize)]) -> Vec<Entry> {
    // Tables and lists have no figures. Asked of each class once, however many objects it has.
    let mut known: std::collections::HashMap<&str, bool> = std::collections::HashMap::new();
    let instances: Vec<Entry> = model
        .instances
        .iter()
        .filter(|instance| !*known.entry(instance.class.as_str()).or_insert_with(|| model.is_table_class(&instance.class)))
        .map(|instance| Entry::new(instance.name.clone(), own_name(&instance.class)))
        .collect();
    let counts: Vec<&(String, usize)> = counts.iter().filter(|(class, _)| !model.is_table_class(class)).collect();
    let paths: Vec<&str> = counts.iter().map(|(class, _)| class.as_str()).collect();
    let classes: Vec<_> = counts.into_iter().zip(crate::libraries::names_apart(model, &paths)).collect();
    let of_classes = |word: &'static str, says: &'static str| {
        classes.iter().map(move |((class, count), name)| Entry::shown(format!("{word}{class}"), format!("{word}{name}"), if *count == 1 { "its 1 object".to_string() } else { format!("{says} {count} objects") }))
    };
    let names: std::collections::HashSet<&str> = model.instances.iter().map(|instance| instance.name.as_str()).collect();
    let mu_classes = model.mu_classes().into_iter().filter(|class| !names.contains(class)).map(|class| Entry::new(class, "MU class"));
    std::iter::once(Entry::new(MODEL, "every Drain together")).chain(of_classes(EVERY, "each of its")).chain(of_classes(MEAN, "the mean of its")).chain(instances).chain(mu_classes).collect()
}

/// A subject as the window shows it: a class by its own name, without its folders.
pub fn shown(subject: &str) -> String {
    match [EVERY, MEAN].into_iter().find_map(|word| Some((word, subject.strip_prefix(word)?))) {
        Some((word, class)) => format!("{word}{}", own_name(class)),
        None => subject.to_string(),
    }
}

/// What a line's subject is.
enum Kind {
    Model,
    MuClass,
    Object(&'static str),
    /// Every object of a class, or their mean.
    Class(&'static str, Aggregate),
}

fn kind_of(subject: &str, model: &Model) -> Option<Kind> {
    if subject == MODEL {
        return Some(Kind::Model);
    }
    let built_in = |class: &str| model.chain(class).map(|(_, built_in)| built_in);
    for (word, aggregate) in [(EVERY, Aggregate::Every), (MEAN, Aggregate::Mean)] {
        if let Some(class) = subject.strip_prefix(word) {
            return Some(Kind::Class(built_in(class)?, aggregate));
        }
    }
    if let Some(instance) = model.instances.iter().find(|instance| instance.name == subject) {
        return Some(Kind::Object(built_in(&instance.class)?));
    }
    model.is_mu_class(subject).then_some(Kind::MuClass)
}

/// The figures a line about `subject` can name, those its object's window shows first, in the
/// window's order. None for a subject the model doesn't have.
pub fn figures_of(subject: &str, model: &Model) -> Vec<Figure> {
    match kind_of(subject, model) {
        None => Vec::new(),
        // Its lead time is a limit on each MU entering, which has no fields.
        Some(Kind::Model) => Figure::ALL.into_iter().filter(|figure| figure.of_model() && *figure != Figure::LeadTime).collect(),
        Some(Kind::MuClass) => Figure::ALL.into_iter().filter(|figure| figure.of_mu_class() && (*figure != Figure::EmptyShare || model.has_carriers(subject))).collect(),
        Some(Kind::Object(built_in)) => of_objects(built_in, Aggregate::One),
        Some(Kind::Class(built_in, aggregate)) => of_objects(built_in, aggregate),
    }
}

/// The attributes of one's own a line about `subject` can name, in the order its classes declare
/// them. A mean of those without an order says nothing.
pub fn own_figures(subject: &str, model: &Model) -> Vec<OwnFigure> {
    let class = |word: &str| subject.strip_prefix(word).and_then(|class| model.resolve_class(class));
    let resolved = class(EVERY).or_else(|| class(MEAN)).or_else(|| model.instances.iter().position(|instance| instance.name == subject).and_then(|index| model.resolve(index)));
    let mean = subject.starts_with(MEAN);
    let own = resolved.into_iter().flat_map(|resolved| resolved.own);
    own.filter(|own| !(mean && is_one_of(&own.kind))).map(|own| OwnFigure { name: own.name, kind: Some(own.kind) }).collect()
}

/// The objects an attribute of type Object can be, of the class `of` where it names one, and
/// `none` as a line writes no object.
pub fn objects_of(of: Option<&str>, model: &Model) -> Vec<Entry> {
    let entry = |instance: &crabsim_model::Instance| Entry::new(instance.name.clone(), own_name(&instance.class));
    let objects: Vec<Entry> = match of {
        Some(class) => model.destination_members(class).into_iter().flatten().filter_map(|index| model.instances.get(index)).map(entry).collect(),
        None => model.instances.iter().map(entry).collect(),
    };
    std::iter::once(Entry::new("none", "no object")).chain(objects).collect()
}

/// What a line about `subject` can measure, by name, as its list offers it.
pub fn offered(subject: &str, model: &Model) -> Vec<Entry> {
    let own = own_figures(subject, model).into_iter().map(|own| {
        let kind = own.kind.map(|kind| kind.to_string()).unwrap_or_default();
        Entry::new(own.name, format!("your own, {kind}"))
    });
    figures_of(subject, model).into_iter().map(|figure| Entry::new(figure.name(), figures::says(figure))).chain(own).collect()
}

fn of_objects(built_in: &str, aggregate: Aggregate) -> Vec<Figure> {
    // A mean of states says nothing.
    figures::of_object(built_in).into_iter().filter(|figure| *figure != Figure::LeadTime && !(aggregate == Aggregate::Mean && *figure == Figure::State)).collect()
}

/// The times `figure` of `subject` can be read over, in the menu's order.
pub fn overs(subject: &str, figure: Figure, model: &Model) -> Vec<ScopeKind> {
    let kind = kind_of(subject, model);
    let allowed = |over: &ScopeKind| match &kind {
        Some(Kind::MuClass) => figure.mu_class_scopes().contains(over),
        Some(Kind::Object(built_in)) => figure.has_scope(*over) && (*over != ScopeKind::Always || kept(built_in, figure)),
        Some(Kind::Class(built_in, aggregate)) => figure.has_scope(*over) && (*over != ScopeKind::Always || (*aggregate == Aggregate::Every && kept(built_in, figure))),
        Some(Kind::Model) | None => figure.has_scope(*over),
    };
    OVERS.into_iter().filter(allowed).collect()
}

fn kept(built_in: &str, figure: Figure) -> bool {
    expect::kind_of(built_in).is_some_and(|kind| figure.limit_kept(kind, true))
}

/// The states a line about `subject` can name.
pub fn states_of(subject: &str, model: &Model) -> &'static [State] {
    match kind_of(subject, model) {
        Some(Kind::Object(built_in) | Kind::Class(built_in, _)) => State::of(built_in),
        _ => &[],
    }
}

// ---------- What a row says ----------

/// An expectation in the columns of its table.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    Columns {
        /// Such as `Finished doors`, `every Press` or `model`.
        subject: String,
        /// The object it is about, for a link: none for a class or the model.
        named: Option<String>,
        figure: Figure,
        /// The attribute of one's own, where the figure is `Figure::OwnAttribute`.
        own: Option<String>,
        /// Such as "at least 60/h" or "at most 20, at every moment".
        expected: String,
    },
    /// One the columns don't fit: its text goes across them.
    Text(String),
}

impl Said {
    pub fn of(text: &str) -> Said {
        match Check::parse(text) {
            Ok(check) if !check.about_entering() && !check.is_needed() => Said::Columns {
                subject: subject_text(&check),
                named: check.named().filter(|_| check.aggregate == Aggregate::One).map(str::to_string),
                figure: check.figure,
                own: own_of_line(&check).map(str::to_string),
                expected: expected(&check),
            },
            _ => Said::Text(text.to_string()),
        }
    }
}

/// The name of what a line measures: its attribute of one's own, or its figure.
pub fn measured(figure: Figure, own: &Option<String>) -> &str {
    own.as_deref().unwrap_or(figure.name())
}

/// What that is, for a hover.
pub fn measured_meaning(figure: Figure, own: &Option<String>) -> String {
    if own.is_some() { "An attribute of your own, as it is when the run ends.".to_string() } else { figures::meaning(figure) }
}

/// What a line expects, in words: "at least 60/h", "equal to 4100/d ± 3%", "at most 20, at every
/// moment". A time other than the whole run is said after the value.
pub fn expected(check: &Check) -> String {
    let tolerance = check.tolerance.as_ref().map(|tolerance| format!(" ± {}", tolerance.written())).unwrap_or_default();
    let over = match check.scope {
        Scope::SinceStart => String::new(),
        Scope::Last(_) => format!(", in the last {}", last_text(check).unwrap_or_default()),
        Scope::Always | Scope::Now => format!(", {}", over_in_words(check.scope.kind())),
    };
    format!("{} {}{tolerance}{over}", in_words(check.comparison), check.value_text())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every kind of object, an MU class and a carrier, and classes of the model's own.
    fn every_kind() -> Model {
        let kinds = crate::stored::EVERY_OBJECT;
        let instances: Vec<_> = kinds.iter().enumerate().map(|(at, class)| json!({ "name": format!("A {class}"), "class": class, "position": { "x": at * 5, "y": 0 } })).collect();
        let model = json!({
            "format_version": 5,
            "classes": [{ "name": "Door", "parent": "MU" }, { "name": "Rack", "parent": "MU", "attributes": { "capacity": 4 } }, { "name": "Press", "parent": "Station" }],
            "instances": instances, "connections": []
        });
        crabsim_model::load_what_can_be_read(&model.to_string()).0
    }

    /// Whether crabsim takes `line` in `model`, as it judges a file.
    fn accepted(line: &str, model: &Model) -> Result<(), String> {
        model.read_line(line).map(|_| ())
    }

    /// Fields with a figure, a time and a comparison, and a value of the figure's type.
    fn filled(subject: &str, figure: Figure, over: ScopeKind, comparison: Comparison, model: &Model) -> Fields {
        let value = match figure.unit() {
            Unit::State => states_of(subject, model).first().expect("a state").name().to_string(),
            _ => "20".to_string(),
        };
        Fields { subject: subject.to_string(), figure: Some(figure), own: None, comparison, value, tolerance: String::new(), over, last: if over == ScopeKind::Last { "1h".into() } else { String::new() } }
    }

    #[test]
    fn only_what_crabsim_accepts_is_offered_and_all_of_it_with_every_kind_of_object() {
        let model = every_kind();
        let counts: Vec<(String, usize)> = crate::stored::EVERY_OBJECT.iter().map(|class| (class.to_string(), 1)).collect();
        let mut lines = 0;
        for entry in subjects(&model, &counts) {
            let subject = entry.value.as_str();
            let offered = figures_of(subject, &model);
            assert!(!offered.is_empty(), "{subject} has figures");
            for figure in Figure::ALL {
                for over in OVERS {
                    let times = overs(subject, figure, &model);
                    for comparison in COMPARISONS {
                        let fields = if figure.unit() == Unit::State && states_of(subject, &model).is_empty() { continue } else { filled(subject, figure, over, comparison, &model) };
                        let is_offered = offered.contains(&figure) && times.contains(&over) && fields.why_not(comparison).is_none() && fields.why_not_over(over).is_none();
                        let taken = fields.line().map_err(|unready| unready.words().to_string()).and_then(|line| accepted(&line, &model).map(|()| line));
                        if is_offered {
                            let line = taken.unwrap_or_else(|why| panic!("{subject}, {}, {over:?}, {comparison:?} is offered but not accepted: {why}", figure.name()));
                            // What it writes is read back as the same fields.
                            assert_eq!(Fields::of(&line), Ok(fields), "{line}");
                            lines += 1;
                        } else if let Ok(line) = taken {
                            // Left out on purpose: how often a mean of states is one of them, and a
                            // limit on each entering MU, which has no fields.
                            assert!(figure == Figure::State || Fields::of(&line).is_err(), "{line} is accepted but not offered");
                        }
                    }
                }
            }
        }
        assert!(lines > 1_000, "{lines}");
    }

    #[test]
    fn a_bare_number_has_the_unit_beside_the_field_and_another_unit_stays_as_typed() {
        let line = |figure: Figure, value: &str| Fields { subject: "Out".into(), figure: Some(figure), value: value.into(), ..Fields::default() }.line();
        assert_eq!(line(Figure::ThroughputPerHour, "60"), Ok("Out.throughput_per_hour since start >= 60/h".into()));
        assert_eq!(line(Figure::ThroughputPerHour, " 1440 / d "), Ok("Out.throughput_per_hour since start >= 1440/d".into()));
        assert_eq!(line(Figure::Availability, "80"), Ok("Out.availability since start >= 80%".into()));
        assert_eq!(line(Figure::Availability, "80 %"), Ok("Out.availability since start >= 80%".into()));
        assert_eq!(line(Figure::MeanLeadTime, "300"), Ok("Out.mean_lead_time_s since start >= 300s".into()));
        assert_eq!(line(Figure::MeanLeadTime, "5 min"), Ok("Out.mean_lead_time_s since start >= 5min".into()));
        assert_eq!(line(Figure::MeanLeadTime, "2d 06:00:00"), Ok("Out.mean_lead_time_s since start >= 2d 06:00:00".into()));
        assert_eq!(line(Figure::MusIn, "20"), Ok("Out.mus_in since start >= 20".into()));
        let mut fields = Fields { subject: "Out".into(), figure: Some(Figure::ThroughputPerHour), ..Fields::default() };
        assert_eq!(fields.unit_beside(), "/h");
        fields.value = "1440/d".into();
        assert_eq!(fields.unit_beside(), "", "it says its own");
        assert_eq!(line(Figure::Availability, "most of it"), Err(Unready::Wrong("A share is written as a percentage, such as `60%`, not `most of it`".into())));
    }

    #[test]
    fn equal_to_takes_a_tolerance_and_the_last_stretch_a_length() {
        let mut fields = Fields { subject: "Out".into(), figure: Some(Figure::ThroughputPerHour), comparison: Comparison::Equal, value: "4100/d".into(), tolerance: "3".into(), ..Fields::default() };
        assert_eq!(fields.line(), Ok("Out.throughput_per_hour since start = 4100/d ± 3%".into()));
        fields.tolerance = "± 100/d".into();
        assert_eq!(fields.line(), Ok("Out.throughput_per_hour since start = 4100/d ± 100/d".into()));
        (fields.over, fields.last) = (ScopeKind::Last, "8 h".into());
        assert_eq!(fields.line(), Ok("Out.throughput_per_hour last 8h = 4100/d ± 100/d".into()));
        fields.last.clear();
        assert!(matches!(fields.line(), Err(Unready::Missing(_))));
        // Another comparison takes none, and it waits in case the first one comes back.
        (fields.over, fields.comparison) = (ScopeKind::SinceStart, Comparison::AtLeast);
        assert_eq!(fields.line(), Ok("Out.throughput_per_hour since start >= 4100/d".into()));
    }

    /// Picked by mistake, the count makes "at least 60" of a rate met by any long run.
    #[test]
    fn a_drain_s_throughput_per_hour_is_offered_above_its_count() {
        let model = every_kind();
        for subject in ["A Drain", "every Drain", "mean Drain"] {
            let names: Vec<String> = offered(subject, &model).into_iter().map(|entry| entry.name).collect();
            assert_eq!(names[..2], ["throughput_per_hour", "mus_in"], "{subject}");
        }
    }

    #[test]
    fn choosing_another_subject_or_figure_keeps_what_still_fits() {
        let model = every_kind();
        let mut fields = Fields::about("A Buffer");
        fields.choose_figure(Figure::Mus, &model);
        assert_eq!((fields.over, fields.comparison), (ScopeKind::Always, Comparison::AtMost), "never holds more than");
        fields.value = "20".into();
        assert_eq!(fields.line(), Ok("A Buffer.mus always <= 20".into()));
        assert!(fields.why_not(Comparison::AtLeast).is_some());
        fields.choose_figure(Figure::MaxMus, &model);
        assert_eq!((fields.over, fields.value.as_str()), (ScopeKind::SinceStart, "20"), "the same unit");
        fields.choose_subject("every Station".into(), &model);
        assert_eq!((fields.figure, fields.value.as_str()), (None, ""), "a Station has no max_mus");
        fields.choose_figure(Figure::State, &model);
        assert_eq!((fields.over, fields.comparison), (ScopeKind::Now, Comparison::Equal));
    }

    #[test]
    fn a_row_says_a_line_in_words_and_one_without_fields_as_text() {
        let said = |text: &str| Said::of(text);
        let columns = |subject: &str, named: Option<&str>, figure: Figure, expected: &str| Said::Columns { subject: subject.into(), named: named.map(str::to_string), figure, own: None, expected: expected.into() };
        assert_eq!(said("Out.throughput_per_hour since start >= 60/h"), columns("Out", Some("Out"), Figure::ThroughputPerHour, "at least 60/h"));
        assert_eq!(said("Hanging buffer.mus always <= 20"), columns("Hanging buffer", Some("Hanging buffer"), Figure::Mus, "at most 20, at every moment"));
        assert_eq!(said("every Press.availability last 8h > 93%"), columns("every Press", None, Figure::Availability, "more than 93%, in the last 8h"));
        assert_eq!(said("model.throughput_per_hour since start = 4100/d ± 3%"), columns("model", None, Figure::ThroughputPerHour, "equal to 4100/d ± 3%"));
        assert_eq!(said("Oven.state now != failed"), columns("Oven", Some("Oven"), Figure::State, "not equal to failed, at the end"));
        // An attribute of one's own by its name, as it is at the end.
        let Said::Columns { figure, own, expected, .. } = said("Press 1.tool_wear now <= 80%") else { panic!("it has columns") };
        assert_eq!((measured(figure, &own), expected.as_str()), ("tool_wear", "at most 80%, at the end"));
        for text in ["Weld 1.entering_mu.class = Frame", "Weld.count = needed for 60/h, 30% Frame", "not a line"] {
            assert_eq!(said(text), Said::Text(text.into()));
            assert!(Fields::of(text).is_err());
        }
    }
}
