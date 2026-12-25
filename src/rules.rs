//! Rules (ADR 0030): a decision written as when/then lines that an object reads in order when it
//! passes an MU on, the first line whose condition holds deciding. Between the built-in strategies
//! and user code: readable and checkable as the built-in ones are, without a program. A model file
//! writes them as text (`crabsim_model::rules`), which this module never sees: it holds them by
//! id, ready to run.
//!
//! A rule reads the MU it decides for (its class and next destination), the time of day, and
//! other objects' figures now, since statistics began or over a stretch before now, kept in buckets
//! by the objects it names (`StatisticsKeeper::watch`). Its answer is an order of exits to offer
//! the MU in, waiting in each one's line, as the built-in strategies' are: the best by a figure
//! first among those free, or the best alone to wait for, a named successor, round robin among
//! some, or the object's own strategy. Only objects with rules pay for them, and they pay their
//! lines per decision.
//!
//! A Station's process time can be lines too (`TimeRules`): the same conditions, without the next
//! destination, each line giving a time or the Station's own, decided as an MU enters (`Timed`).
//! Both read an MU's current step (`step = …`): its next destination, matched against every
//! destination standing for a listed class or instance.

use crate::decisions::Note;
use crate::figures::{Figure, Unit};
use crate::materialflow_objects::flows::{DestinationId, MoveableUnit, MuKindId};
use crate::materialflow_objects::{ModelObject, OtherObjects};
use crate::statistics::{MachineState, ObjectStatistics, StatisticsKeeper};
use crate::tables::Missing;
use crate::time::SimTime;
use crate::ObjectKind;
use std::sync::Arc;

/// A comparison in a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    AtLeast,
    AtMost,
    Above,
    Below,
    Equal,
    NotEqual,
}

impl Compare {
    pub fn holds(self, left: f64, right: f64) -> bool {
        match self {
            Compare::AtLeast => left >= right,
            Compare::AtMost => left <= right,
            Compare::Above => left > right,
            Compare::Below => left < right,
            Compare::Equal => left == right,
            Compare::NotEqual => left != right,
        }
    }
}

/// Over what time a figure is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleScope {
    /// As it is now: the MUs held, or the state.
    Now,
    /// Since statistics began, at Init or after the warm-up.
    SinceStart,
    /// Over the stretch of this length before now, kept in buckets: up to one bucket longer.
    Last(SimTime),
}

/// A figure of an object, as a rule reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub object: u32,
    pub figure: Figure,
    pub scope: RuleScope,
}

/// One side of a comparison.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Operand {
    Figure(Reading),
    /// In the figure's own unit: a share from 0 to 1, MUs an hour, seconds, a count.
    Number(f64),
    /// An object's value of its own attribute (ADR 0044, `this.<attribute>`), as the run holds it:
    /// a time in milliseconds.
    Object { object: u32, attribute: crate::attributes::AttributeId },
    /// The MU's value of an attribute (`mu.<attribute>`), as the run holds it.
    Mu(crate::attributes::AttributeId),
    /// A cell of a table (ADR 0044, `Cycle times[this, mu.class]`), by its place among the model's
    /// lookups. One without a value ends the run.
    Cell(crate::tables::LookupId),
}

/// A state a rule compares an object's with, as the statistics keep it: a stop by hand is failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateName {
    Busy,
    Blocked,
    Idle,
    Receiving,
    Loading,
    Unloading,
    /// An Assembly station holding its main MU while parts are missing (ADR 0036).
    WaitingForParts,
    Failed,
    Paused,
}

impl StateName {
    /// The state a rule reads for what the statistics keep an object doing.
    pub fn of(state: MachineState) -> StateName {
        match state {
            MachineState::Busy | MachineState::BusyNotFull | MachineState::BusyPartlyBlocked => StateName::Busy,
            MachineState::Blocked => StateName::Blocked,
            MachineState::Idle => StateName::Idle,
            MachineState::WaitingForParts => StateName::WaitingForParts,
            MachineState::Receiving => StateName::Receiving,
            MachineState::Loading => StateName::Loading,
            MachineState::Unloading => StateName::Unloading,
            MachineState::Failed => StateName::Failed,
            MachineState::Paused => StateName::Paused,
        }
    }
}

