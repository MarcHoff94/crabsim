//! Assembly and Disassembly stations (ADR 0036): Stations of capacity 1 that load parts onto the
//! main MU they hold, or take parts off the carrier they hold, on the Station's own code. What
//! makes a Station one lives in its boxed `Handling`, so no other Station grows, and everything
//! here is off the per-event path of a model without them.
//!
//! An Assembly station takes its main MU, by entrance or class, and then parts, each by one of
//! its part entries, only once the main MU is in and needs them. Parts wait in their
//! predecessors' lines meanwhile (ADR 0018), since the station is always asked which MU it is
//! offered (`SingleStation::selects`). With `Start::AllParts` it waits for parts
//! (`ProcessState::WaitingForParts`) and works once all are in; with `Start::EachPart` the main
//! MU's own work comes first, then each part's work starts as it is loaded, the next part coming
//! in meanwhile, and it is done once the last part's work is. Each part takes the station's load
//! time, if it has one, before it is on the main MU.
//!
//! A Disassembly station works on its carrier, then picks what its unload entries name from the
//! load at any depth, sends each to its exit as soon as that exit takes it, the station Blocked
//! meanwhile, each taking the unload time if it has one, and sends the carrier on last, by its
//! own strategy among the exits no entry names.

use std::sync::Arc;

use super::{Finish, SingleStation};
use crate::error::{MaterialflowError, RunError, RunTimeError};
use crate::event::{EventContext, EventTemplate, ExitTicket};
use crate::attributes::AttributeId;
use crate::flows::{MaterialFlow, MoveableUnit, MuKindId, Offer, ProcessState};
use crate::materialflow_objects::OtherObjects;
use crate::report::{JoiningState, OccurrenceKind};
use crate::time::SimTime;

/// Which MUs an Assembly station takes as its main MU or as a part (ADR 0036).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Select {
    /// Those that come in from this predecessor, by its object id: an entrance.
    From(u32),
    /// Those of these MU kinds: an MU class and those derived from it.
    Kinds(Vec<MuKindId>),
}

impl Select {
    fn takes(&self, from: u32, kind: MuKindId) -> bool {
        match self {
            Select::From(predecessor) => *predecessor == from,
            Select::Kinds(kinds) => kinds.contains(&kind),
        }
    }
}

/// One entry of an Assembly station's part list: which MUs it takes, how many onto each main MU,
/// and its parts' own process time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartEntry {
    pub select: Select,
    pub count: PartCount,
    /// The part's value of this attribute must equal the main MU's (ADR 0036, `match`): a part
    /// that doesn't is refused and waits.
    pub matching: Option<AttributeId>,
    /// Each part's own time: its work with `Start::EachPart`, added to the station's with
    /// `PartsTime::Sum`. The station's process time when `None` with `EachPart`, nothing with
    /// `Sum`.
    pub process_time: Option<SimTime>,
}

/// How many parts an entry loads onto each main MU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartCount {
    Fixed(u32),
    /// The main MU's value of this int attribute (`mu.<attribute>`), none if it lacks it or it is
    /// below 1.
    Attribute(AttributeId),
}

impl PartCount {
    /// The count for the main MU `main`.
    fn of(self, main: u32, context: &EventContext) -> u32 {
        match self {
            PartCount::Fixed(count) => count,
            PartCount::Attribute(attribute) => context.mu_value(main, attribute).map_or(0, |value| value.max(0.0).min(f64::from(u32::MAX)) as u32),
        }
    }
}

/// When an Assembly station works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Start {
    /// Once every part is in.
    #[default]
    AllParts,
    /// The main MU's own work first, then each part's work as it is loaded.
    EachPart,
}

/// How long an Assembly station that starts once all parts are in works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PartsTime {
    /// The station's process time alone (its main MU's: its plan step's, time rules' or own).
    #[default]
    Station,
    /// That plus each part's own time.
    Sum,
}

/// What makes a Station an Assembly station (ADR 0036).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assembly {
    pub main: Select,
    pub parts: Vec<PartEntry>,
    pub start: Start,
    pub time: PartsTime,
}

/// How many MUs a Disassembly station's unload entry takes off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnloadCount {
    /// Up to this many, the first in the load's order: 1 is `UpTo(1)`.
    UpTo(u32),
    All,
}

/// One entry of a Disassembly station's unload list: the MUs of these kinds, at any depth of the
/// load, up to a count, to the exit at `exit`, counted from 0.
#[derive(Debug, Clone, PartialEq)]
pub struct UnloadEntry {
    pub select: UnloadSelect,
    pub count: UnloadCount,
    pub exit: u16,
}

/// Which MUs a Disassembly station's unload entry takes off, at any depth of the load.
#[derive(Debug, Clone, PartialEq)]
pub enum UnloadSelect {
    /// Those of these MU kinds: an MU class and those derived from it.
    Kinds(Vec<MuKindId>),
    /// Those whose value of the attribute equals this (`where: {attribute, equals}`).
    Where { attribute: AttributeId, equals: f64 },
}

