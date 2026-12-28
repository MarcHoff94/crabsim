//! Scenarios (ADR 0043, spec issue 386): the conditions a model is checked under, each a name, a
//! length, a warm-up, a number of runs and rows of changed values, such as every Production
//! station except M05 at 94% availability. An expectation names the scenarios it counts in.
//!
//! A run never knows of them: [`Model::in_scenario`] gives the scenario's model, this one with its
//! values changed on each object reached, and whatever runs a model runs that.

use crate::agree::{run_problems, Settings};
use crate::rules::TimeLine;
use crate::{Attribute, Attributes, Capacity, Failures, Model, OwnAttribute, OwnValue, Problem, Request, RequestState, Resolved, RunSettings, TimeBetweenFailures, TimeDistribution, ValueType, BUILT_IN_OBJECT_CLASSES};
use crabsim::time::{format_time_exact, parse_time};
use crabsim::{SimTime, Type};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The scenario that takes the verification stage's place: the model with no breakdowns.
pub const WITHOUT_BREAKDOWNS: &str = "Without breakdowns";
/// The scenario that takes the validation stage's place: the model as it is.
pub const WITH_BREAKDOWNS: &str = "With breakdowns";

/// The conditions a model is checked under.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scenario {
    /// Unique among the model's scenarios, such as `A bad month`.
    pub name: String,
    /// How long, after what warm-up and how many runs. Each part left out takes its default: a
    /// day, no warm-up, and 10 runs, or 1 where nothing is random.
    pub run: RunSettings,
    /// Whether it runs by itself: when the window opens the model, when an agent releases it and
    /// before an experiment. By default only where nothing is random. Saved only when it differs.
    pub runs_by_itself: Option<bool>,
    /// The values that differ from the model's, applied in order.
    pub changes: Vec<ChangedValue>,
}

/// A row of a scenario: which objects have which attribute at which value there.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangedValue {
    /// Every object that has the attribute. Then `objects` and `classes` are empty.
    pub all: bool,
    /// Objects by name.
    pub objects: Vec<String>,
    /// Classes of objects, each reaching every object whose chain holds it, also one with a value
    /// of its own.
    pub classes: Vec<String>,
    /// The objects left out again.
    pub except: Except,
    pub attribute: Changeable,
    /// The failure profile meant, for a row about breakdowns. All of an object's by default.
    pub profile: Option<String>,
    pub value: NewValue,
}

/// The objects a row leaves out: by name, and every one of a class.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Except {
    pub objects: Vec<String>,
    pub classes: Vec<String>,
}

impl Except {
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty() && self.classes.is_empty()
    }
}

/// What a row can change: an attribute that is a time, a speed, a number, yes or no, another object
/// or an MU class, an attribute of the user's own, or an object's breakdowns.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Changeable {
    /// Whether it breaks down at all, which a row only turns off.
    Breakdowns,
    /// Its failure profiles' availability.
    Availability,
    /// Its failure profiles' mean repair time, the distribution keeping its shape.
    RepairTime,
    /// One of [`Changeable::ALL`]'s attributes.
    Of(Attribute),
    /// An attribute of the user's own that classes of objects declare, by its name (ADR 0044). Which
    /// there are, and of which type, the model says: [`Model::changed_type`].
    Own(String),
}

/// More than this added to a value is a typo, and would soon be more than a time can hold.
const MOST_PERCENT: f64 = 100_000.0;

/// What kind of value a [`Changeable`] takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Off,
    Share,
    Time,
    Decimal,
    Whole,
    YesNo,
    Object,
    Class,
    /// What its declaration says.
    Own,
}

impl Changeable {
    /// Everything a row can change in every model, breakdowns first.
    pub const ALL: [Changeable; 22] = [
        Changeable::Breakdowns,
        Changeable::Availability,
        Changeable::RepairTime,
        Changeable::Of(Attribute::Interval),
        Changeable::Of(Attribute::ProcessTime),
        Changeable::Of(Attribute::LoadTime),
        Changeable::Of(Attribute::UnloadTime),
        Changeable::Of(Attribute::IndexTime),
        Changeable::Of(Attribute::DwellingTime),
        Changeable::Of(Attribute::SwitchTime),
        Changeable::Of(Attribute::ReleaseTime),
        Changeable::Of(Attribute::TurnTime),
        Changeable::Of(Attribute::Speed),
        Changeable::Of(Attribute::Gap),
        Changeable::Of(Attribute::Capacity),
        Changeable::Of(Attribute::StartingMus),
        Changeable::Of(Attribute::MuClass),
        Changeable::Of(Attribute::Limit),
        Changeable::Of(Attribute::Orders),
        Changeable::Of(Attribute::Accumulating),
        Changeable::Of(Attribute::StopFreezesDwelling),
        Changeable::Of(Attribute::Detour),
    ];

    /// Its name in a file.
    pub fn name(&self) -> &str {
        match self {
            Changeable::Breakdowns => "breakdowns",
            Changeable::Availability => "availability",
            Changeable::RepairTime => "repair_time",
            Changeable::Of(attribute) => attribute.name(),
            Changeable::Own(name) => name,
        }
    }

    /// What a file names, or why a row can't change it. A name that is none of crabsim's is taken for
    /// an attribute of the user's own: whether a class declares it, the model says.
    pub fn named(name: &str) -> Result<Changeable, String> {
        if let Some(found) = Changeable::ALL.into_iter().find(|changeable| changeable.name() == name) {
            return Ok(found);
        }
        let names = || Changeable::ALL.iter().map(Changeable::name).collect::<Vec<_>>().join(", ");
        // What no class of objects can declare is crabsim's own, and nothing a row changes.
        match name {
            "failures" => Err("a scenario changes breakdowns by `breakdowns`, which is \"off\", `availability` or `repair_time`".to_string()),
            _ if !crate::rules::is_name(name) || crate::carrying::name_problem(name, Some("Station")).is_some() => Err(format!("a scenario can't change `{name}`: it changes {}", names())),
            _ => Ok(Changeable::Own(name.to_string())),
        }
    }

    /// Whether it is about an object's breakdowns, so a row may name a failure `profile`.
    pub fn about_breakdowns(&self) -> bool {
        matches!(self, Changeable::Breakdowns | Changeable::Availability | Changeable::RepairTime)
    }

    /// Whether an object of this built-in class has it, an attribute of the user's own when a class
    /// of the object declares it (`has_changeable`).
    pub fn applies_to(&self, built_in: &str) -> bool {
        match self {
            Changeable::Of(attribute) => attribute.applies_to(built_in),
            _ => BUILT_IN_OBJECT_CLASSES.contains(&built_in),
        }
    }

    /// Whether it takes a value relative to each object's own, such as `-10%`: a time, a speed or
    /// another decimal number. Of an attribute of the user's own its type says so
    /// ([`takes_relative`]).
    pub fn takes_relative(&self) -> bool {
        self.value_type().and_then(|kind| kind.single().map(takes_relative)).unwrap_or(false)
    }

    /// Whether its value names an object, such as a Source's `orders`: the list it works off, or a
    /// `detour`, which may also name a class standing for its objects.
    pub fn takes_object(&self) -> bool {
        self.takes() == Takes::Object
    }

    /// The type of the fixed values it takes: what its attribute gives, a Buffer's capacity
    /// standing for every one. `None` for an attribute of the user's own, whose type the model
    /// declares ([`Model::changed_type`]).
    pub fn value_type(&self) -> Option<ValueType> {
        Some(match self {
            Changeable::Breakdowns => ValueType::Word("off"),
            Changeable::Availability => ValueType::Single(Type::Share),
            Changeable::RepairTime => ValueType::Single(Type::Time),
            Changeable::Of(attribute) => attribute.value_type("Buffer").gives,
            Changeable::Own(_) => return None,
        })
    }

    /// Why `value` is of the wrong type for it, `None` when it isn't: a relative one, `"-10%"`, is
    /// of the right type for what takes one, and one that doesn't fit is no wrong type (ADR 0044).
    /// [`Model::wrong_changed_value`] knows the user's own too.
    pub fn wrong_type(&self, value: &Value) -> Option<String> {
        if !self.takes_name() && value.as_str().and_then(signed_percent).is_some() {
            return self.read(value).err().filter(|_| !self.takes_relative());
        }
        let wrong = self.value_type()?.wrong(value).into_iter().next()?;
        Some(self.read(value).err().unwrap_or(wrong.message))
    }

    /// Whether its value is a name, which no percentage is.
    fn takes_name(&self) -> bool {
        matches!(self.takes(), Takes::Object | Takes::Class)
    }

    fn takes(&self) -> Takes {
        let Some(kind) = self.value_type() else { return Takes::Own };
        match kind.single() {
            None => Takes::Off,
            Some(Type::Share) => Takes::Share,
            Some(Type::Length | Type::Speed) => Takes::Decimal,
            Some(Type::Int) => Takes::Whole,
            Some(Type::Bool) => Takes::YesNo,
            Some(Type::Object(_)) => Takes::Object,
            Some(Type::Class(_)) => Takes::Class,
            Some(_) => Takes::Time,
        }
    }

