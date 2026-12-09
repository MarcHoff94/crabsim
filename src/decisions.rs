//! The decision record (ADR 0030, spec issue 162's PR 6): for each decision by a rule or by user
//! code, the MU, what the decision read with the values it found, and its answer. A run keeps them
//! as occurrences of their own (`OccurrenceKind::Decided`) only when asked for them by name:
//! recording everything else, as `Recording::ALL` does, leaves them out, so a run records none
//! unless asked. Every decision is made on a path only objects with rules or code take, so a model
//! without them pays nothing, and one with them pays one check per decision while nobody asks.
//!
//! A decision is recorded as a small `Decided` occurrence naming the MU and the object, which keeps
//! its place among the other occurrences, and the `RecordedDecision` itself in a list beside them
//! (`SimulationRun::take_decisions`), in the same order: an occurrence owning anything on the heap
//! made every recording run slower, those recording no decision included.
//!
//! What a decision is:
//! - A distribution's rules, each time an object reads them to pass an MU on (again on every
//!   retry while the MU waits), a conveyor's as its front MU reaches its end, a cross conveyor's as
//!   it lets the MU in.
//! - A Station's process-time lines, as the MU enters it.
//! - User code's distribution hook, each time it answers.
//!
//! Where the MU went is not part of the record: it is the next `MuMoved` of the MU out of the
//! deciding object, which a reader pairs with the last decision there before it.

use crate::figures::Figure;
use crate::flows::{DestinationId, MuKindId};
use crate::rules::{RuleScope, StateName};
use crate::time::SimTime;

/// A decision, when it was made, and where its MU went from the deciding object.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub time: SimTime,
    pub decision: RecordedDecision,
    /// The object the MU moved into from the deciding object after this decision and before
    /// another there: `None` until it moves, for a process time, and for a decision a later one
    /// replaced while the MU waited.
    pub went_to: Option<u32>,
}

/// Every decision among these occurrences, in order, each with where its MU went (`moved`): its
/// `Decided` occurrences paired, in order, with `decisions`, the run's decisions taken with them.
pub fn made(occurrences: &[crate::report::Occurrence], decisions: &[RecordedDecision]) -> Vec<Made> {
    let mut made = Vec::new();
    let mut decisions = decisions.iter();
    for occurrence in occurrences {
        match occurrence.kind {
            crate::report::OccurrenceKind::Decided { .. } => {
                if let Some(decision) = decisions.next() {
                    made.push(Made { time: occurrence.time, decision: decision.clone(), went_to: None });
                }
            }
            crate::report::OccurrenceKind::MuMoved { mu_id, from, to } => moved(&mut made, mu_id, from, to),
            _ => {}
        }
    }
    made
}

/// Gives a move of the MU from `from` into `to` to the decision it followed: the latest of `made`
/// for the MU at `from` by a distribution, if it has no move yet. `made` is in time order.
pub fn moved(made: &mut [Made], mu: u32, from: u32, to: u32) {
    let latest = made.iter_mut().rev().find(|made| made.decision.mu == mu && made.decision.object == from && made.decision.by != DecidedBy::ProcessTime);
    if let Some(made) = latest.filter(|made| made.went_to.is_none()) {
        made.went_to = Some(to);
    }
}

/// What decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecidedBy {
    /// The object's distribution rules.
    Rules,
    /// A Station's process-time lines.
    ProcessTime,
    /// User code's distribution hook.
    Code,
}

/// One decision, as the record keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedDecision {
    /// The object deciding: the one passing the MU on, or the Station whose process time it is.
    pub object: u32,
    pub mu: u32,
    /// The MU's class, by its kind.
    pub kind: MuKindId,
    /// The MU's next destination as it was decided, which is its current step:
    /// `NO_DESTINATION` without one.
    pub step: DestinationId,
    pub by: DecidedBy,
    /// The line that held, by its place from 0: `None` when none did, so the object's own strategy
    /// or the Station's own time decided, and for code.
    pub line: Option<usize>,
    /// What it read, in the order it read it, with what it found.
    pub read: Vec<Read>,
    pub answer: Answer,
}

/// One thing a decision read.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    /// The line whose condition or action read it, by its place from 0. `None` for code.
    pub line: Option<usize>,
    pub what: Readout,
}

/// What was read, and what it was.
#[derive(Debug, Clone, PartialEq)]
pub enum Readout {
    /// The MU's class, by its kind.
    Class(MuKindId),
    /// The MU's next destination, `NO_DESTINATION` without one.
    Destination(DestinationId),
    /// The MU's current step, `NO_DESTINATION` without one.
    Step(DestinationId),
    /// How the MU lay, crosswise or not (ADR 0034).
    Orientation(bool),
    /// The time of day from the run's start.
    TimeOfDay(SimTime),
    /// An object's state now, as the statistics keep it.
    State { object: u32, state: StateName },
    /// A figure of an object over a scope, and its value in the figure's own unit, `None` where it
    /// has none, such as a share over no time.
    Figure { object: u32, figure: Figure, scope: RuleScope, value: Option<f64> },
    /// A Station's process time now, read by code.
    ProcessTime { object: u32, time: Option<SimTime> },
}

/// What a decision answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Offered to these successors in this order, the first that takes it now getting it; a
    /// single one it waits for alone.
    Offered(Vec<u32>),
    /// Round robin among these successors.
    RoundRobin(Vec<u32>),
    /// The object's own weighted ranking among these successors.
    Weighted(Vec<u32>),
    /// The object's own strategy: a rule's `default`, no line holding, or code's default.
    OwnStrategy,
    /// A process time from a line.
    Time(SimTime),
    /// The Station's own process time: a line's `default`, or no line holding.
    OwnTime(SimTime),
    /// The MU's work plan step has its own time at this Station, which wins over the lines.
    PlanStep(SimTime),
    /// Code chose this successor, which the MU waits for alone.
    Successor(u32),
    /// Code holds the MU until it moves it.
    Hold,
}

/// Where a decision notes what it reads: nowhere while nobody records decisions, so deciding
/// costs nothing more, and into a list while somebody does.
pub(crate) trait Note {
    /// The line now being read, by its place.
    fn line(&mut self, line: usize);
    fn note(&mut self, what: impl FnOnce() -> Readout);
}

impl Note for () {
    #[inline(always)]
    fn line(&mut self, _line: usize) {}
    #[inline(always)]
    fn note(&mut self, _what: impl FnOnce() -> Readout) {}
}

/// What a decision being recorded read so far.
#[derive(Default)]
pub(crate) struct Noting {
    line: Option<usize>,
    pub read: Vec<Read>,
}

impl Note for Noting {
    fn line(&mut self, line: usize) {
        self.line = Some(line);
    }
    fn note(&mut self, what: impl FnOnce() -> Readout) {
        self.read.push(Read { line: self.line, what: what() });
    }
}