impl UnloadSelect {
    fn takes(&self, mu: u32, kind: MuKindId, context: &EventContext) -> bool {
        match self {
            UnloadSelect::Kinds(kinds) => kinds.contains(&kind),
            UnloadSelect::Where { attribute, equals } => context.mu_value(mu, *attribute) == Some(*equals),
        }
    }
}

/// What makes a Station a Disassembly station (ADR 0036).
#[derive(Debug, Clone, PartialEq)]
pub struct Disassembly {
    pub unload: Vec<UnloadEntry>,
}

/// A part being loaded, for the station's load time.
#[derive(Debug, Clone)]
struct Loading {
    mu: MoveableUnit,
    entry: usize,
    until: Finish,
}

/// An Assembly station's parts for the main MU it holds.
#[derive(Debug, Clone)]
pub(crate) struct Assembling {
    config: Arc<Assembly>,
    /// The parts each entry still needs, in the entries' order.
    needed: Vec<u32>,
    /// The main MU's value of each entry's `matching` attribute, in the entries' order.
    matches: Vec<Option<f64>>,
    /// The main MU is in and loaded, so parts are what it waits for.
    main_in: bool,
    /// With `EachPart`, the main MU's own work is done.
    parts_phase: bool,
    /// The main MU's work, decided as it came in.
    main_work: SimTime,
    /// The parts' own times so far, for `PartsTime::Sum`.
    parts_time: SimTime,
    /// The predecessor of the MU arriving now.
    from: u32,
    loading: Option<Loading>,
    /// Waiting for parts, since its idle time was this much.
    waiting_since_idle: Option<SimTime>,
    time_waiting: SimTime,
    parts: u64,
}

impl Assembling {
    /// Whether the entry at `entry` still needs the MU `mu` of `kind` coming from `from`: it
    /// selects it, and its value of the entry's `matching` attribute equals the main MU's.
    fn wants(&self, entry: usize, from: u32, kind: MuKindId, mu: u32, facts: crate::rules::MuFacts<'_>) -> bool {
        let config = &self.config.parts[entry];
        self.needed[entry] > 0
            && config.select.takes(from, kind)
            && config.matching.is_none_or(|attribute| {
                let main = self.matches[entry];
                main.is_some() && facts.values.and_then(|values| values.get(mu, attribute)) == main
            })
    }
}

/// A Disassembly station's parts of the carrier it holds.
#[derive(Debug, Clone)]
pub(crate) struct Disassembling {
    config: Arc<Disassembly>,
    /// Its parts are picked from the carrier's load.
    picked: bool,
    /// The MUs picked that are still to leave, in order, each with its exit.
    sending: Vec<(u32, u16)>,
    /// The part being handed over for the unload time, to the successor that reserved its place.
    handing: Option<(u32, u32)>,
    parts: u64,
}

/// What makes a Station load or unload parts, and how far it is with them.
#[derive(Debug, Clone)]
pub(crate) enum Join {
    Assembly(Box<Assembling>),
    Disassembly(Box<Disassembling>),
}

impl Join {
    pub(crate) fn assembly(config: Assembly) -> Join {
        let needed = vec![0; config.parts.len()];
        Join::Assembly(Box::new(Assembling {
            matches: vec![None; config.parts.len()],
            config: Arc::new(config),
            needed,
            main_in: false,
            parts_phase: false,
            main_work: SimTime::ZERO,
            parts_time: SimTime::ZERO,
            from: 0,
            loading: None,
            waiting_since_idle: None,
            time_waiting: SimTime::ZERO,
            parts: 0,
        }))
    }

    pub(crate) fn disassembly(config: Disassembly) -> Join {
        Join::Disassembly(Box::new(Disassembling {
            config: Arc::new(config),
            picked: false,
            sending: Vec::new(),
            handing: None,
            parts: 0,
        }))
    }

    /// Back to its default state, keeping what it joins.
    pub(super) fn reset(&mut self) {
        *self = match self {
            Join::Assembly(assembling) => Join::assembly((*assembling.config).clone()),
            Join::Disassembly(disassembling) => Join::disassembly((*disassembling.config).clone()),
        };
    }

    /// Its counts start afresh, as statistics do.
    pub(super) fn clear_statistics(&mut self) {
        match self {
            Join::Assembly(assembling) => {
                assembling.parts = 0;
                assembling.time_waiting = SimTime::ZERO;
                // The statistics' idle time starts again from 0.
                if assembling.waiting_since_idle.is_some() {
                    assembling.waiting_since_idle = Some(SimTime::ZERO);
                }
            }
            Join::Disassembly(disassembling) => disassembling.parts = 0,
        }
    }

    pub(crate) fn as_assembly(&self) -> Option<&Assembly> {
        match self {
            Join::Assembly(assembling) => Some(&assembling.config),
            Join::Disassembly(_) => None,
        }
    }

    pub(crate) fn as_disassembly(&self) -> Option<&Disassembly> {
        match self {
            Join::Disassembly(disassembling) => Some(&disassembling.config),
            Join::Assembly(_) => None,
        }
    }
}