    /// The value `value` gives it, as a file writes it, or why it can't have that value. One for an
    /// attribute of the user's own is taken as it is written, `"-10%"` too, until the model says of
    /// which type it is.
    pub fn read(&self, value: &Value) -> Result<NewValue, String> {
        let name = self.name();
        let takes = self.takes();
        if takes == Takes::Own {
            return match crate::types::own_value(value) {
                Some(OwnValue::List(_)) => Err(format!("`{name}` can't be {value}: a scenario gives an attribute one value, and changes no table's or list's rows")),
                Some(value) => Ok(NewValue::Own(value)),
                None => Err(format!("{value} is not a value for `{name}`: write a number, a text, or true or false")),
            };
        }
        if let Some(percent) = value.as_str().and_then(signed_percent).filter(|_| !self.takes_name()) {
            let new = NewValue::Relative(percent);
            return self.value_problem(&new).map_or(Ok(new), Err);
        }
        let text = value.as_str().map(str::trim);
        let new = match takes {
            Takes::Off => text.filter(|text| *text == "off").map(|_| NewValue::Off),
            Takes::Share => match (text, value.as_f64()) {
                (Some(text), _) => text.strip_suffix('%').and_then(|number| number.trim().parse().ok()).map(NewValue::Share),
                // Rounded as `94%` would be read, so 0.94 is that value to the last bit.
                (None, Some(share)) => Some(NewValue::Share((share * 1e11).round() / 1e9)),
                _ => None,
            },
            Takes::Time => match text {
                Some(text) if text.ends_with('%') => return Err(format!("{value} needs its sign: a value relative to each object's own is written \"+10%\" or \"-10%\"")),
                Some(text) => parse_time(text).map(NewValue::Time),
                None => None,
            },
            Takes::Decimal => match text {
                Some(text) if text.ends_with('%') => return Err(format!("{value} needs its sign: a value relative to each object's own is written \"+10%\" or \"-10%\"")),
                _ => self.value_type().as_ref().and_then(ValueType::single).and_then(|kind| crate::types::read_number(kind, value)).map(NewValue::Number),
            },
            Takes::Whole if *self == Changeable::Of(Attribute::Capacity) && (text == Some("unlimited") || value.as_i64() == Some(-1)) => Some(NewValue::Unlimited),
            Takes::Whole => value.as_u64().map(NewValue::Count),
            Takes::YesNo => value.as_bool().map(NewValue::YesNo),
            Takes::Object => value.as_str().map(|name| NewValue::Object(name.to_string())),
            Takes::Class => value.as_str().map(|name| NewValue::Class(name.to_string())),
            Takes::Own => None,
        };
        let Some(new) = new else {
            return Err(match takes {
                Takes::Off => format!("{value} is no value for `breakdowns`, which a row only turns \"off\": an object left out, such as by `except`, keeps its own"),
                Takes::Share => format!("{value} is not a share: write it such as \"94%\""),
                Takes::Time => format!("{value} is not a value for `{name}`: write a time, such as \"45s\", \"5min\" or \"1:30\", or one relative to each object's own, such as \"-10%\""),
                Takes::Decimal => format!("{value} is not a value for `{name}`: write a number, such as 0.6, its unit {}, or one relative to each object's own, such as \"-10%\"", self.value_type().as_ref().and_then(ValueType::single).map(crate::types::unit_names).unwrap_or_default()),
                Takes::Whole if *self == Changeable::Of(Attribute::Capacity) => format!("{value} should be a whole number from 1, or \"unlimited\""),
                Takes::Whole => format!("{value} should be a whole number, 0 or more"),
                Takes::YesNo => format!("{value} should be true or false"),
                Takes::Object | Takes::Class | Takes::Own => format!("{value} is not a value for `{name}`: write {}", self.names_what()),
            });
        };
        self.value_problem(&new).map_or(Ok(new), Err)
    }

    /// What the name in a value of it is.
    fn names_what(&self) -> &'static str {
        match self {
            Changeable::Of(Attribute::Orders) => "the name of an order list, such as \"Orders December\"",
            Changeable::Of(Attribute::MuClass) => "the name of an MU class, such as \"Frame\"",
            _ => "the name of an object or of a class standing for its objects, such as \"Rework\"",
        }
    }

    /// Why it can't have this value, whatever the object.
    fn value_problem(&self, value: &NewValue) -> Option<String> {
        let name = self.name();
        match (self.takes(), value) {
            (Takes::Share, NewValue::Relative(_)) => Some(format!("`{name}` takes only a fixed value, such as \"94%\": 10% less of a share could be read two ways")),
            (Takes::Whole, NewValue::Relative(_)) => Some(format!("`{name}` takes only a fixed value, a whole number")),
            (Takes::Off | Takes::YesNo | Takes::Object | Takes::Class, NewValue::Relative(_)) => Some(format!("`{name}` takes no relative value")),
            (_, NewValue::Relative(percent)) if !(percent.is_finite() && *percent > -100.0) => Some("a relative value takes away less than 100%: write the fixed value instead".to_string()),
            (_, NewValue::Relative(percent)) if *percent > MOST_PERCENT => Some(format!("a relative value adds at most {MOST_PERCENT}%")),
            (Takes::Share, NewValue::Share(percent)) if !(*percent > 0.0 && *percent < 100.0) => {
                Some(format!("an availability is above 0% and below 100%, not {}: for objects that never break down, turn their `breakdowns` \"off\"", value.text()))
            }
            (Takes::Object, NewValue::Object(named)) | (Takes::Class, NewValue::Class(named)) if named.is_empty() => Some(format!("`{name}` needs {}", self.names_what())),
            (Takes::Off, NewValue::Off)
            | (Takes::Share, NewValue::Share(_))
            | (Takes::Time, NewValue::Time(_) | NewValue::Relative(_))
            | (Takes::Decimal, NewValue::Number(_) | NewValue::Relative(_))
            | (Takes::Whole, NewValue::Count(_))
            | (Takes::YesNo, NewValue::YesNo(_))
            | (Takes::Object, NewValue::Object(_))
            | (Takes::Class, NewValue::Class(_))
            | (Takes::Own, NewValue::Own(_) | NewValue::Relative(_)) => None,
            (Takes::Whole, NewValue::Unlimited) if *self == Changeable::Of(Attribute::Capacity) => None,
            _ => Some(format!("`{name}` can't be {}", value.text())),
        }
    }
}

/// `-10%`, `+7.5%` or, as pasted text has it, `−10%`, in percent. `None` without its sign.
fn signed_percent(text: &str) -> Option<f64> {
    let text = text.trim();
    let (sign, rest) = match text.strip_prefix('+') {
        Some(rest) => (1.0, rest),
        None => (-1.0, text.strip_prefix(['-', '−'])?),
    };
    let number = rest.strip_suffix('%')?.trim();
    number.starts_with(|c: char| c.is_ascii_digit() || c == '.').then(|| number.parse::<f64>().ok()).flatten().map(|percent| sign * percent)
}

/// Whether an attribute of this type takes a value relative to each object's own: a time or a decimal
/// number, where 10% less is one thing. Of a share it could be two, and of a whole number a fraction.
pub fn takes_relative(kind: &Type) -> bool {
    matches!(kind, Type::Time | Type::Float | Type::Length | Type::Speed | Type::Angle)
}

/// The value a row gives its attribute.
#[derive(Debug, Clone, PartialEq)]
pub enum NewValue {
    /// No breakdowns.
    Off,
    /// A share, in percent.
    Share(f64),
    Time(SimTime),
    Number(f64),
    Count(u64),
    /// A capacity without a limit.
    Unlimited,
    YesNo(bool),
    /// Another object by name, such as the order list a Source works off.
    Object(String),
    /// A class by name: the MU class a Source makes.
    Class(String),
    /// What an attribute of the user's own gets, of its type once the model it is read with says which.
    Own(OwnValue),
    /// Relative to each object's own value, in percent: -10 for `-10%`.
    Relative(f64),
}

impl NewValue {
    /// As a file writes it.
    pub fn to_json(&self) -> Value {
        match self {
            NewValue::Off => json!("off"),
            NewValue::Share(percent) => json!(format!("{}%", crate::expect::plain(*percent))),
            NewValue::Time(time) => json!(format_time_exact(*time)),
            NewValue::Number(number) => json!(number),
            NewValue::Count(count) => json!(count),
            NewValue::Unlimited => json!("unlimited"),
            NewValue::YesNo(yes) => json!(yes),
            NewValue::Object(name) | NewValue::Class(name) => json!(name),
            // As text it would read as one relative to each object's own.
            NewValue::Own(OwnValue::Share(share)) if *share < 0.0 => json!(share),
            NewValue::Own(value) => crate::write::own_value(value),
            NewValue::Relative(percent) => json!(format!("{}{}%", if *percent < 0.0 { "" } else { "+" }, crate::expect::plain(*percent))),
        }
    }

    /// As a person reads it: as a file writes it, without quotes.
    pub fn text(&self) -> String {
        match self.to_json() {
            Value::String(text) => text,
            value => value.to_string(),
        }
    }
}