/// One condition of a rule.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// The MU's class, by its kind, is (or isn't) one of these.
    Class { kinds: Vec<MuKindId>, equal: bool },
    /// The MU's next destination is (or isn't) this one.
    Destination { destination: DestinationId, equal: bool },
    /// The MU's current step, its next destination, is (or isn't) one of these: every destination
    /// a listed class or instance stands for. An MU without a step is on none of them.
    Step { destinations: Vec<DestinationId>, equal: bool },
    /// The MU lies crosswise (or lengthwise): off a cross conveyor that sent it out sideways
    /// (ADR 0034). Only a conveyor's MUs can; an object without geometry's lie lengthwise.
    Orientation { crosswise: bool },
    /// The time of day, from the run's start, against a time between 0 and a day.
    TimeOfDay { compare: Compare, time: SimTime },
    /// A figure against a value or another figure. A figure with no value, such as a share
    /// measured over no time, holds nothing.
    Compare { left: Reading, compare: Compare, right: Operand },
    /// Any two operands (ADR 0044), such as `mu.weight > this.limit`: what `Compare` and
    /// `Attribute` can't say. One without a value, such as an attribute its MU or object lacks,
    /// holds nothing.
    Values { left: Operand, compare: Compare, right: Operand },
    /// An object's state now is (or isn't) this one.
    State { object: u32, state: StateName, equal: bool },
    /// The MU's value of an attribute against a number (ADR 0036, `mu.<attribute>`). An MU whose
    /// class lacks the attribute holds nothing.
    Attribute { attribute: crate::attributes::AttributeId, compare: Compare, value: f64 },
    /// How many MUs the MU carries, of these kinds or of any with none listed, against a number
    /// (ADR 0036, `mu.load`, `mu.load.<class>`): those on it, not what they carry in turn.
    Load { kinds: Vec<MuKindId>, compare: Compare, value: f64 },
}

/// What a rule reads beyond the MU and the objects themselves, in a run that has them: the MU's
/// attributes and its load (ADR 0036), objects' own attributes, and tables with the texts that
/// their headings and entries may be (ADR 0044).
#[derive(Clone, Copy, Default)]
pub struct MuFacts<'a> {
    pub values: Option<&'a crate::attributes::MuValues>,
    pub loads: Option<&'a crate::loads::Loads>,
    pub objects: Option<&'a crate::attributes::ObjectValues>,
    pub tables: Option<&'a crate::tables::Tables>,
    pub texts: Option<&'a crate::attributes::Texts>,
}

impl MuFacts<'_> {
    /// How many MUs `mu` carries, of `kinds`, or of any with none listed.
    pub(crate) fn load_count(&self, mu: u32, kinds: &[MuKindId]) -> u32 {
        let Some(loads) = self.loads else { return 0 };
        loads.load_of(mu).iter().filter(|carried| kinds.is_empty() || kinds.contains(&carried.mu.kind())).count() as u32
    }
}

/// What a rule decides.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Offers the MU to the successor at this exit alone, waiting for it.
    To(usize),
    /// Offers the MU to the exits in `among`, or all, by a figure each reads, the smallest or
    /// `largest` first, ties by exit order. With `wait`, only the best, which the MU waits for;
    /// otherwise every one in that order, the first free taking it.
    Best { figure: Figure, scope: RuleScope, largest: bool, among: Vec<usize>, wait: bool },
    /// Round robin among the exits in `among`, the object's turn going on as by its own strategy.
    RoundRobin { among: Vec<usize> },
    /// The object's own ranking among the exits in `among`: it must be weighted.
    Weighted { among: Vec<usize> },
    /// The object's own strategy.
    Default,
}

/// One line: `when` the conditions hold, in groups any of which holding with all its conditions,
/// `then` the action. A line with no condition always holds.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleLine {
    /// Conditions joined by `or` between groups and `and` within one.
    pub when: Vec<Vec<Condition>>,
    pub then: Action,
}

/// An object's rules, the first line that holds deciding, and when none holds, its own strategy.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rules {
    pub lines: Vec<RuleLine>,
}

impl Rules {
    /// Every object and stretch the rules read over a stretch, so those objects keep them.
    pub fn stretches(&self, successors: &[u32]) -> Vec<(u32, SimTime)> {
        let mut found = Vec::new();
        for line in &self.lines {
            found.extend(condition_stretches(&line.when));
            if let Action::Best { scope: RuleScope::Last(length), among, .. } = &line.then {
                let exits: Vec<usize> = if among.is_empty() { (0..successors.len()).collect() } else { among.clone() };
                for exit in exits {
                    if let Some(&object) = successors.get(exit) {
                        found.push((object, *length));
                    }
                }
            }
        }
        found.sort();
        found.dedup();
        found
    }
}