impl SingleStation {
    /// Makes it an Assembly or Disassembly station (ADR 0036).
    pub(crate) fn set_join(&mut self, join: Join) {
        self.selects = matches!(join, Join::Assembly(_));
        let (load, unload) = self.handling_times();
        let handling = self
            .handling
            .get_or_insert_with(|| Box::new(super::Handling::new(load, unload)));
        handling.join = Some(join);
    }

    /// What it joins, if it is an Assembly or Disassembly station.
    pub(crate) fn join(&self) -> Option<&Join> {
        self.handling
            .as_ref()
            .and_then(|handling| handling.join.as_ref())
    }

    /// Whether it loads or unloads parts.
    pub(super) fn joins(&self) -> bool {
        self.join().is_some()
    }

    fn assembling(&self) -> Option<&Assembling> {
        match self.join()? {
            Join::Assembly(assembling) => Some(assembling),
            Join::Disassembly(_) => None,
        }
    }

    fn assembling_mut(&mut self) -> Option<&mut Assembling> {
        match self.handling.as_deref_mut()?.join.as_mut()? {
            Join::Assembly(assembling) => Some(assembling),
            Join::Disassembly(_) => None,
        }
    }

    fn disassembling_mut(&mut self) -> Option<&mut Disassembling> {
        match self.handling.as_deref_mut()?.join.as_mut()? {
            Join::Disassembly(disassembling) => Some(disassembling),
            Join::Assembly(_) => None,
        }
    }

    /// Whether it is a Disassembly station, which sends its carrier's parts on before the carrier.
    pub(super) fn sends_parts(&self) -> bool {
        matches!(self.join(), Some(Join::Disassembly(_)))
    }

    /// The part it is loading, if it is loading one.
    pub(super) fn loading_part(&self) -> Option<&MoveableUnit> {
        self.assembling()
            .and_then(|assembling| assembling.loading.as_ref())
            .map(|loading| &loading.mu)
    }

    /// Whether an Assembly station takes the MU offered: its main MU while empty, or a part an
    /// entry still needs while waiting for parts.
    pub(super) fn takes_offer(&self, offer: &Offer, facts: crate::rules::MuFacts<'_>) -> bool {
        let Some(assembling) = self.assembling() else {
            return self.is_entrance_allowed();
        };
        if self.entrancelocked || self.is_interrupted() {
            return false;
        }
        match &self.content {
            None => {
                self.state == ProcessState::Idle
                    && assembling.config.main.takes(offer.from, offer.kind)
            }
            Some(_) => {
                self.takes_parts()
                    && (0..assembling.config.parts.len()).any(|entry| assembling.wants(entry, offer.from, offer.kind, offer.mu, facts))
            }
        }
    }

    /// Whether it takes parts now: waiting for them, or working on others with `EachPart`.
    fn takes_parts(&self) -> bool {
        let Some(assembling) = self.assembling() else {
            return false;
        };
        assembling.main_in
            && assembling.loading.is_none()
            && assembling.needed.iter().any(|&needed| needed > 0)
            && match self.state {
                ProcessState::WaitingForParts => true,
                ProcessState::Processing => assembling.parts_phase,
                _ => false,
            }
    }

    /// Whether it holds its main MU and waits for parts before working on it, or is loading one.
    pub(super) fn waits_for_parts(&self) -> bool {
        self.assembling().is_some_and(|assembling| assembling.main_in && !assembling.parts_phase && assembling.config.start == Start::AllParts && self.finish == Finish::Unknown)
    }

    /// Gives the main MU's own work, which with `AllParts` begins once the parts are on it, giving
    /// the parts' own times so far, which add to it.
    pub(super) fn give_main_work(&mut self, time: SimTime) -> SimTime {
        let Some(assembling) = self.assembling_mut() else { return SimTime::ZERO };
        assembling.main_work = time;
        assembling.parts_time
    }

    pub(super) fn arriving_from(&mut self, from: u32) {
        if let Some(assembling) = self.assembling_mut() {
            assembling.from = from;
        }
    }