/// `by` percent more, or less when it is below 0.
pub(crate) fn scaled_time(time: SimTime, by: f64) -> SimTime {
    SimTime::from_millis((time.as_millis() as f64 * (100.0 + by) / 100.0).round() as u64)
}

impl TimeDistribution {
    /// The same shape with the mean `mean`: its spread grows and shrinks with it.
    fn with_mean(&self, mean: SimTime) -> TimeDistribution {
        let factor = mean.as_millis() as f64 / (self.mean().as_millis() as f64).max(1.0);
        let scaled = |time: SimTime| SimTime::from_millis((time.as_millis() as f64 * factor).round() as u64);
        match *self {
            TimeDistribution::Constant(_) => TimeDistribution::Constant(mean),
            TimeDistribution::Exponential(_) => TimeDistribution::Exponential(mean),
            TimeDistribution::Uniform { min, max } => TimeDistribution::Uniform { min: scaled(min), max: scaled(max) },
            TimeDistribution::Normal { std, .. } => TimeDistribution::Normal { mean, std: scaled(std) },
            TimeDistribution::Erlang { k, .. } => TimeDistribution::Erlang { mean, k },
        }
    }
}

impl Failures {
    /// Makes it available this share of the time. A time between failures given whole keeps its
    /// shape, its mean following from the share and the mean repair time.
    fn make_available(&mut self, share: f64) {
        if let Some(TimeBetweenFailures::Given(given)) = &mut self.time_between_failures {
            let up = self.repair_time.mean().as_secs_f64() * share / (1.0 - share);
            *given = given.with_mean(SimTime::from_secs_f64(up));
        } else {
            self.availability = Some(share);
        }
    }
}

/// What earlier rows of the scenario gave that a later one still needs.
#[derive(Debug, Default)]
pub(crate) struct Held {
    /// The availability given a profile, by the object and the profile's name, which a row changing
    /// its repair time keeps.
    shares: HashMap<(usize, String), f64>,
    /// The limit a Source has beside its orders, which say how many MUs it makes until a
    /// row gives it an MU class to make instead.
    limits: HashMap<Holder, u64>,
}

/// Whose values are changed, by place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Holder {
    Object(usize),
    Class(usize),
}

/// How the problem of a row that changes nothing begins.
pub(crate) const REACHES_NOTHING: &str = "it reaches no object";

/// What is wrong with a row: where in it, such as `/objects/1`, and what.
pub(crate) type Wrong = (String, String);

/// A model as a scenario runs it.
#[derive(Debug, Clone, PartialEq)]
pub struct InScenario {
    /// The model with the scenario's values, set on each object it reaches. It keeps the lines
    /// and scenarios it had, so a line's place in `Model::lines` is the same in both; its own
    /// scenarios aren't to be applied to it again.
    pub model: Model,
    /// How each check of it runs, every part known.
    pub settings: Settings,
    /// Whether an object can break down in it. Without, every run is the same, unless user code
    /// draws random numbers, which can't be seen from outside.
    pub random: bool,
    /// Whether it runs by itself.
    pub runs_by_itself: bool,
    /// For each row, the objects whose value it changed, by index.
    pub changed: Vec<Vec<usize>>,
    /// The lines that count in it, agreed ones and waiting requests' drafts, by their place in
    /// `Model::lines`.
    pub lines: Vec<usize>,
}

impl InScenario {
    /// The scenario's lines bound to its model, to observe and judge its runs with.
    pub fn bound_expectations(&self) -> Vec<crate::expect::Bound> {
        self.model.bound_expectations().into_iter().filter(|bound| self.lines.contains(&bound.index)).collect()
    }
}

impl Scenario {
    /// The two scenarios a new model starts with, neither with an expectation yet.
    pub fn starting() -> Vec<Scenario> {
        vec![Scenario::without_breakdowns(), Scenario { name: WITH_BREAKDOWNS.into(), ..Scenario::default() }]
    }

    pub(crate) fn without_breakdowns() -> Scenario {
        let off = ChangedValue {
            all: true,
            objects: Vec::new(),
            classes: Vec::new(),
            except: Except::default(),
            attribute: Changeable::Breakdowns,
            profile: None,
            value: NewValue::Off,
        };
        Scenario { name: WITHOUT_BREAKDOWNS.into(), changes: vec![off], ..Scenario::default() }
    }

    /// Its settings with the defaults filled in, given whether anything is random in it.
    pub fn settings(&self, random: bool) -> Settings {
        self.run.over(Settings { length: SimTime::from_secs(86_400), warm_up: SimTime::ZERO, observations: if random { 10 } else { 1 } })
    }

    /// Renames the class `from` to `to` in every row. A detour that names it does so only where
    /// `no_instance` has the name, which it would name instead.
    pub(crate) fn rename_class(&mut self, from: &str, to: &str, no_instance: bool) {
        for row in &mut self.changes {
            for name in row.classes.iter_mut().chain(&mut row.except.classes).filter(|name| *name == from) {
                *name = to.to_string();
            }
            if let NewValue::Class(name) = &mut row.value
                && name == from
            {
                *name = to.to_string();
            }
            if let NewValue::Object(name) = &mut row.value
                && row.attribute == Changeable::Of(Attribute::Detour)
                && no_instance
                && name == from
            {
                *name = to.to_string();
            }
        }
    }
}

/// A scenario a request proposes: new, replacing one of the model's, or removing one, as a
/// [`crate::Draft`] is for a line.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioDraft {
    /// The scenario, or none for a removal.
    pub scenario: Option<Scenario>,
    /// The scenario it replaces, possibly renaming it, or with none proposed, removes.
    pub replaces: Option<String>,
}

fn quoted<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    names.into_iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")
}

impl Model {
    pub fn scenario(&self, name: &str) -> Option<&Scenario> {
        self.scenarios.iter().find(|scenario| scenario.name == name)
    }

    /// The lines that count in the scenario called `name`, by their place in `lines`: agreed
    /// ones and waiting requests' drafts.
    pub fn lines_in(&self, name: &str) -> Vec<usize> {
        self.lines().iter().enumerate().filter(|(_, line)| line.expectation.scenarios.iter().any(|named| named == name)).map(|(index, _)| index).collect()
    }

    /// The model as the scenario called `name` runs it, or everything wrong with its rows, each
    /// at its row. For a model without problems, whatever its scenarios have. `None` without such
    /// a scenario.
    pub fn in_scenario(&self, name: &str) -> Option<Result<InScenario, Vec<Problem>>> {
        let index = self.scenarios.iter().position(|scenario| scenario.name == name)?;
        Some(self.with_values_of(&self.scenarios[index], &format!("/scenarios/{index}")))
    }

    /// Everything wrong with the rows of the model's scenarios and of those waiting requests
    /// propose, for the model as it is: a name nothing has, a row reaching no object, a value
    /// that makes the model invalid. Not among `check`'s, since the model itself stays valid and
    /// runs: only the scenario can't.
    pub fn scenario_problems(&self) -> Vec<Problem> {
        let own = self.scenarios.iter().enumerate().map(|(index, scenario)| (format!("/scenarios/{index}"), scenario));
        let proposed = self.requests.iter().enumerate().filter(|(_, request)| request.state == RequestState::Waiting).flat_map(|(at, request)| {
            request.scenarios.iter().enumerate().filter_map(move |(place, draft)| Some((format!("/requests/{at}/scenarios/{place}"), draft.scenario.as_ref()?)))
        });
        own.chain(proposed).filter_map(|(pointer, scenario)| self.with_values_of(scenario, &pointer).err()).flatten().collect()
    }