/// The objects and stretches a line's conditions read over a stretch.
fn condition_stretches(when: &[Vec<Condition>]) -> Vec<(u32, SimTime)> {
    let mut found = Vec::new();
    for condition in when.iter().flatten() {
        let figure = |operand: &Operand| if let Operand::Figure(reading) = operand { Some(*reading) } else { None };
        let readings = match condition {
            Condition::Compare { left, right, .. } => [Some(*left), figure(right)],
            Condition::Values { left, right, .. } => [figure(left), figure(right)],
            _ => [None, None],
        };
        for reading in readings.into_iter().flatten() {
            if let RuleScope::Last(length) = reading.scope {
                found.push((reading.object, length));
            }
        }
    }
    found
}

/// An object's rules as it runs them, with its own strategy for `default` and for when no line
/// holds.
#[derive(Debug, Clone)]
pub struct Ruled {
    pub rules: Arc<Rules>,
    pub builtin: crate::materialflow_objects::flows::Distributing,
    /// Each exit's place in each line's `among` for round robin and weighted, kept so a decision
    /// allocates nothing: a mask of the exits it may take, by line.
    pub(crate) masks: Vec<Vec<bool>>,
    /// The exits a decision offers the MU to, in order, reused from one decision to the next.
    pub(crate) order: Vec<usize>,
    /// Each exit's value while a decision sorts them, reused likewise.
    values: Vec<(usize, Option<f64>)>,
    /// The stretches its lines read, each the statistics of its object at its last boundaries,
    /// which the run keeps (`roll`). Kept here, not by the objects read, so no other object or
    /// model pays for them.
    pub(crate) stretches: Vec<Stretch>,
}

/// How many buckets a stretch is kept in: its value is read over the stretch's length and up to
/// one bucket more.
pub const STRETCH_BUCKETS: u64 = 60;

/// One object's statistics at the last boundaries of a stretch, a bucket's width apart from time
/// 0, oldest first.
#[derive(Debug, Clone)]
pub(crate) struct Stretch {
    object: u32,
    length: SimTime,
    width: SimTime,
    /// Up to `STRETCH_BUCKETS + 1` boundaries with the statistics then.
    kept: std::collections::VecDeque<(SimTime, ObjectStatistics)>,
}

impl Stretch {
    fn new(object: u32, length: SimTime) -> Stretch {
        let width = SimTime::from_millis((length.as_millis() / STRETCH_BUCKETS).max(1));
        Stretch { object, length, width, kept: std::collections::VecDeque::new() }
    }

    /// Keeps the statistics of its object at each boundary after the last kept, up to `now`,
    /// giving the next. Exact while the object's state hasn't changed since the boundary, as it
    /// hasn't before the event that reaches it.
    fn roll(&mut self, keeper: &crate::statistics::StatisticsKeeper, now: SimTime) -> SimTime {
        let width = self.width.as_millis();
        let first = self.kept.back().map_or(0, |(at, _)| at.as_millis() / width + 1);
        let end = now.as_millis() / width;
        for bucket in first.max(end.saturating_sub(STRETCH_BUCKETS))..=end {
            let at = SimTime::from_millis(bucket * width);
            if at >= keeper.since() && first <= end {
                self.kept.push_back((at, keeper.read(at)));
                while self.kept.len() as u64 > STRETCH_BUCKETS + 1 {
                    self.kept.pop_front();
                }
            }
        }
        SimTime::from_millis((end + 1) * width)
    }

    /// The statistics at the start of the stretch before `now`: at the last boundary at or before
    /// it, or since statistics began when that is later.
    fn at_start(&self, keeper: &crate::statistics::StatisticsKeeper, now: SimTime) -> ObjectStatistics {
        let width = self.width.as_millis();
        let start = SimTime::from_millis(now.saturating_sub(self.length).as_millis() / width * width);
        if start >= keeper.since() {
            return keeper.read(start);
        }
        let zero = || ObjectStatistics { drain: keeper.read(now).drain.map(|_| Default::default()), ..ObjectStatistics::default() };
        match self.kept.iter().rev().find(|(at, _)| *at <= start) {
            Some((_, statistics)) => *statistics,
            None => zero(),
        }
    }
}

impl Ruled {
    pub fn new(rules: Arc<Rules>, builtin: crate::materialflow_objects::flows::Distributing, successors: &[u32]) -> Ruled {
        let exits = successors.len();
        let masks = rules
            .lines
            .iter()
            .map(|line| match &line.then {
                Action::RoundRobin { among } | Action::Weighted { among } => (0..exits).map(|exit| among.is_empty() || among.contains(&exit)).collect(),
                _ => Vec::new(),
            })
            .collect();
        let stretches = rules.stretches(successors).into_iter().map(|(object, length)| Stretch::new(object, length)).collect();
        Ruled { rules, builtin, masks, order: Vec::new(), values: Vec::new(), stretches }
    }