    /// Its MU is in, and loaded if it has a load time: an Assembly station waits for its parts or
    /// works, a Disassembly station works. Returns the exit to queue, if any.
    pub(super) fn joined_in(
        &mut self,
        mu_id: u32,
        work: SimTime,
        context: &mut EventContext,
    ) -> Option<EventTemplate> {
        let carrier = self
            .content
            .clone()
            .expect("a Station whose MU is in holds it");
        let station = self.base.object_id;
        let assembling = match self
            .handling
            .as_deref_mut()
            .and_then(|handling| handling.join.as_mut())
        {
            Some(Join::Assembly(assembling)) => assembling,
            Some(Join::Disassembly(disassembling)) => {
                disassembling.picked = false;
                disassembling.sending.clear();
                disassembling.handing = None;
                return Some(self.start_work(mu_id, work, context));
            }
            None => return Some(self.start_work(mu_id, work, context)),
        };
        assembling.needed = assembling.config.parts.iter().map(|entry| entry.count.of(carrier.id, context)).collect();
        assembling.matches = assembling.config.parts.iter().map(|entry| entry.matching.and_then(|attribute| context.mu_value(carrier.id, attribute))).collect();
        assembling.main_in = true;
        assembling.parts_phase = false;
        assembling.main_work = work;
        assembling.parts_time = SimTime::ZERO;
        let needed: u32 = assembling.needed.iter().sum();
        let start = assembling.config.start;
        let free = context
            .loads()
            .map_or(0, |loads| loads.free_places(&carrier));
        if needed > free {
            // A run error naming the carrier and the station, reported by the event this queues.
            context.fail(RunError::LoadTooBig {
                carrier: carrier.id,
                station,
                needed,
                free,
                time: context.time,
            });
            return Some(self.exit_event(mu_id, SimTime::ZERO));
        }
        match start {
            Start::EachPart => Some(self.start_work(mu_id, work, context)),
            Start::AllParts if needed == 0 => Some(self.start_work(mu_id, work, context)),
            Start::AllParts => {
                self.wait_for_parts(context);
                None
            }
        }
    }

    /// Begins to wait for parts, and has those waiting offer theirs.
    fn wait_for_parts(&mut self, context: &mut EventContext) {
        let idle = self.statistics.read(context.time).time_idle;
        self.finish = Finish::Unknown;
        self.set_state(ProcessState::WaitingForParts, context);
        self.entrancelocked = false;
        context.record(OccurrenceKind::WaitingForParts {
            object_id: self.base.object_id,
        });
        if let Some(assembling) = self.assembling_mut() {
            assembling.waiting_since_idle = Some(idle);
        }
        if !self.is_interrupted() {
            crate::flows::retries_for_blocked(&mut self.blockedlist, self.base.object_id, context);
        }
    }

    /// Stops waiting for parts: the wait counts.
    fn stop_waiting(&mut self, now: SimTime) {
        let idle = self.statistics.read(now).time_idle;
        if let Some(assembling) = self.assembling_mut() {
            if let Some(since) = assembling.waiting_since_idle.take() {
                assembling.time_waiting += idle.saturating_sub(since);
            }
        }
    }

    /// A conveyor reserves a place for a part it is handing over (ADR 0023).
    pub(super) fn reserve_part(&mut self, mu_id: u32, context: &mut EventContext) {
        self.stop_waiting(context.time);
        self.entrancelocked = true;
        // Working on other parts, it goes on working while it receives this one.
        if self.state != ProcessState::Processing {
            self.set_state(ProcessState::Receiving, context);
        }
        context.record(OccurrenceKind::Reserved {
            object_id: self.base.object_id,
            mu_id,
        });
        self.update_statistics(context.time);
    }

    /// Takes a part in: it loads it for the load time, if it has one, then it is on the main MU.
    pub(super) fn take_part(
        &mut self,
        mu: MoveableUnit,
        context: &mut EventContext,
    ) -> Result<Option<EventTemplate>, MaterialflowError> {
        self.stop_waiting(context.time);
        let load = self.handling_times().0;
        let station = self.base.object_id;
        let Some(assembling) = self.assembling_mut() else {
            return Err(MaterialflowError::EntranceDenied);
        };
        let from = assembling.from;
        let config = Arc::clone(&assembling.config);
        let facts = context.mu_facts();
        let entry = (0..config.parts.len())
            .find(|&entry| assembling.wants(entry, from, mu.kind(), mu.id, facts))
            .or_else(|| assembling.needed.iter().position(|&needed| needed > 0))
            .unwrap_or(0);
        if let Some(needed) = assembling.needed.get_mut(entry) {
            *needed = needed.saturating_sub(1);
        }
        assembling.parts += 1;
        let exit = if load > SimTime::ZERO {
            let mu_id = mu.id;
            assembling.loading = Some(Loading {
                mu,
                entry,
                until: Finish::At(context.time + load),
            });
            self.entrancelocked = true;
            self.state = ProcessState::Loading;
            context.record(OccurrenceKind::Handling {
                mu_id,
                at: station,
                loading: true,
                duration: load,
            });
            if self.is_interrupted() {
                self.joined_freeze(context);
                None
            } else {
                Some(self.exit_event(mu_id, load))
            }
        } else {
            self.part_loaded(mu, entry, context)
        };
        self.update_statistics(context.time);
        Ok(exit)
    }