    /// The model with the values of `scenario`, which is at `pointer` in the file.
    fn with_values_of(&self, scenario: &Scenario, pointer: &str) -> Result<InScenario, Vec<Problem>> {
        let lines = self.lines_in(&scenario.name);
        let mut model = self.clone();
        let mut held = Held::default();
        let mut changed = Vec::new();
        let mut problems = Vec::new();
        let mut wrong = |row: usize, at: &str, message: String| problems.push(Problem { pointer: format!("{pointer}/changes/{row}{at}"), name: Some(scenario.name.clone()), message });
        for (row, change) in scenario.changes.iter().enumerate() {
            match model.change(change, &mut held) {
                Ok(reached) => changed.push(reached),
                Err(found) => {
                    let had = change.attribute.about_breakdowns() && self.change_reaches(change);
                    let earlier = if had && row > 0 { ", as an earlier row turned them off" } else { "" };
                    found.into_iter().for_each(|(at, message)| wrong(row, &at, format!("{message}{earlier}")));
                }
            }
        }
        if problems.is_empty() && !scenario.changes.is_empty() {
            for (row, message) in self.made_invalid_by(&scenario.changes, &model, &lines) {
                problems.push(Problem { pointer: format!("{pointer}/changes/{row}"), name: Some(scenario.name.clone()), message });
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let random = model.can_break_down();
        let settings = scenario.settings(random);
        Ok(InScenario { settings, random, runs_by_itself: scenario.runs_by_itself.unwrap_or(!random), changed, lines, model })
    }

    /// Whether anything breaks down in the scenario, `None` while its rows have problems.
    pub(crate) fn breaks_down_in(&self, scenario: &Scenario) -> Option<bool> {
        let mut model = self.clone();
        let mut held = Held::default();
        scenario.changes.iter().try_for_each(|change| model.change(change, &mut held).map(drop)).ok()?;
        Some(model.can_break_down())
    }

    /// Whether the row reaches an object in this model.
    fn change_reaches(&self, change: &ChangedValue) -> bool {
        self.clone().change(change, &mut Held::default()).is_ok_and(|reached| !reached.is_empty())
    }

    /// Whether any object has a failure profile, so runs differ.
    pub(crate) fn can_break_down(&self) -> bool {
        (0..self.instances.len()).any(|index| self.breakdowns_of(index).is_some_and(|list| !list.is_empty()))
    }

    pub(crate) fn breakdowns_of(&self, index: usize) -> Option<Vec<Failures>> {
        self.resolve(index)?.attributes.failures
    }

    /// The model's problems, but for those at lines that don't count in the scenario.
    fn unsound(&self, lines: &[usize]) -> Vec<Problem> {
        let mut found = self.check();
        if !found.is_empty() {
            let others: Vec<String> = (0..self.lines().len()).filter(|index| !lines.contains(index)).map(|index| format!("{}/", self.line_pointer(index))).collect();
            found.retain(|problem| !others.iter().any(|other| problem.pointer.starts_with(other)));
        }
        found
    }

    /// Each row that makes the model invalid, with what is then wrong: the row from which on a
    /// problem that is there in the end, in `after`, stays. Later rows may put right what an
    /// earlier one breaks.
    fn made_invalid_by(&self, changes: &[ChangedValue], after: &Model, lines: &[usize]) -> Vec<(usize, String)> {
        let left = after.unsound(lines);
        if left.is_empty() {
            return Vec::new();
        }
        let before = self.unsound(lines);
        let mut left: Vec<Problem> = left.into_iter().filter(|problem| !before.contains(problem)).collect();
        // A class that changed with its objects has their problems too: once is enough.
        if left.iter().any(|problem| !problem.pointer.starts_with("/classes/")) {
            left.retain(|problem| !problem.pointer.starts_with("/classes/"));
        }
        let mut since: Vec<Option<usize>> = vec![None; left.len()];
        let mut model = self.clone();
        let mut held = Held::default();
        for (row, change) in changes.iter().enumerate() {
            let _ = model.change(change, &mut held);
            let now = model.unsound(lines);
            for (problem, since) in left.iter().zip(&mut since) {
                *since = if now.contains(problem) { since.or(Some(row)) } else { None };
            }
        }
        let mut rows: BTreeMap<usize, Vec<&Problem>> = BTreeMap::new();
        for (problem, since) in left.iter().zip(since) {
            rows.entry(since.unwrap_or(changes.len() - 1)).or_default().push(problem);
        }
        rows.into_iter()
            .map(|(row, problems)| {
                let of = problems[0].name.as_ref().map_or(String::new(), |name| format!(" at `{name}`"));
                let more = if problems.len() > 1 { format!(", and {} more like it", problems.len() - 1) } else { String::new() };
                (row, format!("the model can't run with this value{of}: {}{more}", problems[0].message))
            })
            .collect()
    }

    /// The objects a row names, before looking at what they have: those named and those of its
    /// classes, or all, without its exceptions, by index in file order.
    fn named_by(&self, change: &ChangedValue) -> Result<Vec<usize>, Vec<Wrong>> {
        let mut wrong = Vec::new();
        let index: HashMap<&str, usize> = self.instances.iter().enumerate().rev().map(|(index, instance)| (instance.name.as_str(), index)).collect();
        let is_class = |name: &str| BUILT_IN_OBJECT_CLASSES.contains(&name) || self.class(name).is_some();
        let mut members = |objects: &[String], classes: &[String], at: &str| {
            let mut members = HashSet::new();
            for (place, name) in objects.iter().enumerate() {
                match index.get(name.as_str()) {
                    Some(&found) => {
                        members.insert(found);
                    }
                    None => {
                        let hint = if is_class(name) { ": it is a class, which goes into `classes`".to_string() } else { crate::suggest::did_you_mean(name, self.instances.iter().map(|instance| instance.name.as_str())) };
                        wrong.push((format!("{at}/objects/{place}"), format!("there is no object `{name}`{hint}")));
                    }
                }
            }
            for (place, name) in classes.iter().enumerate() {
                let at = format!("{at}/classes/{place}");
                if self.is_mu_class(name) {
                    wrong.push((at, format!("`{name}` is an MU class, and a scenario changes only objects' values: give its Sources another `mu_class`")));
                } else if self.is_table_class(name) {
                    wrong.push((at, format!("`{name}` is a class of tables, which a scenario can't change")));
                } else if is_class(name) {
                    members.extend(self.instances_of(name).into_iter().map(|id| id as usize));
                } else {
                    let hint = if index.contains_key(name.as_str()) {
                        ": it is an object, which goes into `objects`".to_string()
                    } else {
                        crate::suggest::did_you_mean(name, BUILT_IN_OBJECT_CLASSES.into_iter().chain(self.classes.iter().map(|class| class.name.as_str())))
                    };
                    wrong.push((at, format!("there is no class `{name}`{hint}")));
                }
            }
            members
        };
        let named = members(&change.objects, &change.classes, "");
        let out = members(&change.except.objects, &change.except.classes, "/except");
        if !wrong.is_empty() {
            return Err(wrong);
        }
        Ok((0..self.instances.len()).filter(|at| (change.all || named.contains(at)) && !out.contains(at)).collect())
    }

    /// The classes a row reaches as classes with every object they have, by index, with their
    /// values as they are. They change with their objects, for what reads a class: a needed line
    /// sizes its Stations by the class's time.
    fn classes_reached_whole(&self, change: &ChangedValue, named: &[usize]) -> Vec<(usize, Resolved)> {
        let is_one_of = |class: &str, of: &[String]| of.iter().any(|name| self.is_of_class(class, name));
        (0..self.classes.len())
            .filter_map(|index| {
                let class = &self.classes[index].name;
                let reached = (change.all || is_one_of(class, &change.classes)) && !is_one_of(class, &change.except.classes);
                let resolved = self.resolve_class(class).filter(|resolved| reached && has_changeable(resolved, &change.attribute))?;
                let whole = self.instances_of(class).into_iter().all(|object| named.contains(&(object as usize)));
                whole.then_some((index, resolved))
            })
            .collect()
    }

    /// Why `name` is no object `attribute` can name in this model: said once at the row, rather than
    /// at each object it reaches.
    fn named_value_problem(&self, attribute: &Changeable, name: &str) -> Option<String> {
        match attribute.value_type().as_ref().and_then(ValueType::single) {
            Some(kind @ (Type::Object(Some(_)) | Type::Class(_))) => self.unfit_value(&crate::OwnValue::Text(name.to_string()), kind),
            _ => self.destination_problem(name),
        }
    }

    /// The attribute `name` as a class of objects declares it. MUs' are none a scenario changes.
    fn own_of_objects(&self, name: &str) -> Option<&OwnAttribute> {
        let declares = |class: &&crate::Class| class.attributes.own_attributes.iter().flatten().any(|own| own.name == name);
        let class = self.classes.iter().filter(declares).find(|class| !self.is_mu_class(&class.name))?;
        class.attributes.own_attributes.iter().flatten().find(|own| own.name == name)
    }

    /// The type of the fixed values a row gives `attribute` in this model: one of the user's own has
    /// its declared type. `None` for one no class of objects declares.
    pub fn changed_type(&self, attribute: &Changeable) -> Option<ValueType> {
        match attribute {
            Changeable::Own(name) => self.own_of_objects(name).map(|own| ValueType::Single(own.kind.clone())),
            attribute => attribute.value_type(),
        }
    }

    /// The attributes of the user's own a scenario can change in this model, by name: those classes of
    /// objects declare, but for tables and lists.
    pub fn own_changeable(&self) -> Vec<Changeable> {
        let names: std::collections::BTreeSet<&String> = self
            .classes
            .iter()
            .filter(|class| !self.is_mu_class(&class.name))
            .flat_map(|class| class.attributes.own_attributes.iter().flatten())
            .filter(|own| !matches!(own.kind, Type::Table | Type::List(_)))
            .map(|own| &own.name)
            .collect();
        names.into_iter().map(|name| Changeable::Own(name.clone())).collect()
    }

    /// As [`Changeable::wrong_type`], for an attribute of the user's own by its declared type: nothing
    /// for one no class of objects declares, which is a problem of its own.
    pub fn wrong_changed_value(&self, attribute: &Changeable, value: &Value) -> Option<String> {
        let Changeable::Own(name) = attribute else { return attribute.wrong_type(value) };
        let kind = &self.own_of_objects(name)?.kind;
        match attribute.read(value) {
            Err(message) => Some(message),
            Ok(_) if matches!(kind, Type::Table | Type::List(_)) => None,
            Ok(NewValue::Own(own)) if own.relative().is_none() => self.own_value_problem(&own, kind),
            Ok(value) => self.own_changed(name, kind, &value).err().filter(|_| !takes_relative(kind)),
        }
    }

    /// Why a row can't change an attribute of the user's own called `name`, if it can't: no class of
    /// objects declares it, or it holds rows.
    fn not_changeable(&self, name: &str) -> Option<String> {
        if let Some(own) = self.own_of_objects(name) {
            let rows = matches!(own.kind, Type::Table | Type::List(_));
            return rows.then(|| format!("`{name}` is {}, and a scenario changes no table's or list's rows", crate::types::with_article(&own.kind)));
        }
        if self.mus_have(name) {
            return Some(format!("`{name}` is an attribute of MUs, and a scenario changes only objects' values: give their Sources another `mu_class`"));
        }
        let own = self.own_changeable();
        let known = Changeable::ALL.iter().chain(&own).map(Changeable::name);
        Some(match crate::suggest::closest(name, known) {
            Some(close) => format!("there is no attribute `{name}`: did you mean `{close}`?"),
            None => {
                let names: Vec<&str> = Changeable::ALL.iter().chain(&own).map(Changeable::name).collect();
                format!("there is no attribute `{name}`, and no class declares it in `own_attributes`: a scenario changes {}", names.join(", "))
            }
        })
    }

    /// The value a row gives the attribute of the user's own `name`, of type `kind`, or why it can't:
    /// `"-10%"` is relative to each object's own where the type takes that, and the text itself for a
    /// `String`.
    fn own_changed(&self, name: &str, kind: &Type, value: &NewValue) -> Result<NewValue, String> {
        let relative = match value {
            NewValue::Relative(percent) => Some(*percent),
            NewValue::Own(own) if !matches!(kind, Type::String | Type::Enum(_) | Type::Object(_)) => own.relative(),
            _ => None,
        };
        if let Some(percent) = relative {
            let new = NewValue::Relative(percent);
            return match kind {
                Type::Share => Err(format!("`{name}` takes only a fixed value, such as \"94%\": 10% less of a share could be read two ways")),
                Type::Int => Err(format!("`{name}` takes only a fixed value, a whole number")),
                kind if !takes_relative(kind) => Err(format!("`{name}` takes no relative value")),
                _ => Changeable::Own(name.to_string()).value_problem(&new).map_or(Ok(new), Err),
            };
        }
        let NewValue::Own(own) = value else { return Err(format!("`{name}` can't be {}", value.text())) };
        match (self.unfit_value(own, kind), crate::coerce(own, kind)) {
            (Some(message), _) => Err(message),
            (None, Some(own)) => Ok(NewValue::Own(own)),
            (None, None) => Err(format!("`{name}` can't be {}", value.text())),
        }
    }

    /// Writes the values scenarios give attributes of the user's own in their types' one form, as
    /// `write_own_values_by_type` does those of classes and instances. One that isn't of its type stays as
    /// it is, a problem of its scenario.
    pub(crate) fn write_changed_values_by_type(&mut self) {
        let kinds: HashMap<String, Type> = self.own_changeable().iter().filter_map(|own| Some((own.name().to_string(), self.own_of_objects(own.name())?.kind.clone()))).collect();
        if kinds.is_empty() {
            return;
        }
        let proposed = |request: &Request| request.state == RequestState::Waiting;
        let mut scenarios = std::mem::take(&mut self.scenarios);
        let mut requests = std::mem::take(&mut self.requests);
        let drafts = requests.iter_mut().filter(|request| proposed(request)).flat_map(|request| &mut request.scenarios).filter_map(|draft| draft.scenario.as_mut());
        for row in scenarios.iter_mut().chain(drafts).flat_map(|scenario| &mut scenario.changes) {
            let Changeable::Own(name) = &row.attribute else { continue };
            let Some(kind) = kinds.get(name) else { continue };
            let typed = match &row.value {
                NewValue::Own(own) if takes_relative(kind) && own.relative().is_some() => own.relative().map(NewValue::Relative),
                NewValue::Own(own) if own.relative().is_none() => crate::coerce(own, kind).map(NewValue::Own),
                _ => None,
            };
            if let Some(typed) = typed {
                row.value = typed;
            }
        }
        (self.scenarios, self.requests) = (scenarios, requests);
    }

    /// The texts scenarios' rows give attributes of the user's own, which lines may compare with.
    pub(crate) fn values_in_scenarios(&self) -> impl Iterator<Item = (&str, &OwnValue)> {
        self.scenarios.iter().flat_map(|scenario| &scenario.changes).filter_map(|row| match (&row.attribute, &row.value) {
            (Changeable::Own(name), NewValue::Own(value)) => Some((name.as_str(), value)),
            _ => None,
        })
    }

    /// Whether an object of `class`, or of a class derived from it, can have the attribute of the
    /// user's own `name`.
    fn some_have(&self, class: &str, name: &str) -> bool {
        let has = |class: &str| self.resolve_class(class).is_some_and(|resolved| resolved.own(name).is_some());
        has(class) || self.classes.iter().any(|derived| self.is_of_class(&derived.name, class) && has(&derived.name))
    }

    /// Applies a row, giving the objects whose value it changed, or everything wrong with it,
    /// the model then partly changed. An object that hasn't what the row changes is passed over
    /// when `all` or a class brings it, and wrong when the row names it.
    pub(crate) fn change(&mut self, change: &ChangedValue, held: &mut Held) -> Result<Vec<usize>, Vec<Wrong>> {
        let named = self.named_by(change)?;
        let attribute = &change.attribute;
        let mut wrong = Vec::new();
        // What it gives an attribute of the user's own, of its type.
        let mut own_value = None;
        if let Some(message) = attribute.value_problem(&change.value) {
            wrong.push(("/value".to_string(), message));
        } else if let NewValue::Object(name) | NewValue::Class(name) = &change.value
            && let Some(message) = self.named_value_problem(attribute, name)
        {
            wrong.push(("/value".to_string(), message));
        } else if let Changeable::Own(name) = attribute {
            if let Some(message) = self.not_changeable(name) {
                return Err(vec![("/attribute".to_string(), message)]);
            }
            match self.own_of_objects(name).map(|own| self.own_changed(name, &own.kind, &change.value)) {
                Some(Ok(value)) => own_value = Some(value),
                Some(Err(message)) => wrong.push(("/value".to_string(), message)),
                None => {}
            }
        }
        // A class has one built-in class at its root, so all of its objects have a built-in attribute,
        // or none has. One of the user's own only some may have.
        for (place, class) in change.classes.iter().enumerate() {
            if let Changeable::Own(name) = attribute {
                if !self.some_have(class, name) {
                    wrong.push((format!("/classes/{place}"), format!("`{class}` has no `{name}`: no class it is or derives from declares it, and none derived from it")));
                }
            } else if let Some((_, built_in)) = self.chain(class)
                && !attribute.applies_to(built_in)
            {
                wrong.push((format!("/classes/{place}"), format!("`{class}` has no `{}`: {} {built_in} hasn't one", attribute.name(), crate::article(built_in))));
            }
        }
        if !wrong.is_empty() {
            return Err(wrong);
        }
        // Worked out before anything changes, a class's value being part of its objects'.
        let classes = if attribute.about_breakdowns() { Vec::new() } else { self.classes_reached_whole(change, &named) };
        let mut changed = Vec::new();
        let mut texts = HashSet::new();
        for &index in &named {
            let Some(resolved) = self.resolve(index) else { continue };
            let name = self.instances[index].name.clone();
            let place = change.objects.iter().position(|object| *object == name);
            if !has_changeable(&resolved, attribute) {
                if let Some(place) = place {
                    let built_in = resolved.built_in;
                    let why = if matches!(attribute, Changeable::Own(_)) { format!("no class of `{}`'s declares it", self.instances[index].class) } else { format!("{} {built_in} hasn't one", crate::article(built_in)) };
                    wrong.push((format!("/objects/{place}"), format!("`{name}` has no `{}`: {why}", attribute.name())));
                }
                continue;
            }
            if let (Changeable::Own(own), Some(value)) = (attribute, &own_value) {
                let Some(has) = resolved.own(own) else { continue };
                if let (Type::String, OwnValue::Text(text)) = (&has.kind, &has.value) {
                    texts.insert(text.clone());
                }
                give_own(&mut self.instances[index].attributes, own, changed_own(&has.value, value));
                changed.push(index);
            } else if attribute.about_breakdowns() {
                let mut list = resolved.attributes.failures.unwrap_or_default();
                if change_breakdowns(&mut list, change, index, held) {
                    self.instances[index].attributes.failures = Some(list);
                    changed.push(index);
                } else if let Some(place) = place
                    && !change.only_turns_off_breakdowns()
                {
                    wrong.push((format!("/objects/{place}"), format!("`{name}` has no {}", change.breakdowns_text())));
                }
            } else if let (Changeable::Of(Attribute::ProcessTime), NewValue::Relative(_), Some(code)) = (attribute, &change.value, &resolved.attributes.process_time_code) {
                let at = place.map_or_else(String::new, |place| format!("/objects/{place}"));
                wrong.push((at, format!("`{name}`'s process time comes from the code function `{}`, which a value in percent can't change: write a time", code.function)));
            } else if let (Changeable::Of(Attribute::ProcessTime), NewValue::Relative(_), Some(cell)) = (attribute, &change.value, cell_of(&resolved.attributes)) {
                let at = place.map_or_else(String::new, |place| format!("/objects/{place}"));
                wrong.push((at, format!("`{name}`'s process time comes from the table's cell `{cell}`, which a value in percent can't change: write a time")));
            } else {
                let by_orders = resolved.attributes.orders.as_ref().filter(|_| *attribute == Changeable::Of(Attribute::Limit));
                // Its orders say how many: passed over like an object without a limit, unless the row
                // names it.
                if let (Some(orders), Some(place)) = (by_orders, place) {
                    wrong.push((format!("/objects/{place}"), format!("`{name}` has no `limit` to change: it works off the order list `{orders}`, which says how many MUs it makes")));
                }
                if by_orders.is_none() {
                    changed.push(index);
                }
                change_attribute(&mut self.instances[index].attributes, &resolved.attributes, change, Holder::Object(index), held);
            }
        }
        for (index, has) in classes {
            let class = &mut self.classes[index].attributes;
            match (attribute, &own_value) {
                (Changeable::Own(name), Some(value)) => {
                    let Some(has) = has.own(name) else { continue };
                    if let (Type::String, OwnValue::Text(text)) = (&has.kind, &has.value) {
                        texts.insert(text.clone());
                    }
                    let new = changed_own(&has.value, value);
                    // The class that declares it gives its value as the default.
                    match class.own_attributes.iter_mut().flatten().find(|own| own.name == *name) {
                        Some(declared) => declared.default = Some(new),
                        None => give_own(class, name, new),
                    }
                }
                _ => change_attribute(class, &has.attributes, change, Holder::Class(index), held),
            }
        }
        if let Changeable::Own(name) = attribute {
            if !texts.is_empty() {
                self.texts_replaced.entry(name.clone()).or_default().extend(texts);
            }
        }
        // With no breakdowns to turn off, they are off, and an empty model may say so too.
        let fine = change.only_turns_off_breakdowns() && (change.all || !named.is_empty());
        if changed.is_empty() && wrong.is_empty() && !fine {
            let message = if named.is_empty() {
                REACHES_NOTHING.to_string()
            } else if attribute.about_breakdowns() {
                format!("{REACHES_NOTHING} with {}", change.breakdowns_text())
            } else {
                format!("{REACHES_NOTHING} with `{}`", attribute.name())
            };
            wrong.push((String::new(), message));
        }
        if wrong.is_empty() { Ok(changed) } else { Err(wrong) }
    }
}

/// Whether an object or class with these values has what a row changes.
fn has_changeable(resolved: &Resolved, attribute: &Changeable) -> bool {
    match attribute {
        Changeable::Own(name) => resolved.own(name).is_some(),
        attribute => attribute.applies_to(resolved.built_in),
    }
}

/// The value of an attribute of the user's own that is `now` once a row gives it `value`.
fn changed_own(now: &OwnValue, value: &NewValue) -> OwnValue {
    match (now, value) {
        (_, NewValue::Own(value)) => value.clone(),
        (OwnValue::Time(time), NewValue::Relative(by)) => OwnValue::Time(scaled_time(*time, *by)),
        (OwnValue::Number(number), NewValue::Relative(by)) => OwnValue::Number(number * (100.0 + by) / 100.0),
        (now, _) => now.clone(),
    }
}

/// Gives an instance or class a value of its own for the attribute of the user's own `name`.
fn give_own(attributes: &mut Attributes, name: &str, value: OwnValue) {
    match attributes.own_values.iter_mut().find(|(own, _)| own == name) {
        Some((_, own)) => *own = value,
        None => attributes.own_values.push((name.to_string(), value)),
    }
}

impl OwnValue {
    /// What it changes a value by where it is written as `-10%`, in percent.
    fn relative(&self) -> Option<f64> {
        if let OwnValue::Text(text) = self { signed_percent(text) } else { None }
    }
}

impl ChangedValue {
    /// Whether it turns off all breakdowns, which is already so where there are none.
    pub(crate) fn only_turns_off_breakdowns(&self) -> bool {
        self.attribute == Changeable::Breakdowns && self.profile.is_none()
    }

    /// What an object without the breakdowns it is about hasn't.
    fn breakdowns_text(&self) -> String {
        match &self.profile {
            Some(profile) => format!("failure profile `{profile}`"),
            None => "breakdowns".to_string(),
        }
    }
}

/// Changes the failure profiles a row is about, saying whether there were any.
fn change_breakdowns(list: &mut Vec<Failures>, change: &ChangedValue, index: usize, held: &mut Held) -> bool {
    let meant = |failures: &Failures| change.profile.as_ref().is_none_or(|profile| failures.name == *profile);
    if !list.iter().any(meant) {
        return false;
    }
    if change.value == NewValue::Off {
        // A profile without a stream has its place's: kept, or those after one taken out would
        // draw other random numbers than in the model.
        for (place, failures) in list.iter_mut().enumerate() {
            failures.stream.get_or_insert(place as u64);
        }
        list.retain(|failures| !meant(failures));
        return true;
    }
    for failures in list.iter_mut().filter(|failures| meant(failures)) {
        let key = (index, failures.name.clone());
        let repair = match change.value {
            NewValue::Share(percent) => {
                failures.make_available(percent / 100.0);
                held.shares.insert(key, percent / 100.0);
                continue;
            }
            NewValue::Time(time) => time,
            NewValue::Relative(by) => scaled_time(failures.repair_time.mean(), by),
            _ => continue,
        };
        failures.repair_time = failures.repair_time.with_mean(repair);
        if let Some(&share) = held.shares.get(&key) {
            failures.make_available(share);
        }
    }
    true
}

/// Sets an attribute's value on the `own` attributes of an instance or class, given those it `has`
/// with its classes'.
fn change_attribute(own: &mut Attributes, has: &Attributes, change: &ChangedValue, holder: Holder, held: &mut Held) {
    let Changeable::Of(attribute) = change.attribute else { return };
    let time = |now: Option<SimTime>| match change.value {
        NewValue::Time(time) => Some(time),
        NewValue::Relative(by) => Some(scaled_time(now.unwrap_or(SimTime::ZERO), by)),
        _ => now,
    };
    let number = |now: Option<f64>| match change.value {
        NewValue::Number(number) => Some(number),
        NewValue::Relative(by) => Some(now.unwrap_or(0.0) * (100.0 + by) / 100.0),
        _ => now,
    };
    let count = |now: Option<u64>| if let NewValue::Count(count) = change.value { Some(count) } else { now };
    let yes = |now: Option<bool>| if let NewValue::YesNo(yes) = change.value { Some(yes) } else { now };
    let object = |now: Option<&String>| if let NewValue::Object(name) = &change.value { Some(name.clone()) } else { now.cloned() };
    match attribute {
        Attribute::Interval => own.interval = time(has.interval),
        Attribute::ProcessTime => {
            own.process_time = time(has.process_time);
            // A fixed time is every MU's, as setting it in the model is. A relative one is each
            // line's too.
            own.process_time_code = None;
            own.process_time_rules = match change.value {
                NewValue::Relative(by) => has.process_time_rules.as_ref().map(|lines| lines.iter().map(|line| scaled_line(line, by)).collect()),
                _ => None,
            };
        }
        Attribute::LoadTime => own.load_time = time(has.load_time),
        Attribute::UnloadTime => own.unload_time = time(has.unload_time),
        Attribute::IndexTime => own.index_time = time(has.index_time),
        Attribute::DwellingTime => own.dwelling_time = time(has.dwelling_time),
        Attribute::SwitchTime => own.switch_time = time(has.switch_time),
        Attribute::ReleaseTime => own.release_time = time(has.release_time),
        Attribute::TurnTime => own.turn_time = time(has.turn_time),
        Attribute::Speed => own.speed = number(has.speed),
        Attribute::Gap => own.gap = number(has.gap),
        Attribute::Capacity => {
            own.capacity = match change.value {
                NewValue::Unlimited => Some(Capacity::Unlimited),
                _ => count(None).map(Capacity::Limited).or(has.capacity),
            }
        }
        Attribute::StartingMus => own.starting_mus = count(has.starting_mus),
        // Beside orders it doesn't count, until a row gives an MU class in their place.
        Attribute::Limit if has.orders.is_some() => {
            count(None).and_then(|limit| held.limits.insert(holder, limit));
        }
        Attribute::Limit => own.limit = count(has.limit),
        // An order list says which MU classes a Source makes and how many, so what it had for that
        // goes, as when the model is given one.
        Attribute::Orders => {
            own.orders = object(has.orders.as_ref());
            own.mu_class = None;
            own.limit = None;
            // Its class's too, which gives way when all the class gets orders.
            if let Some(limit) = has.limit {
                held.limits.insert(holder, limit);
            }
        }
        // The other way round, its orders go, and the limit it had before them counts again.
        Attribute::MuClass => {
            if let NewValue::Class(class) = &change.value {
                own.mu_class = Some(class.clone());
                own.orders = None;
                own.limit = held.limits.remove(&holder).or(own.limit);
            }
        }
        Attribute::Detour => own.detour = object(has.detour.as_ref()),
        Attribute::Accumulating => own.accumulating = yes(has.accumulating),
        Attribute::StopFreezesDwelling => own.stop_freezes_dwelling = yes(has.stop_freezes_dwelling),
        _ => {}
    }
}

/// The first cell of a table a process time by lines reads its time from, if one does.
fn cell_of(has: &Attributes) -> Option<String> {
    has.process_time_rules.iter().flatten().find_map(|line| TimeLine::parse(line).ok()?.cell().map(|cell| cell.text()))
}

/// A line of a process time by rules with its time changed, one that gives `default` as it is.
fn scaled_line(text: &str, by: f64) -> String {
    let Ok(mut line) = TimeLine::parse(text) else { return text.to_string() };
    if let crate::rules::LineTime::Fixed(time, written) = &mut line.then {
        *time = scaled_time(*time, by);
        *written = format!("{}s", crate::expect::plain(time.as_secs_f64()));
    }
    line.text()
}

// ---------- What can be wrong whatever the objects ----------

impl Model {
    /// The problems of the model's scenarios and of the lines naming them that don't depend on
    /// the objects: names, settings, rows that say nothing sound, a line counting nowhere.
    pub(crate) fn scenario_form_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        for (index, scenario) in self.scenarios.iter().enumerate() {
            let pointer = format!("/scenarios/{index}");
            if !scenario.name.is_empty() && self.scenarios[..index].iter().any(|earlier| earlier.name == scenario.name) {
                problems.push(Problem { pointer: format!("{pointer}/name"), name: Some(scenario.name.clone()), message: "another scenario already has this name".into() });
            }
            problems.extend(scenario.form_problems(&pointer));
        }
        for line in self.lines() {
            let pointer = line.place.pointer();
            let id = Some(line.expectation.id.clone()).filter(|id| !id.is_empty());
            let mut problem = |at: String, message: String| problems.push(Problem { pointer: format!("{pointer}{at}"), name: id.clone(), message });
            let named = &line.expectation.scenarios;
            if line.expectation.is_layout_rule() {
                if !named.is_empty() {
                    problem("/scenarios".into(), "a layout rule is about the model itself and counts in no scenario: leave `scenarios` out".into());
                }
                continue;
            }
            if named.is_empty() {
                let known = if self.scenarios.is_empty() { String::new() } else { format!(": the model has {}", quoted(self.scenarios.iter().map(|scenario| scenario.name.as_str()))) };
                problem(String::new(), format!("an expectation names in `scenarios` at least one scenario it counts in{known}"));
            }
            for (place, name) in named.iter().enumerate() {
                if named[..place].contains(name) {
                    problem(format!("/scenarios/{place}"), format!("it names `{name}` twice"));
                } else if matches!(line.place, crate::LinePlace::Agreed(_)) && self.scenario(name).is_none() {
                    // A draft's may be its request's own, or gone since: `request_warnings`.
                    problem(format!("/scenarios/{place}"), self.no_scenario(name));
                }
            }
        }
        for (at, request) in self.requests.iter().enumerate().filter(|(_, request)| request.state == RequestState::Waiting) {
            for (place, draft) in request.scenarios.iter().enumerate() {
                let pointer = format!("/requests/{at}/scenarios/{place}");
                let earlier = &request.scenarios[..place];
                let mut problem = |field: &str, message: String| problems.push(Problem { pointer: format!("{pointer}/{field}"), name: Some(request.id.clone()).filter(|id| !id.is_empty()), message });
                if let Some(out) = &draft.replaces
                    && earlier.iter().any(|earlier| earlier.replaces.as_ref() == Some(out))
                {
                    problem(draft.out_field(), format!("this request already replaces or removes `{out}`"));
                }
                if let Some(scenario) = &draft.scenario {
                    if !scenario.name.is_empty() && earlier.iter().filter_map(|earlier| earlier.scenario.as_ref()).any(|earlier| earlier.name == scenario.name) {
                        problem("name", format!("this request already proposes a scenario `{}`", scenario.name));
                    }
                    problems.extend(scenario.form_problems(&pointer));
                }
            }
        }
        problems
    }

    fn no_scenario(&self, name: &str) -> String {
        let names = || self.scenarios.iter().map(|scenario| scenario.name.as_str());
        let hint = match crate::suggest::closest(name, names()) {
            Some(close) => format!(": did you mean `{close}`?"),
            None if self.scenarios.is_empty() => ": the model has none".to_string(),
            None => format!(": the model has {}", quoted(names())),
        };
        format!("there is no scenario `{name}`{hint}")
    }
}

impl Scenario {
    fn form_problems(&self, pointer: &str) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut problem = |at: &str, message: String| problems.push(Problem { pointer: format!("{pointer}{at}"), name: Some(self.name.clone()).filter(|name| !name.is_empty()), message });
        if self.name.trim().is_empty() {
            problem("/name", "a scenario needs a name, such as `A bad month`".into());
        } else if self.name.trim() != self.name {
            problem("/name", "a name can't start or end with spaces".into());
        }
        run_problems(&self.run, &mut problem);
        for (row, change) in self.changes.iter().enumerate() {
            let at = format!("/changes/{row}");
            if change.all && !(change.objects.is_empty() && change.classes.is_empty()) {
                problem(&format!("{at}/all"), "`all` already stands for every object: leave out `objects` and `classes`, or name what it isn't for in `except`".into());
            } else if !change.all && change.objects.is_empty() && change.classes.is_empty() {
                problem(&at, "a row names the objects it changes in `objects` or `classes`, or every one with `\"all\": true`".into());
            }
            if change.profile.is_some() && !change.attribute.about_breakdowns() {
                problem(&format!("{at}/profile"), format!("`profile` names a failure profile, so it goes only with `breakdowns`, `availability` or `repair_time`, not `{}`", change.attribute.name()));
            }
            if let Some(message) = change.attribute.value_problem(&change.value) {
                problem(&format!("{at}/value"), message);
            }
        }
        problems
    }
}