    /// Keeps every stretch's buckets up to `now`, before the event at `now` changes anything,
    /// giving when the next boundary is.
    pub(crate) fn roll(&mut self, objects: &[ModelObject], now: SimTime) -> SimTime {
        roll_all(&mut self.stretches, objects, now)
    }

    /// Forgets what the stretches kept, at Reset or when statistics start afresh.
    pub(crate) fn clear_stretches(&mut self) {
        for stretch in &mut self.stretches {
            stretch.kept.clear();
        }
    }
}

/// Every Station's time rules in a run, by object, which whoever hands a Station an MU reads to
/// work out its time before it enters (`enter_deciding_time`), since a Station can't reach the
/// other objects as it takes an MU. The run's event context holds it, so no object grows: every
/// object in a run takes the size of the largest.
#[derive(Debug, Clone)]
pub(crate) struct TimeTable {
    /// By object id, sorted.
    stations: Vec<(u32, Timed)>,
}

impl TimeTable {
    pub(crate) fn new(times: &[(u32, Arc<TimeRules>)]) -> TimeTable {
        let mut stations: Vec<(u32, Timed)> = times.iter().map(|(id, rules)| (*id, Timed::new(Arc::clone(rules)))).collect();
        stations.sort_by_key(|(id, _)| *id);
        TimeTable { stations }
    }

    /// The same rules, their stretches having kept nothing.
    pub(crate) fn fresh(&self) -> TimeTable {
        let mut fresh = self.clone();
        fresh.clear_stretches();
        fresh
    }

    /// The time rules of the Station `id`, if it has any.
    pub(crate) fn of(&self, id: u32) -> Option<&Timed> {
        self.stations.binary_search_by_key(&id, |(station, _)| *station).ok().map(|at| &self.stations[at].1)
    }

    /// Whether any line reads over a stretch, whose buckets the run keeps.
    pub(crate) fn has_stretches(&self) -> bool {
        self.stations.iter().any(|(_, timed)| !timed.stretches.is_empty())
    }

    /// Keeps every stretch's buckets up to `now`, giving when the next boundary is.
    pub(crate) fn roll(&mut self, objects: &[ModelObject], now: SimTime) -> SimTime {
        self.stations.iter_mut().map(|(_, timed)| timed.roll(objects, now)).min().unwrap_or(SimTime::MAX)
    }

    pub(crate) fn clear_stretches(&mut self) {
        self.stations.iter_mut().for_each(|(_, timed)| timed.clear_stretches());
    }
}

/// Keeps every stretch's buckets up to `now`, giving when the next boundary is.
fn roll_all(stretches: &mut [Stretch], objects: &[ModelObject], now: SimTime) -> SimTime {
    let mut next = SimTime::MAX;
    for stretch in stretches {
        next = next.min(stretch.roll(objects[stretch.object as usize].statistics_keeper(), now));
    }
    next
}

impl Ruled {
    /// The mask of the line at `at` as a bit per exit, for a cross conveyor's at most 8.
    pub(crate) fn bits(&self, at: usize) -> u8 {
        self.masks[at].iter().take(8).enumerate().fold(0, |bits, (exit, &allowed)| if allowed { bits | 1 << exit } else { bits })
    }
}

/// What the rules decided for one MU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decided {
    /// Offer it to the exits in `Ruled::order`, in that order.
    Listed,
    /// Round robin among the exits the line's mask allows, by the line's place.
    RoundRobin(usize),
    /// The object's own ranking among the exits the line's mask allows.
    Weighted(usize),
    /// The object's own strategy.
    Default,
}