    /// The part is on the main MU now. Returns the exit to queue, if any.
    fn part_loaded(
        &mut self,
        mu: MoveableUnit,
        entry: usize,
        context: &mut EventContext,
    ) -> Option<EventTemplate> {
        let carrier = self
            .content
            .clone()
            .expect("an Assembly station loading a part holds its main MU");
        let station = self.base.object_id;
        if let Err(mu) = context.load(&carrier, mu, None, station) {
            let needed = 1;
            context.fail(RunError::LoadTooBig {
                carrier: carrier.id,
                station,
                needed,
                free: 0,
                time: context.time,
            });
            return Some(self.exit_event(mu.id, SimTime::ZERO));
        }
        let proc_time = self.proc_time;
        let now = context.time;
        let assembling = self.assembling_mut().expect("an Assembly station");
        assembling.loading = None;
        let entry = assembling.config.parts.get(entry).cloned();
        let done = assembling.needed.iter().all(|&needed| needed == 0);
        match assembling.config.start {
            Start::AllParts => {
                if let (PartsTime::Sum, Some(time)) = (
                    assembling.config.time,
                    entry.as_ref().and_then(|entry| entry.process_time),
                ) {
                    assembling.parts_time += time;
                }
                if done {
                    let work = assembling.main_work + assembling.parts_time;
                    let exit = self.start_work(carrier.id, work, context);
                    // A part it was receiving arrives even while it is interrupted, and work waits
                    // frozen until the interruption ends.
                    if self.is_interrupted() {
                        self.freeze_work(context);
                        None
                    } else {
                        Some(exit)
                    }
                } else {
                    self.wait_for_parts(context);
                    None
                }
            }
            Start::EachPart => {
                let time = entry
                    .and_then(|entry| entry.process_time)
                    .unwrap_or(proc_time);
                if self.is_interrupted() {
                    // A part it was receiving arrived while interrupted: keep the longer of any
                    // frozen work already on the main MU and this part's own time, to resume when
                    // back.
                    let remain = match self.finish {
                        Finish::Interrupted(left) => left.max(time),
                        _ => time,
                    };
                    self.finish = Finish::Interrupted(remain);
                    self.state = ProcessState::Processing;
                    self.entrancelocked = done;
                    context.record(OccurrenceKind::WorkStarted {
                        mu_id: carrier.id,
                        at: station,
                        duration: remain,
                    });
                    None
                } else {
                    let until = now + time;
                    let (end, queue) = match self.finish {
                        Finish::At(end) if end >= until => (end, false),
                        _ => (until, true),
                    };
                    self.finish = Finish::At(end);
                    self.state = ProcessState::Processing;
                    self.entrancelocked = done;
                    context.record(OccurrenceKind::WorkStarted {
                        mu_id: carrier.id,
                        at: station,
                        duration: end.saturating_sub(now),
                    });
                    if !done {
                        crate::flows::retries_for_blocked(&mut self.blockedlist, station, context);
                    }
                    queue.then(|| self.exit_event(carrier.id, end.saturating_sub(now)))
                }
            }
        }
    }

    /// An exit of an Assembly or Disassembly station: a part loaded or handed over, the main MU
    /// loaded, work done, or the run error it noted.
    pub(super) fn joined_exit(
        &mut self,
        ticket: ExitTicket,
        context: &mut EventContext,
        others: &mut OtherObjects<'_>,
    ) -> Result<(), RunTimeError> {
        if context.has_failure() {
            return Err(RunTimeError {});
        }
        if ticket.stop_count != self.stop_count {
            return Ok(());
        }
        if self.sends_parts() {
            if let Some((part, to)) = self
                .disassembling_mut()
                .and_then(|disassembling| disassembling.handing)
            {
                if part == ticket.mu_id {
                    return self.part_handed(part, to, context, others);
                }
            }
            if matches!(self.state, ProcessState::Loading | ProcessState::Unloading) {
                return self.handled(ticket, context, others);
            }
            return self.finished(ticket, context, others);
        }
        let Some(assembling) = self.assembling() else {
            return Ok(());
        };
        let main_in = assembling.main_in;
        if let Some(loading) = assembling.loading.as_ref().map(|loading| loading.mu.id) {
            if loading == ticket.mu_id {
                if self.is_interrupted() {
                    return Ok(());
                }
                let loading = self
                    .assembling_mut()
                    .and_then(|assembling| assembling.loading.take())
                    .expect("checked above");
                if let Some(exit) = self.part_loaded(loading.mu, loading.entry, context) {
                    context.schedule(exit);
                }
                return Ok(());
            }
        }
        if self.content.as_ref().map(|mu| mu.id) != Some(ticket.mu_id) {
            return Ok(());
        }
        if self.state == ProcessState::Unloading {
            return self.handled(ticket, context, others);
        }
        if !main_in {
            // Its main MU is loaded.
            return self.handled(ticket, context, others);
        }
        if self.is_interrupted() || self.finish != Finish::At(context.time) {
            return Ok(());
        }
        self.work_done(context, others)
    }