// ---------- Changing the scenarios ----------

impl ScenarioDraft {
    /// The key it names an existing scenario under.
    fn out_field(&self) -> &'static str {
        if self.scenario.is_some() { "replaces" } else { "removes" }
    }
}

/// What scenarios' names become: another name, or `None` once removed.
type Renames = HashMap<String, Option<String>>;

/// The scenarios a line names once renamed and removed, each once.
fn renamed_in(named: &[String], renames: &Renames) -> Vec<String> {
    let mut left: Vec<String> = Vec::new();
    for name in named {
        let now = renames.get(name).cloned().unwrap_or_else(|| Some(name.clone()));
        if let Some(now) = now.filter(|now| !left.contains(now)) {
            left.push(now);
        }
    }
    left
}

impl Model {
    /// Renames the scenario, in the expectations and waiting requests' drafts too.
    pub fn rename_scenario(&mut self, from: &str, to: &str) -> Result<(), String> {
        if self.scenario(from).is_none() {
            return Err(self.no_scenario(from));
        }
        if from != to && self.scenario(to).is_some() {
            return Err(format!("another scenario is already called `{to}`"));
        }
        for scenario in self.scenarios.iter_mut().filter(|scenario| scenario.name == from) {
            scenario.name = to.to_string();
        }
        self.carry(&Renames::from([(from.to_string(), Some(to.to_string()))]), None);
        Ok(())
    }