impl Ruled {
    /// Decides where the MU goes: reads the lines in order, the first that holds deciding, at
    /// `now`, reading the objects in `others` and the deciding object's successors.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decide(&mut self, mu: &MoveableUnit, facts: MuFacts<'_>, destination: DestinationId, crosswise: bool, successors: &[u32], others: &OtherObjects<'_>, now: SimTime) -> Result<Decided, Missing> {
        self.decide_noting(mu, facts, destination, crosswise, successors, others, now, &mut ()).map(|(_, decided)| decided)
    }

    /// Decides as `decide` does, and records the decision for the MU `object` passes on, with what
    /// it read and its answer (the decision record, ADR 0030).
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decide_recorded(&mut self, mu: &MoveableUnit, destination: DestinationId, crosswise: bool, successors: &[u32], others: &OtherObjects<'_>, context: &mut crate::event::EventContext, object: u32) -> Result<Decided, Missing> {
        let mut noting = crate::decisions::Noting::default();
        let (line, decided) = self.decide_noting(mu, context.mu_facts(), destination, crosswise, successors, others, context.time, &mut noting)?;
        let allowed = |mask: &[bool]| successors.iter().enumerate().filter(|&(exit, _)| mask.get(exit).copied().unwrap_or(false)).map(|(_, &successor)| successor).collect();
        let answer = match decided {
            Decided::Listed => crate::decisions::Answer::Offered(self.order.iter().filter_map(|&exit| successors.get(exit).copied()).collect()),
            Decided::RoundRobin(at) => crate::decisions::Answer::RoundRobin(allowed(&self.masks[at])),
            Decided::Weighted(at) => crate::decisions::Answer::Weighted(allowed(&self.masks[at])),
            Decided::Default => crate::decisions::Answer::OwnStrategy,
        };
        let decision = crate::decisions::RecordedDecision { object, mu: mu.id, kind: mu.kind(), step: destination, by: crate::decisions::DecidedBy::Rules, line, read: noting.read, answer };
        context.record_decision(decision);
        Ok(decided)
    }

    /// Decides, noting what it reads in `note`, and gives the line that held, if one did.
    #[allow(clippy::too_many_arguments)]
    fn decide_noting(&mut self, mu: &MoveableUnit, facts: MuFacts<'_>, destination: DestinationId, crosswise: bool, successors: &[u32], others: &OtherObjects<'_>, now: SimTime, note: &mut impl Note) -> Result<(Option<usize>, Decided), Missing> {
        let mut held = None;
        for (at, line) in self.rules.lines.iter().enumerate() {
            note.line(at);
            if line_holds(&line.when, mu, facts, destination, crosswise, others, now, &self.stretches, note)? {
                held = Some(at);
                break;
            }
        }
        let Some(at) = held else {
            return Ok((None, Decided::Default));
        };
        Ok((Some(at), self.act(at, successors, others, now, note)))
    }

    /// What the line at `at`, which held, does with the MU.
    fn act(&mut self, at: usize, successors: &[u32], others: &OtherObjects<'_>, now: SimTime, note: &mut impl Note) -> Decided {
        match &self.rules.lines[at].then {
            Action::To(exit) => {
                self.order.clear();
                self.order.push(*exit);
                Decided::Listed
            }
            Action::Best { figure, scope, largest, among, wait } => {
                self.order.clear();
                if among.is_empty() {
                    self.order.extend(0..successors.len());
                } else {
                    self.order.extend(among.iter().copied().filter(|&exit| exit < successors.len()));
                }
                // Each exit's value, read once; those with none go last, ties keep exit order.
                let value = |exit: usize| read(others, successors[exit], *figure, *scope, now, &self.stretches);
                self.values.clear();
                self.values.extend(self.order.iter().map(|&exit| (exit, value(exit))));
                for &(exit, value) in &self.values {
                    note.note(|| crate::decisions::Readout::Figure { object: successors[exit], figure: *figure, scope: *scope, value });
                }
                self.values.sort_by(|(a, x), (b, y)| match (x, y) {
                    (Some(x), Some(y)) => {
                        let by = if *largest { y.total_cmp(x) } else { x.total_cmp(y) };
                        by.then(a.cmp(b))
                    }
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => a.cmp(b),
                });
                self.order.clear();
                self.order.extend(self.values.iter().map(|(exit, _)| *exit).take(if *wait { 1 } else { usize::MAX }));
                Decided::Listed
            }
            Action::RoundRobin { .. } => Decided::RoundRobin(at),
            Action::Weighted { .. } => Decided::Weighted(at),
            Action::Default => Decided::Default,
        }
    }
}

const DAY: u64 = 86_400_000;

/// The objects a rule reads, by id: their statistics as they stand and their kind. Never the
/// object deciding, which a model file's rules can't name.
pub(crate) trait Reads {
    fn object(&self, id: u32) -> (&StatisticsKeeper, ObjectKind);
}

impl Reads for OtherObjects<'_> {
    fn object(&self, id: u32) -> (&StatisticsKeeper, ObjectKind) {
        let object = self.get(id);
        (object.statistics_keeper(), object.kind())
    }
}

/// The object an MU is leaving, as a rule reads it: it isn't among the others while it passes
/// the MU on.
#[derive(Clone, Copy)]
pub(crate) struct Peer<'a> {
    pub id: u32,
    pub keeper: &'a StatisticsKeeper,
    pub kind: ObjectKind,
}