    /// The work it was doing is done: with `EachPart`, the main MU's own or the parts' so far.
    fn work_done(
        &mut self,
        context: &mut EventContext,
        others: &mut OtherObjects<'_>,
    ) -> Result<(), RunTimeError> {
        let assembling = self.assembling_mut().expect("an Assembly station");
        let each = assembling.config.start == Start::EachPart;
        let was_parts_phase = assembling.parts_phase;
        assembling.parts_phase = true;
        let needed = assembling.needed.iter().any(|&needed| needed > 0);
        let loading = assembling.loading.is_some();
        if each && (needed || loading) {
            self.finish = Finish::Unknown;
            if !loading {
                if was_parts_phase && self.entrancelocked {
                    // A part is already reserved and on its way in: keep the entrance locked until
                    // it arrives rather than opening the entrance to another.
                    self.set_state(ProcessState::Receiving, context);
                } else {
                    self.wait_for_parts(context);
                }
            }
            return Ok(());
        }
        self.finish = Finish::ReadySince(context.time);
        if let Some(mu_id) = self.content.as_ref().map(|mu| mu.id) {
            context.record(OccurrenceKind::WorkFinished {
                mu_id,
                at: self.base.object_id,
            });
        }
        if let Some(assembling) = self.assembling_mut() {
            assembling.main_in = false;
        }
        self.pass_on(context, others)
    }

    /// The first interruption of a stop freezes the part being loaded too.
    pub(super) fn joined_freeze(&mut self, context: &mut EventContext) {
        let now = context.time;
        let mut froze = false;
        if let Some(loading) = self
            .assembling_mut()
            .and_then(|assembling| assembling.loading.as_mut())
        {
            if let Finish::At(until) = loading.until {
                loading.until = Finish::Interrupted(until.saturating_sub(now));
                froze = true;
            }
        }
        if froze {
            self.stop_count += 1;
        }
    }

    /// The last interruption has ended: it picks up where it was stopped.
    pub(super) fn joined_resume(
        &mut self,
        context: &mut EventContext,
        others: &mut OtherObjects<'_>,
    ) -> Result<(), RunTimeError> {
        if matches!(
            self.state,
            ProcessState::Receiving | ProcessState::Unloading
        ) {
            return Ok(());
        }
        if self.sends_parts() {
            if self.content.is_some() && matches!(self.finish, Finish::ReadySince(_)) {
                return self.send_parts(context, others, None);
            }
            return self.resume_plain(context, others);
        }
        let now = context.time;
        let main = self.content.as_ref().map(|mu| mu.id);
        let mut exits = Vec::new();
        if let Finish::Interrupted(left) = self.finish {
            self.finish = Finish::At(now + left);
            if self.state != ProcessState::Loading {
                self.state = ProcessState::Processing;
            }
            if let Some(main) = main {
                exits.push((main, left));
            }
        }
        if let Some(loading) = self
            .assembling_mut()
            .and_then(|assembling| assembling.loading.as_mut())
        {
            if let Finish::Interrupted(left) = loading.until {
                loading.until = Finish::At(now + left);
                exits.push((loading.mu.id, left));
            }
        }
        for (mu_id, left) in exits {
            context.schedule(self.exit_event(mu_id, left));
        }
        match (self.state.clone(), self.content.is_some(), self.finish) {
            (ProcessState::WaitingForParts, _, _) => crate::flows::retries_for_blocked(
                &mut self.blockedlist,
                self.base.object_id,
                context,
            ),
            (ProcessState::Processing, _, _) if !self.entrancelocked && self.takes_parts() => {
                crate::flows::retries_for_blocked(
                    &mut self.blockedlist,
                    self.base.object_id,
                    context,
                )
            }
            (ProcessState::Processing | ProcessState::Loading, _, _) => {}
            (_, true, Finish::ReadySince(_)) | (_, false, _) => {
                return self.resume_plain(context, others)
            }
            _ => {}
        }
        Ok(())
    }

    /// User code takes its MU out (ADR 0029): an Assembly station's main MU leaves with what is on
    /// it, but not while a part is being loaded onto it.
    pub(super) fn joined_taken_out(
        &mut self,
        mu_id: u32,
        context: &mut EventContext,
    ) -> Result<(), crate::hooks::Refusal> {
        let station = self.base.object_id;
        if self.loading_part().is_some() {
            return Err(crate::hooks::Refusal::new(format!(
                "object {station} is loading a part onto MU {mu_id}"
            )));
        }
        self.stop_waiting(context.time);
        match self
            .handling
            .as_deref_mut()
            .and_then(|handling| handling.join.as_mut())
        {
            Some(Join::Assembly(assembling)) => {
                assembling.main_in = false;
                assembling.parts_phase = false;
                assembling.needed.iter_mut().for_each(|needed| *needed = 0);
            }
            Some(Join::Disassembly(disassembling)) => {
                if disassembling.handing.is_some() {
                    return Err(crate::hooks::Refusal::new(format!(
                        "object {station} is handing a part of MU {mu_id} over"
                    )));
                }
                disassembling.picked = false;
                disassembling.sending.clear();
            }
            None => {}
        }
        Ok(())
    }

    /// The exits a Disassembly station's carrier may leave by: those no unload entry names, or every
    /// one if each is named. `None` for any other Station.
    pub(super) fn carrier_exits(&self) -> Option<Vec<bool>> {
        let disassembly = self.join()?.as_disassembly()?;
        let mut allowed = vec![true; self.succ.len()];
        for entry in &disassembly.unload {
            if let Some(exit) = allowed.get_mut(usize::from(entry.exit)) {
                *exit = false;
            }
        }
        allowed.contains(&true).then_some(allowed)
    }