    /// Removes the scenario, and its name from the lines that count in another one too. Refused
    /// while an expectation counts in it alone.
    pub fn remove_scenario(&mut self, name: &str) -> Result<(), String> {
        if self.scenario(name).is_none() {
            return Err(self.no_scenario(name));
        }
        let alone: Vec<&str> = self.expectations.iter().filter(|line| !line.scenarios.is_empty() && line.scenarios.iter().all(|named| named == name)).map(|line| line.id.as_str()).collect();
        if !alone.is_empty() {
            return Err(counts_alone(&alone, name));
        }
        self.scenarios.retain(|scenario| scenario.name != name);
        self.carry(&Renames::from([(name.to_string(), None)]), None);
        Ok(())
    }

    /// Carries scenarios' new names, and their going, into the agreed lines and the drafts of
    /// waiting requests but the one at `except`. A draft that counted only in one that is gone
    /// still names it, so the user can be told.
    fn carry(&mut self, renames: &Renames, except: Option<usize>) {
        for line in &mut self.expectations {
            line.scenarios = renamed_in(&line.scenarios, renames);
        }
        for (_, request) in self.requests.iter_mut().enumerate().filter(|(at, request)| Some(*at) != except && request.state == RequestState::Waiting) {
            for line in request.drafts.iter_mut().filter_map(|draft| draft.line.as_mut()) {
                let left = renamed_in(&line.scenarios, renames);
                if !left.is_empty() {
                    line.scenarios = left;
                }
            }
            for draft in &mut request.scenarios {
                if let Some(Some(now)) = draft.replaces.as_ref().and_then(|out| renames.get(out)) {
                    // Its new version keeps the name, unless it was to have another.
                    if let Some(scenario) = draft.scenario.as_mut().filter(|scenario| Some(&scenario.name) == draft.replaces.as_ref()) {
                        scenario.name = now.clone();
                    }
                    draft.replaces = Some(now.clone());
                }
            }
        }
    }