/// Every object but the one an MU enters, as the taker's time rules read them while the giver,
/// which the others leave out, hands the MU over.
pub(crate) struct Peers<'a> {
    pub others: &'a OtherObjects<'a>,
    pub giver: Peer<'a>,
}

impl Reads for Peers<'_> {
    fn object(&self, id: u32) -> (&StatisticsKeeper, ObjectKind) {
        if id == self.giver.id { (self.giver.keeper, self.giver.kind) } else { self.others.object(id) }
    }
}

/// Whether a line's conditions hold for the MU at `now`: one group of them all holding, or none
/// at all, as for `otherwise`. Notes what each condition it reads finds, in the order read. A cell
/// without a value decides nothing: the run ends.
#[allow(clippy::too_many_arguments)]
fn line_holds(when: &[Vec<Condition>], mu: &MoveableUnit, facts: MuFacts<'_>, destination: DestinationId, crosswise: bool, reads: &impl Reads, now: SimTime, stretches: &[Stretch], note: &mut impl Note) -> Result<bool, Missing> {
    'groups: for group in when {
        for condition in group {
            if !holds(condition, mu, facts, destination, crosswise, reads, now, stretches, note)? {
                continue 'groups;
            }
        }
        return Ok(true);
    }
    Ok(when.is_empty())
}

/// Whether one condition holds for the MU, whose next destination is `destination` and which lies
/// crosswise or not, at `now`.
#[allow(clippy::too_many_arguments)]
fn holds(condition: &Condition, mu: &MoveableUnit, facts: MuFacts<'_>, destination: DestinationId, crosswise: bool, reads: &impl Reads, now: SimTime, stretches: &[Stretch], note: &mut impl Note) -> Result<bool, Missing> {
    use crate::decisions::Readout;
    let mut value = |operand: &Operand| Ok(match *operand {
        Operand::Number(value) => Some(value),
        Operand::Figure(reading) => {
            let value = read(reads, reading.object, reading.figure, reading.scope, now, stretches);
            note.note(|| Readout::Figure { object: reading.object, figure: reading.figure, scope: reading.scope, value });
            value
        }
        Operand::Object { object, attribute } => {
            let value = facts.objects.and_then(|values| values.get(object, attribute));
            note.note(|| Readout::ObjectAttribute { object, attribute, value });
            value
        }
        Operand::Mu(attribute) => {
            let value = facts.values.and_then(|values| values.get(mu.id, attribute));
            note.note(|| Readout::Attribute { attribute, value });
            value
        }
        Operand::Cell(lookup) => Some(cell(lookup, mu, facts, note)?),
    });
    Ok(match condition {
        Condition::Class { kinds, equal } => {
            note.note(|| Readout::Class(mu.kind()));
            kinds.contains(&mu.kind()) == *equal
        }
        Condition::Destination { destination: wanted, equal } => {
            note.note(|| Readout::Destination(destination));
            (destination == *wanted) == *equal
        }
        // `NO_DESTINATION`, an MU without a step, is in no list.
        Condition::Step { destinations, equal } => {
            note.note(|| Readout::Step(destination));
            destinations.contains(&destination) == *equal
        }
        Condition::Orientation { crosswise: wanted } => {
            note.note(|| Readout::Orientation(crosswise));
            crosswise == *wanted
        }
        Condition::TimeOfDay { compare, time } => {
            let of_day = now.as_millis() % DAY;
            note.note(|| Readout::TimeOfDay(SimTime::from_millis(of_day)));
            compare.holds(of_day as f64, time.as_millis() as f64)
        }
        Condition::Compare { left, compare, right } => {
            let (left, right) = (value(&Operand::Figure(*left))?, value(right)?);
            matches!((left, right), (Some(left), Some(right)) if compare.holds(left, right))
        }
        Condition::Values { left, compare, right } => {
            let (left, right) = (value(left)?, value(right)?);
            matches!((left, right), (Some(left), Some(right)) if compare.holds(left, right))
        }
        Condition::State { object, state, equal } => {
            let now_in = StateName::of(reads.object(*object).0.state());
            note.note(|| Readout::State { object: *object, state: now_in });
            (now_in == *state) == *equal
        }
        Condition::Attribute { attribute, compare, value } => {
            let has = facts.values.and_then(|values| values.get(mu.id, *attribute));
            note.note(|| Readout::Attribute { attribute: *attribute, value: has });
            has.is_some_and(|has| compare.holds(has, *value))
        }
        Condition::Load { kinds, compare, value } => {
            let count = facts.load_count(mu.id, kinds);
            note.note(|| Readout::Load { kinds: kinds.clone(), count });
            compare.holds(f64::from(count), *value)
        }
    })
}