    /// Picks the MUs its unload entries name from the carrier's load, each entry in turn, the load
    /// walked depth first in place order: an MU picked leaves with what it carries, and an MU
    /// carrying one already picked isn't picked.
    fn pick(&mut self, context: &EventContext) {
        let Some(carrier) = self.content.as_ref().map(|mu| mu.id) else {
            return;
        };
        let Some(disassembling) = self.disassembling_mut() else {
            return;
        };
        disassembling.picked = true;
        let Some(loads) = context.loads() else { return };
        let mut picked: Vec<(u32, u16)> = Vec::new();
        for entry in &disassembling.config.unload {
            let limit = match entry.count {
                UnloadCount::UpTo(limit) => limit,
                UnloadCount::All => u32::MAX,
            };
            let mut taken = 0;
            let mut stack: Vec<u32> = loads
                .load_of(carrier)
                .iter()
                .rev()
                .map(|carried| carried.mu.id)
                .collect();
            while let Some(mu) = stack.pop() {
                if taken >= limit {
                    break;
                }
                if picked.iter().any(|&(already, _)| already == mu) {
                    continue;
                }
                let kind = loads
                    .load_of(loads.carrier_of(mu).unwrap_or(carrier))
                    .iter()
                    .find(|carried| carried.mu.id == mu)
                    .map(|carried| carried.mu.kind());
                let carries_picked = picked.iter().any(|&(part, _)| {
                    let mut on = loads.carrier_of(part);
                    while let Some(carrier) = on {
                        if carrier == mu {
                            return true;
                        }
                        on = loads.carrier_of(carrier);
                    }
                    false
                });
                if !carries_picked && kind.is_some_and(|kind| entry.select.takes(mu, kind, context)) {
                    picked.push((mu, entry.exit));
                    taken += 1;
                    continue;
                }
                stack.extend(loads.load_of(mu).iter().rev().map(|carried| carried.mu.id));
            }
        }
        disassembling.sending = picked;
    }

    /// Sends a Disassembly station's picked parts on, each to its exit as soon as it takes it, and
    /// then its carrier, by its own strategy among the exits no entry names. With `only`, it
    /// answers that successor's retry.
    pub(super) fn send_parts(
        &mut self,
        context: &mut EventContext,
        others: &mut OtherObjects<'_>,
        only: Option<u32>,
    ) -> Result<(), RunTimeError> {
        if self.content.is_none() {
            return self.resume_plain(context, others);
        }
        let picked_now = !self
            .disassembling_mut()
            .is_some_and(|disassembling| disassembling.picked);
        if picked_now {
            self.pick(context);
        }
        let since = match self.finish {
            Finish::ReadySince(since) => since,
            _ => context.time,
        };
        let station = self.base.object_id;
        let unload = self.unload_time();
        let succ = self.succ.clone();
        let disassembling = self.disassembling_mut().expect("a Disassembly station");
        if let Some((_, to)) = disassembling.handing {
            // Handing a part over: the retry waits for the next pass, keeping its place.
            if let Some(from) = only {
                if from != to {
                    others.get_mut(from).add_blocked(station, since, true);
                }
            }
            return Ok(());
        }
        let was_sending = !disassembling.sending.is_empty() || picked_now;
        let mut at = 0;
        let mut refused = false;
        while let Some(&(part, exit)) = self
            .disassembling_mut()
            .and_then(|disassembling| disassembling.sending.get(at))
        {
            let Some(&to) = succ.get(usize::from(exit)) else {
                at += 1;
                continue;
            };
            if only.is_some_and(|from| from != to) {
                at += 1;
                continue;
            }
            let kind = context
                .loads()
                .and_then(|loads| {
                    loads.carrier_of(part).and_then(|carrier| {
                        loads
                            .load_of(carrier)
                            .iter()
                            .find(|carried| carried.mu.id == part)
                    })
                })
                .map_or(0, |carried| carried.mu.kind());
            let offer = Offer {
                kind,
                mu: part,
                from: station,
                from_belt: false,
                crosswise: false,
            };
            let successor = others.get(to);
            let takes = if successor.asks_which_mu() {
                successor.accepts_with(&offer, context.time, context)
            } else {
                successor.is_entrance_allowed()
            };
            if !takes {
                refused = true;
                let successor = others.get_mut(to);
                successor.add_blocked(station, since, only.is_some());
                if only.is_none() {
                    if let Some(wake) = successor.wake_on_listing() {
                        context.schedule(wake);
                    }
                }
                at += 1;
                continue;
            }
            let disassembling = self.disassembling_mut().expect("a Disassembly station");
            disassembling.sending.remove(at);
            let more = disassembling
                .sending
                .iter()
                .any(|&(_, exit)| succ.get(usize::from(exit)) == Some(&to));
            others
                .get_mut(to)
                .relist_blocked(station, more.then_some(since));
            if unload > SimTime::ZERO {
                if let Some(disassembling) = self.disassembling_mut() {
                    disassembling.handing = Some((part, to));
                }
                others.get_mut(to).reserve(part, context);
                self.set_state(ProcessState::Unloading, context);
                self.finish = Finish::ReadySince(since);
                context.record(OccurrenceKind::Handling {
                    mu_id: part,
                    at: station,
                    loading: false,
                    duration: unload,
                });
                context.schedule(self.exit_event(part, unload));
                return Ok(());
            }
            self.hand_part(part, to, context, others)?;
        }
        let empty = self
            .disassembling_mut()
            .is_none_or(|disassembling| disassembling.sending.is_empty());
        if !empty {
            if refused && self.state != ProcessState::Blocked {
                self.set_state(ProcessState::Blocked, context);
            }
            return Ok(());
        }
        // Every part has gone: the carrier is next, offered afresh once the last part has left.
        self.pass_carrier(context, others, if was_sending { None } else { only })
    }