    /// What keeps the request from being accepted, as to its scenarios, by where in it.
    pub(crate) fn scenarios_not_acceptable(&self, request: &Request) -> Vec<Wrong> {
        let mut found = Vec::new();
        let renames = renames_of(request);
        for (place, draft) in request.scenarios.iter().enumerate() {
            if let Some(out) = &draft.replaces
                && self.scenario(out).is_none()
            {
                found.push((format!("/scenarios/{place}/{}", draft.out_field()), self.no_scenario(out)));
            }
        }
        let mut names: Vec<&str> = self.scenarios.iter().map(|scenario| scenario.name.as_str()).filter(|name| !renames.contains_key(*name)).collect();
        for (place, draft) in request.scenarios.iter().enumerate() {
            let Some(scenario) = &draft.scenario else { continue };
            if names.contains(&scenario.name.as_str()) {
                found.push((format!("/scenarios/{place}/name"), format!("there is already a scenario `{}`: to change it, name it in `replaces`", scenario.name)));
            } else {
                names.push(&scenario.name);
            }
        }
        for (place, line) in request.drafts.iter().enumerate().filter_map(|(place, draft)| Some((place, draft.line.as_ref()?))) {
            for (at, name) in line.scenarios.iter().enumerate().filter(|(_, name)| !names.contains(&name.as_str())) {
                let message = if renames.get(name.as_str()) == Some(&None) { format!("this request removes the scenario `{name}`") } else { self.no_scenario(name) };
                found.push((format!("/drafts/{place}/scenarios/{at}"), message));
            }
        }
        let out: Vec<&str> = request.takes_out().collect();
        for (place, name) in request.scenarios.iter().enumerate().filter(|(_, draft)| draft.scenario.is_none()).filter_map(|(place, draft)| Some((place, draft.replaces.as_ref()?))) {
            let left = |line: &&crate::Expectation| !out.contains(&line.id.as_str()) && line.scenarios.contains(name) && renamed_in(&line.scenarios, &renames).is_empty();
            let alone: Vec<&str> = self.expectations.iter().filter(left).map(|line| line.id.as_str()).collect();
            if !alone.is_empty() {
                found.push((format!("/scenarios/{place}/removes"), counts_alone(&alone, name)));
            }
        }
        found
    }