/// The value of a table's cell a line reads for the MU, noting where it stands.
#[inline]
fn cell(lookup: crate::tables::LookupId, mu: &MoveableUnit, facts: MuFacts<'_>, note: &mut impl Note) -> Result<f64, Missing> {
    let tables = facts.tables.ok_or(Missing(lookup))?;
    let value = tables.read(lookup, mu, facts)?;
    note.note(|| {
        let found = tables.read_noting(lookup, mu, facts).expect("it was just read");
        crate::decisions::Readout::Cell { table: found.table, column: found.column, row: found.row, value: found.value }
    });
    Ok(value)
}

/// A figure of the object `id` at `now`, over `scope`, or `None` where it has no value.
fn read(reads: &impl Reads, id: u32, figure: Figure, scope: RuleScope, now: SimTime, stretches: &[Stretch]) -> Option<f64> {
    let (keeper, kind) = reads.object(id);
    match (figure, scope) {
        (Figure::Mus, _) => Some(keeper.contents() as f64),
        (_, RuleScope::Now) => None,
        (_, RuleScope::SinceStart) => of_statistics(figure, kind, None, &keeper.read(now), now),
        (_, RuleScope::Last(length)) => {
            let start = stretches.iter().find(|stretch| stretch.object == id && stretch.length == length).map(|stretch| stretch.at_start(keeper, now));
            of_statistics(figure, kind, start.as_ref(), &keeper.read(now), now)
        }
    }
}

// ---------- A Station's process time by MU ----------

/// One line of a Station's process time by MU (ADR 0030): `when` the conditions hold, as a
/// distribution rule's do, `then` this time, or with `None` (`default`) the Station's own. A
/// process time that is a table's cell is one line without conditions.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeLine {
    /// Conditions joined by `or` between groups and `and` within one. Empty for `otherwise`.
    pub when: Vec<Vec<Condition>>,
    pub then: Option<LineTime>,
}

/// The time a line gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTime {
    Time(SimTime),
    /// A table's cell (ADR 0044), of a column of type `Time`. One without a value ends the run.
    Cell(crate::tables::LookupId),
}

impl From<SimTime> for LineTime {
    fn from(time: SimTime) -> LineTime {
        LineTime::Time(time)
    }
}

/// A Station's process time as lines, read in order as an MU enters, the first that holds
/// deciding; with none holding, the Station's own time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TimeRules {
    pub lines: Vec<TimeLine>,
}

impl TimeRules {
    /// Every object and stretch the lines read over a stretch.
    pub fn stretches(&self) -> Vec<(u32, SimTime)> {
        let mut found: Vec<(u32, SimTime)> = self.lines.iter().flat_map(|line| condition_stretches(&line.when)).collect();
        found.sort();
        found.dedup();
        found
    }
}

/// A Station's time rules as a run runs them, with the stretches its lines read.
#[derive(Debug, Clone)]
pub struct Timed {
    pub rules: Arc<TimeRules>,
    pub(crate) stretches: Vec<Stretch>,
}

impl Timed {
    pub fn new(rules: Arc<TimeRules>) -> Timed {
        let stretches = rules.stretches().into_iter().map(|(object, length)| Stretch::new(object, length)).collect();
        Timed { rules, stretches }
    }

    /// The time the first line that holds gives the MU, whose current step is `step`, at `now`:
    /// `None` for the Station's own, by `default` or with no line holding.
    #[inline]
    pub(crate) fn decide(&self, mu: &MoveableUnit, facts: MuFacts<'_>, step: DestinationId, crosswise: bool, reads: &impl Reads, now: SimTime) -> Result<Option<SimTime>, Missing> {
        self.decide_noting(mu, facts, step, crosswise, reads, now, &mut ()).map(|(_, time)| time)
    }

    /// Decides as `decide` does, noting what it reads in `note`, and gives the line that held, if
    /// one did.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decide_noting(&self, mu: &MoveableUnit, facts: MuFacts<'_>, step: DestinationId, crosswise: bool, reads: &impl Reads, now: SimTime, note: &mut impl Note) -> Result<(Option<usize>, Option<SimTime>), Missing> {
        for (at, line) in self.rules.lines.iter().enumerate() {
            note.line(at);
            if line_holds(&line.when, mu, facts, step, crosswise, reads, now, &self.stretches, note)? {
                let time = match line.then {
                    Some(LineTime::Time(time)) => Some(time),
                    Some(LineTime::Cell(lookup)) => Some(SimTime::from_millis(cell(lookup, mu, facts, note)? as u64)),
                    None => None,
                };
                return Ok((Some(at), time));
            }
        }
        Ok((None, None))
    }

    /// Keeps every stretch's buckets up to `now`, giving when the next boundary is.
    pub(crate) fn roll(&mut self, objects: &[ModelObject], now: SimTime) -> SimTime {
        roll_all(&mut self.stretches, objects, now)
    }

    /// Forgets what the stretches kept, at Reset or when statistics start afresh.
    pub(crate) fn clear_stretches(&mut self) {
        for stretch in &mut self.stretches {
            stretch.kept.clear();
        }
    }
}