    /// The part's unload time is over: it goes to the successor that reserved its place, and the
    /// next parts follow.
    fn part_handed(
        &mut self,
        part: u32,
        to: u32,
        context: &mut EventContext,
        others: &mut OtherObjects<'_>,
    ) -> Result<(), RunTimeError> {
        if let Some(disassembling) = self.disassembling_mut() {
            disassembling.handing = None;
        }
        self.state = ProcessState::Idle;
        self.hand_part(part, to, context, others)?;
        if self.is_interrupted() {
            return Ok(());
        }
        self.send_parts(context, others, None)
    }

    /// Takes the part off its carrier and hands it to `to`, which takes it now.
    fn hand_part(
        &mut self,
        part: u32,
        to: u32,
        context: &mut EventContext,
        others: &mut OtherObjects<'_>,
    ) -> Result<(), RunTimeError> {
        let station = self.base.object_id;
        let Some(mu) = context.unload(part, station) else {
            return Ok(());
        };
        if let Some(disassembling) = self.disassembling_mut() {
            disassembling.parts += 1;
        }
        context.moved(&mu, station, to);
        others.get_mut(to).arriving(station, false);
        let entered = if context.decides_times() {
            let giver = crate::rules::Peer {
                id: station,
                keeper: &self.statistics,
                kind: crate::ObjectKind::Station,
            };
            crate::materialflow_objects::model_object::enter_deciding_time(
                others, to, giver, mu, false, context,
            )
        } else {
            others.get_mut(to).enter(mu, context)
        };
        if let Some(entered) = entered.map_err(|_| RunTimeError {})? {
            context.schedule(entered);
        }
        Ok(())
    }

    /// Sends the carrier on, by its own strategy among the exits no unload entry names, as a
    /// Station passes its MU on.
    fn pass_carrier(
        &mut self,
        context: &mut EventContext,
        others: &mut OtherObjects<'_>,
        only: Option<u32>,
    ) -> Result<(), RunTimeError> {
        if self.unload_time() > SimTime::ZERO {
            return self.unload(context, others, only);
        }
        // Every exit, if the unload entries name them all. Never the Station's own move, whose
        // copies stay inlined on every model's per-event path with one caller each.
        let allowed = self.carrier_exits().unwrap_or_else(|| vec![true; self.succ.len()]);
        let moved = crate::flows::move_among(self, context, others, &allowed, only).map_err(|_| RunTimeError {})?;
        match moved {
            Some(entered) => {
                self.entrancelocked = false;
                self.set_state(ProcessState::Idle, context);
                self.notify_blocked_predecessors(context)
                    .map_err(|_| RunTimeError {})?;
                context.schedule(entered);
            }
            None if self.content.is_none() => {
                self.entrancelocked = false;
                self.set_state(ProcessState::Idle, context);
                self.notify_blocked_predecessors(context)
                    .map_err(|_| RunTimeError {})?;
            }
            None if self.awaits_code() => {}
            None => {
                self.set_state(ProcessState::Blocked, context);
                self.entrancelocked = true;
            }
        }
        Ok(())
    }

    /// What it reports about its parts, if it is an Assembly or Disassembly station.
    pub(super) fn joining_state(&self, now: SimTime) -> Option<Box<JoiningState>> {
        Some(Box::new(match self.join()? {
            Join::Assembly(assembling) => {
                let waiting = assembling
                    .waiting_since_idle
                    .map_or(SimTime::ZERO, |since| {
                        self.statistics.read(now).time_idle.saturating_sub(since)
                    });
                JoiningState {
                    assembles: true,
                    needed: if assembling.main_in {
                        assembling.needed.clone()
                    } else {
                        Vec::new()
                    },
                    sending: Vec::new(),
                    parts: assembling.parts,
                    time_waiting_for_parts: assembling.time_waiting + waiting,
                }
            }
            Join::Disassembly(disassembling) => JoiningState {
                assembles: false,
                needed: Vec::new(),
                sending: disassembling.sending.clone(),
                parts: disassembling.parts,
                time_waiting_for_parts: SimTime::ZERO,
            },
        }))
    }
}