    /// Makes the scenarios the request at `index` proposes the model's, before its lines are.
    pub(crate) fn accept_scenarios(&mut self, index: usize) {
        let request = self.requests[index].clone();
        let mut now: Vec<Scenario> = Vec::new();
        for scenario in &self.scenarios {
            match request.scenarios.iter().find(|draft| draft.replaces.as_ref() == Some(&scenario.name)) {
                None => now.push(scenario.clone()),
                Some(draft) => now.extend(draft.scenario.clone()),
            }
        }
        now.extend(request.scenarios.iter().filter(|draft| draft.replaces.is_none()).filter_map(|draft| draft.scenario.clone()));
        self.scenarios = now;
        self.carry(&renames_of(&request), Some(index));
    }
}

fn counts_alone(ids: &[&str], name: &str) -> String {
    let (count, them) = if ids.len() == 1 { ("counts", "it") } else { ("count", "them") };
    format!("{} {count} in `{name}` alone: remove {them} first, or have {them} count in another scenario", quoted(ids.iter().copied()))
}

/// What the names of the scenarios a request replaces and removes become.
fn renames_of(request: &Request) -> Renames {
    request.scenarios.iter().filter_map(|draft| Some((draft.replaces.clone()?, draft.scenario.as_ref().map(|scenario| scenario.name.clone())))).collect()
}

// ---------- Warnings ----------

impl Model {
    /// What a model without problems has that is probably a mistake in how it is checked: in each
    /// scenario whose rows are sound, more than one run where every run is the same, an exception
    /// that excepts nothing, a process time a work plan overrules, and lines that can't be met;
    /// and lines from the real line that don't say where from.
    pub(crate) fn scenario_warnings(&self) -> Vec<Problem> {
        let mut warnings = Vec::new();
        let mut exact: Vec<usize> = Vec::new();
        for (index, scenario) in self.scenarios.iter().enumerate() {
            let pointer = format!("/scenarios/{index}");
            let Ok(run) = self.with_values_of(scenario, &pointer) else { continue };
            let mut warn = |at: String, message: String| warnings.push(Problem { pointer: format!("{pointer}{at}"), name: Some(scenario.name.clone()), message });
            if !run.random && run.settings.observations > 1 && !self.has_code() {
                warn("/observations".into(), format!("nothing is random in this scenario, so its {} runs are all the same: 1 is enough", run.settings.observations));
            }
            for (row, change) in scenario.changes.iter().enumerate() {
                for (at, name) in self.excepts_nothing(change) {
                    warn(format!("/changes/{row}/except/{at}"), format!("the row doesn't reach `{name}` anyway, so leaving it out changes nothing"));
                }
                if change.attribute == Changeable::Of(Attribute::ProcessTime)
                    && let Some((station, class)) = self.planned_time(&run.changed[row])
                {
                    warn(format!("/changes/{row}"), format!("the work plan of `{class}` gives `{station}` a process time of its own for those MUs, which this row doesn't change"));
                }
            }
            if run.random {
                exact.extend(&run.lines);
            }
            warnings.extend(self.bounds_in(scenario, &run));
        }
        for (index, line) in self.lines().iter().enumerate() {
            let Ok(check) = crate::expect::Check::parse(&line.expectation.text) else { continue };
            let numeric = matches!(check.target, crate::expect::Target::Number { .. });
            let mut warn = |at: &str, message: &str| warnings.push(Problem { pointer: format!("{}{at}", line.place.pointer()), name: Some(line.expectation.id.clone()), message: message.into() });
            if numeric && check.comparison == crate::expect::Comparison::Equal && check.tolerance.is_none() && !check.is_limit() && exact.contains(&index) {
                warn("/text", "it counts in a scenario with breakdowns, where `=` without a tolerance is met only by exactly that value in every run: give it a tolerance, such as `± 3%`");
            } else if check.tolerance.is_some() && line.expectation.source.as_deref().is_none_or(|source| source.trim().is_empty()) {
                warn("", "a reference figure says where it came from in its `source`, such as the line's MES for October");
            }
        }
        warnings
    }

    /// The exceptions of a row that aren't among what it reaches, by where they are.
    fn excepts_nothing<'c>(&self, change: &'c ChangedValue) -> Vec<(String, &'c str)> {
        if change.all {
            return Vec::new();
        }
        let reached = self.named_by(&ChangedValue { except: Except::default(), ..change.clone() }).unwrap_or_default();
        let of_class = |name: &String| self.instances_of(name).iter().any(|&id| reached.contains(&(id as usize)));
        let object = |name: &String| reached.iter().any(|&index| self.instances[index].name == *name);
        let objects = change.except.objects.iter().enumerate().filter(|(_, name)| !object(name)).map(|(place, name)| (format!("objects/{place}"), name.as_str()));
        let classes = change.except.classes.iter().enumerate().filter(|(_, name)| !of_class(name)).map(|(place, name)| (format!("classes/{place}"), name.as_str()));
        objects.chain(classes).collect()
    }

    /// The first of these Stations that a work plan gives a time of its own, with the MU class
    /// whose Source's MUs follow it.
    fn planned_time(&self, stations: &[usize]) -> Option<(String, String)> {
        (0..self.instances.len()).find_map(|source| {
            self.makes(source).into_iter().find_map(|made| {
                let station = made.plan.iter().filter(|step| step.process_time.is_some()).flat_map(|step| self.destination_members(&step.at).unwrap_or_default()).find(|member| stations.contains(member))?;
                Some((self.instances[station].name.clone(), made.class))
            })
        })
    }

    /// Each line that counts in the scenario called `name` and can't be met there, or contradicts
    /// another that does, worked out on the scenario's model.
    /// Empty when its rows aren't sound.
    pub fn scenario_bounds(&self, name: &str) -> Vec<Problem> {
        match (self.scenario(name), self.in_scenario(name)) {
            (Some(scenario), Some(Ok(run))) => self.bounds_in(scenario, &run),
            _ => Vec::new(),
        }
    }

    fn bounds_in(&self, scenario: &Scenario, run: &InScenario) -> Vec<Problem> {
        if run.lines.is_empty() {
            return Vec::new();
        }
        let turned_off = (0..self.instances.len()).filter(|&index| self.breakdowns_of(index).is_some_and(|list| !list.is_empty()) && run.model.breakdowns_of(index).is_none_or(|list| list.is_empty())).collect();
        let mut found = run.model.bounds_of(&run.lines, run.settings, turned_off);
        for problem in &mut found {
            problem.message = format!("in \"{}\", {}", scenario.name, problem.message);
        }
        found
    }
}