/// The figures a rule can read, from statistics alone: since they began, or over a stretch from
/// `earlier` to `later`.
pub fn readable(figure: Figure) -> bool {
    matches!(
        figure,
        Figure::MusIn
            | Figure::MusOut
            | Figure::WorkingShare
            | Figure::BlockedShare
            | Figure::IdleShare
            | Figure::ReceivingShare
            | Figure::LoadingShare
            | Figure::UnloadingShare
            | Figure::FailedShare
            | Figure::PausedShare
            | Figure::WorkingFullShare
            | Figure::WorkingNotFullShare
            | Figure::WorkingPartlyBlockedShare
            | Figure::Failures
            | Figure::Availability
            | Figure::ThroughputPerHour
            | Figure::MeanLeadTime
            | Figure::MeanMus
            | Figure::Mus
            | Figure::State
    )
}

fn of_statistics(figure: Figure, kind: ObjectKind, earlier: Option<&ObjectStatistics>, later: &ObjectStatistics, now: SimTime) -> Option<f64> {
    if !figure.applies_to(kind) {
        return None;
    }
    let zero = ObjectStatistics { drain: later.drain.map(|_| Default::default()), ..ObjectStatistics::default() };
    let a = earlier.unwrap_or(&zero);
    let b = later;
    let measured = b.measured_time().saturating_sub(a.measured_time()).as_millis() as f64;
    let difference = |from: SimTime, to: SimTime| to.saturating_sub(from);
    let share = |from: SimTime, to: SimTime| (measured > 0.0).then(|| difference(from, to).as_millis() as f64 / measured);
    let count = |from: u64, to: u64| Some(to.saturating_sub(from) as f64);
    let _ = now;
    match figure {
        Figure::MusIn => count(a.mus_in, b.mus_in),
        Figure::MusOut => count(a.mus_out, b.mus_out),
        Figure::WorkingShare => share(a.time_busy, b.time_busy),
        Figure::BlockedShare => share(a.time_blocked, b.time_blocked),
        Figure::IdleShare => share(a.time_idle, b.time_idle),
        Figure::ReceivingShare => share(a.time_receiving, b.time_receiving),
        Figure::LoadingShare => share(a.time_loading, b.time_loading),
        Figure::UnloadingShare => share(a.time_unloading, b.time_unloading),
        Figure::FailedShare => share(a.time_failed, b.time_failed),
        Figure::PausedShare => share(a.time_paused, b.time_paused),
        Figure::WorkingFullShare => share(a.time_busy_full(), b.time_busy_full()),
        Figure::WorkingNotFullShare => share(a.time_busy_not_full, b.time_busy_not_full),
        Figure::WorkingPartlyBlockedShare => share(a.time_busy_partly_blocked, b.time_busy_partly_blocked),
        Figure::Failures => count(a.failures, b.failures),
        Figure::Availability => (measured > 0.0).then(|| 1.0 - difference(a.time_failed, b.time_failed).as_millis() as f64 / measured),
        Figure::ThroughputPerHour => (measured > 0.0).then(|| b.mus_in.saturating_sub(a.mus_in) as f64 * 3_600_000.0 / measured),
        Figure::MeanLeadTime => {
            let mus = b.mus_in.saturating_sub(a.mus_in);
            let total = difference(a.drain?.lead_time_total, b.drain?.lead_time_total);
            (mus > 0).then(|| total.as_secs_f64() / mus as f64)
        }
        Figure::MeanMus => {
            let mu_time = |s: &ObjectStatistics| s.mu_time_busy + s.mu_time_blocked + s.mu_time_waiting + s.mu_time_interrupted;
            (measured > 0.0).then(|| difference(mu_time(a), mu_time(b)).as_millis() as f64 / measured)
        }
        _ => None,
    }
}

/// Whether a figure's values compare with another's: the same unit.
pub fn same_unit(a: Figure, b: Figure) -> bool {
    a.unit() == b.unit() && a.unit() != Unit::State
}
