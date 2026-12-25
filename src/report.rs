//! What a simulation run reports: occurrences and state. Views and tests consume
//! these instead of reaching into material-flow objects or engine events.

use crate::event::ProfileIndex;
use crate::flows::{ProcessState, TimeBasis};
use crate::statistics::{BeltStatistics, FillStatistics, MeasuringPeriods, ObjectStatistics};
use crate::time::SimTime;

/// Something that happened in the model at a point in simulation time.
#[derive(Debug, Clone, PartialEq)]
pub struct Occurrence {
    pub time: SimTime,
    pub kind: OccurrenceKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OccurrenceKind {
    RunInitialised,
    /// `duration` is how long until the MU is ready to leave the Source.
    /// `kind` is its MU kind, its place in the model's table of them (ADR 0021).
    MuCreated { mu_id: u32, at: u32, duration: SimTime, kind: crate::flows::MuKindId },
    MuMoved { mu_id: u32, from: u32, to: u32 },
    /// `lead_time` runs from the MU leaving its Source until it entered this Drain.
    MuLeft { mu_id: u32, at: u32, lead_time: SimTime },
    /// `duration` is the process time, not counting any stop.
    WorkStarted { mu_id: u32, at: u32, duration: SimTime },
    WorkFinished { mu_id: u32, at: u32 },
    /// A Station began to load the MU it took in, before its work, or to unload its finished MU
    /// to the successor that reserved a place for it, which takes it after `duration`, its
    /// `MuMoved` (ADR 0034).
    Handling { mu_id: u32, at: u32, loading: bool, duration: SimTime },
    /// An Indexing table began to index: every place moves on together, done after `duration`, when
    /// it records `Indexed` (ADR 0034).
    Indexing { object_id: u32, duration: SimTime },
    /// An Indexing table has indexed: every MU on it is one place further on.
    Indexed { object_id: u32 },
    Blocked { object_id: u32 },
    Unblocked { object_id: u32 },
    /// The object reserved a place for the MU `mu_id`, which a conveyor is handing over, and is
    /// receiving it until the MU's booking point arrives, which is its `MuMoved` (ADR 0023).
    Reserved { object_id: u32, mu_id: u32 },
    /// An MU on a conveyor began to move or stand: where its front is now, in metres from the
    /// conveyor's start, its speed in metres per second, 0 standing, its MU kind, and whether it
    /// lies crosswise, its width along its way. A view works out where it is later from this, until
    /// the next for it (ADR 0022).
    /// On a cross conveyor, `from_side` is the side its way starts from, and `front` counts from
    /// there: its entry side, or for a turned MU, the side opposite the one it leaves by.
    MotionPlanned { mu_id: u32, at: u32, front: f32, speed: f32, kind: crate::flows::MuKindId, crosswise: bool, from_side: Option<crate::materialflow_objects::Side> },
    /// A failure, stop or pause began. The object is interrupted while any interruption is active, so
    /// overlapping ones are one stop.
    /// `profile` is the failure profile's index in the object's list, for a random failure.
    InterruptionBegan { object_id: u32, cause: Interruption, profile: Option<ProfileIndex> },
    InterruptionEnded { object_id: u32, cause: Interruption, profile: Option<ProfileIndex> },
    /// A rule or user code decided for the MU at the object `at` (ADR 0030's decision record):
    /// the next of the run's decisions, which `SimulationRun::take_decisions` gives in the same
    /// order, holds what it read and what it answered. Recorded only when asked for by name, never
    /// by `Recording::ALL`. The decision itself is kept apart, so an occurrence owns nothing on the
    /// heap: one that did made every recording run about 14% slower, dropping occurrences included.
    Decided {
        mu_id: u32,
        at: u32,
    },
    /// The MU `mu`, of MU kind `kind`, went onto `carrier` at the carrier's `place`, counted from 0,
    /// at the object `at` (ADR 0036). Where it was, it has gone from; it is on the carrier now.
    Loaded {
        carrier: u32,
        mu: u32,
        place: u32,
        kind: crate::flows::MuKindId,
        at: u32,
    },
    /// The MU `mu` came off `carrier` at the object `at`, with its own load still on it, and is
    /// held by `at` until its `MuMoved` (ADR 0036).
    Unloaded {
        carrier: u32,
        mu: u32,
        at: u32,
    },
    /// An Assembly station began to wait for parts for the main MU it holds (ADR 0036).
    WaitingForParts {
        object_id: u32,
    },
}

/// The kinds of occurrence, for choosing which to record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceType {
    RunInitialised,
    MuCreated,
    MuMoved,
    MuLeft,
    WorkStarted,
    WorkFinished,
    Blocked,
    Unblocked,
    InterruptionBegan,
    InterruptionEnded,
    Reserved,
    MotionPlanned,
    Handling,
    Indexing,
    Indexed,
    /// A decision of the decision record, which `Recording::ALL` leaves out.
    Decided,
    /// User code's log lines (ADR 0029), which are no occurrences: a run keeps them beside the
    /// occurrences, for `SimulationRun::take_log_lines`, only while its recording names this.
    /// `Recording::ALL` leaves it out.
    Logged,
    Loaded,
    Unloaded,
    WaitingForParts,
}

impl OccurrenceKind {
    /// The objects it says something happened at, whose values may have changed: for observers
    /// (ADR 0038), which reread those of them they watch.
    pub(crate) fn objects(&self) -> [Option<u32>; 2] {
        match *self {
            OccurrenceKind::MuMoved { from, to, .. } => [Some(from), Some(to)],
            OccurrenceKind::MuCreated { at, .. }
            | OccurrenceKind::MuLeft { at, .. }
            | OccurrenceKind::WorkStarted { at, .. }
            | OccurrenceKind::WorkFinished { at, .. }
            | OccurrenceKind::Handling { at, .. }
            | OccurrenceKind::MotionPlanned { at, .. }
            | OccurrenceKind::Loaded { at, .. }
            | OccurrenceKind::Unloaded { at, .. } => [Some(at), None],
            OccurrenceKind::Indexing { object_id, .. }
            | OccurrenceKind::Indexed { object_id }
            | OccurrenceKind::Blocked { object_id }
            | OccurrenceKind::Unblocked { object_id }
            | OccurrenceKind::Reserved { object_id, .. }
            | OccurrenceKind::InterruptionBegan { object_id, .. }
            | OccurrenceKind::InterruptionEnded { object_id, .. }
            | OccurrenceKind::WaitingForParts { object_id } => [Some(object_id), None],
            OccurrenceKind::RunInitialised | OccurrenceKind::Decided { .. } => [None, None],
        }
    }

    pub fn occurrence_type(&self) -> OccurrenceType {
        match self {
            OccurrenceKind::RunInitialised => OccurrenceType::RunInitialised,
            OccurrenceKind::MuCreated { .. } => OccurrenceType::MuCreated,
            OccurrenceKind::MuMoved { .. } => OccurrenceType::MuMoved,
            OccurrenceKind::MuLeft { .. } => OccurrenceType::MuLeft,
            OccurrenceKind::WorkStarted { .. } => OccurrenceType::WorkStarted,
            OccurrenceKind::WorkFinished { .. } => OccurrenceType::WorkFinished,
            OccurrenceKind::Blocked { .. } => OccurrenceType::Blocked,
            OccurrenceKind::Unblocked { .. } => OccurrenceType::Unblocked,
            OccurrenceKind::InterruptionBegan { .. } => OccurrenceType::InterruptionBegan,
            OccurrenceKind::InterruptionEnded { .. } => OccurrenceType::InterruptionEnded,
            OccurrenceKind::Reserved { .. } => OccurrenceType::Reserved,
            OccurrenceKind::MotionPlanned { .. } => OccurrenceType::MotionPlanned,
            OccurrenceKind::Decided { .. } => OccurrenceType::Decided,
            OccurrenceKind::Handling { .. } => OccurrenceType::Handling,
            OccurrenceKind::Indexing { .. } => OccurrenceType::Indexing,
            OccurrenceKind::Indexed { .. } => OccurrenceType::Indexed,
            OccurrenceKind::Loaded { .. } => OccurrenceType::Loaded,
            OccurrenceKind::Unloaded { .. } => OccurrenceType::Unloaded,
            OccurrenceKind::WaitingForParts { .. } => OccurrenceType::WaitingForParts,
        }
    }
}

/// Which kinds of occurrence a run keeps. A run keeps none unless asked, because data per MU is
/// the only thing that grows with simulated length. It can change at any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recording(u32);

impl Recording {
    pub const NOTHING: Recording = Recording(0);
    /// Every occurrence of the material flow: all but the decision record's and code's log lines,
    /// which a run keeps only when asked for them by name (`with`).
    pub const ALL: Recording = Recording(!(1 << OccurrenceType::Decided as u32 | 1 << OccurrenceType::Logged as u32));

    pub fn only(types: &[OccurrenceType]) -> Recording {
        Recording(types.iter().fold(0, |bits, &occurrence_type| bits | 1 << occurrence_type as u32))
    }

    /// The kinds that say an object's state, MUs held or process time may have changed: what a
    /// run with observers records, whatever else it was asked to (ADR 0038).
    pub(crate) const CHANGES: Recording = {
        use OccurrenceType::*;
        let kinds = [MuCreated, MuMoved, MuLeft, WorkStarted, WorkFinished, Blocked, Unblocked, InterruptionBegan, InterruptionEnded, Reserved, MotionPlanned, Handling, Indexing, Indexed, Loaded, Unloaded, WaitingForParts];
        let mut bits = 0;
        let mut at = 0;
        while at < kinds.len() {
            bits |= 1 << kinds[at] as u32;
            at += 1;
        }
        Recording(bits)
    };

    /// Both together.
    pub(crate) const fn and(self, other: Recording) -> Recording {
        Recording(self.0 | other.0)
    }

    /// Whether it keeps every kind `other` keeps.
    pub(crate) const fn covers(self, other: Recording) -> bool {
        self.0 & other.0 == other.0
    }

    /// The same, keeping this kind too.
    pub const fn with(self, occurrence_type: OccurrenceType) -> Recording {
        Recording(self.0 | 1 << occurrence_type as u32)
    }

    /// Whether it keeps this kind.
    #[inline]
    pub fn keeps(self, occurrence_type: OccurrenceType) -> bool {
        self.0 & (1 << occurrence_type as u32) != 0
    }

    /// Costs one predictable check on the per-event path when nothing is recorded.
    #[inline]
    pub fn includes(self, kind: &OccurrenceKind) -> bool {
        self.0 != 0 && self.0 & (1 << kind.occurrence_type() as u32) != 0
    }
}

/// Why a material-flow object is interrupted: one kind of interruption (ADR 0020). Listed from
/// most to least serious, which is how state picks one to report when several are active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Interruption {
    /// A random failure.
    Failed,
    /// Stopped by hand, and ended by hand. It counts as a failure in statistics.
    Stopped,
    /// A planned interruption, which doesn't count against availability.
    Paused,
}

impl Interruption {
    /// Every cause, most serious first.
    pub const ALL: [Interruption; 3] = [Interruption::Failed, Interruption::Stopped, Interruption::Paused];

    /// The cause's place in `ALL`.
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// One active interruption of an object, and when it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveInterruption {
    pub cause: Interruption,
    pub since: SimTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Source,
    Station,
    Buffer,
    Drain,
    Conveyor,
    /// A conveyor with four sides that turns MUs by where they go (spec issue 148).
    CrossConveyor,
    /// A table or a list (ADR 0044), which takes part in nothing.
    Table,
}

/// How many MUs an object can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capacity {
    Limited(u64),
    /// A Buffer that takes every MU. It grows as far as it's filled (ADR 0019).
    Unlimited,
}

impl Capacity {
    /// The number of MUs at which the object is full, which an unlimited one never reaches.
    pub fn limit(self) -> u64 {
        match self {
            Capacity::Limited(limit) => limit,
            Capacity::Unlimited => u64::MAX,
        }
    }
}

/// An MU in work in a Station, and how much work is left on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkLeft {
    pub mu_id: u32,
    pub left: SimTime,
}

/// What an object reports about one of its failure profiles.
#[derive(Debug, Clone, PartialEq)]
pub struct FailureProfileState {
    /// Its place in the object's list, which failure events and occurrences name it by. Profiles
    /// that never fail (100% available) are left out, so this can skip numbers.
    pub index: u8,
    pub name: String,
    pub availability: f32,
    /// How many failures of this profile began since statistics began.
    pub failures: u64,
    /// How long it has failed since statistics began, a failure in progress included.
    pub time_failed: SimTime,
    /// Since when it has been failing, if it is.
    pub failing_since: Option<SimTime>,
    /// What counts down to its next failure.
    pub time_basis: TimeBasis,
    /// The time counted on its basis while it wasn't failing, since statistics began: all time
    /// but its own failures on simulation time, less pauses on working time, and the object's busy
    /// time on processing time.
    pub up: SimTime,
}

impl FailureProfileState {
    /// Its achieved availability on its own time basis, up / (up + failed), which converges to the
    /// availability configured. None until any time has counted.
    pub fn availability(&self) -> Option<f64> {
        let total = (self.up + self.time_failed).as_millis();
        (total > 0).then(|| self.up.as_millis() as f64 / total as f64)
    }
}

/// What one material-flow object reports about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectState {
    pub id: u32,
    pub kind: ObjectKind,
    /// Ids of the MUs the object currently holds, for a Buffer in the order they came in.
    pub contents: Vec<u32>,
    /// The MU kind of each MU in `contents`, in the same order (ADR 0021), so a view draws each at
    /// its own size wherever it is.
    pub content_kinds: Vec<crate::flows::MuKindId>,
    /// What it is doing. A Buffer is `Idle` when empty, `Processing` while it holds MUs, and
    /// `Blocked` when an MU that may leave can't.
    pub process: ProcessState,
    /// The most serious active interruption, if the object is interrupted.
    pub interrupted: Option<Interruption>,
    /// Every active interruption, most serious first, with when it began. A view needs them all,
    /// so that it still knows the object is interrupted after the most serious one ends.
    pub interruptions: Vec<ActiveInterruption>,
    /// Time left until the object's current work completes, frozen during a stop. For a Station
    /// with several MUs in work, the soonest.
    pub remaining: Option<SimTime>,
    /// Each MU in work in a Station and the work left on it, frozen during a stop, in the order
    /// they came in. Empty for other objects.
    pub work: Vec<WorkLeft>,
    pub blocked_predecessors: Vec<u32>,
    pub successors: Vec<u32>,
    /// How many MUs a Station or Buffer can hold. 0 for a Source or Drain.
    pub capacity: Capacity,
    /// How long a Station works on one MU, now. `None` for other objects.
    pub process_time: Option<SimTime>,
    /// The process time in the Station's default state, which Reset returns to.
    pub configured_process_time: Option<SimTime>,
    pub statistics: ObjectStatistics,
    /// How many MUs a Station worked on for their work plan's step or their detour, and how many
    /// on their way somewhere else (spec issue 148), since statistics began. `None` for other
    /// objects. Beside the statistics, which every object keeps, so no other object grows.
    pub plan: Option<crate::routing::PlanCounts>,
    /// Each failure profile's figures, in the order of the object's list. Empty for an object with
    /// none, which then allocates nothing for it.
    pub failure_profiles: Vec<FailureProfileState>,
    /// How full a Buffer was: the fewest MUs it held and its histogram. `None` for other objects,
    /// which then allocate nothing for it.
    pub fill: Option<Box<FillStatistics>>,
    /// How much of its length a conveyor's MUs took and how long they took to cross it. `None` for
    /// other objects, which then allocate nothing for it. Its `fill` is the conveyor's too.
    pub belt: Option<Box<BeltStatistics>>,
    /// Each MU on a conveyor, front first, and how it moves now. Empty for other objects, which
    /// then allocate nothing for it.
    pub positions: Vec<BeltPosition>,
    /// A cross conveyor's own figures: its switching time and the MUs out of each side (spec issue
    /// 148). `None` for every other object, which then allocates nothing for it.
    pub cross: Option<Box<crate::materialflow_objects::CrossStatistics>>,
    /// An Indexing table's places and the MU on each (ADR 0034). Only an Indexing table has it.
    pub table: Option<Box<TableState>>,
    /// What an Assembly or Disassembly station is doing with parts (ADR 0036). Only they have it.
    pub joining: Option<Box<JoiningState>>,
    /// How many MUs a Source with a limit has made, and its limit (ADR 0036). Only such a Source has
    /// it.
    pub made: Option<SourceMade>,
}

/// What an Assembly or Disassembly station reports beyond a Station's state (ADR 0036).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JoiningState {
    /// Loads parts onto a main MU, or takes them off a carrier.
    pub assembles: bool,
    /// An Assembly station: the parts each of its part entries still needs for the main MU it
    /// holds, in the entries' order. Empty without one.
    pub needed: Vec<u32>,
    /// A Disassembly station: the MUs it has taken off its carrier's load and still has to send
    /// on, in the order chosen, each with the exit, counted from 0, it goes to.
    pub sending: Vec<(u32, u16)>,
    /// How many parts it loaded, or sent on, since statistics began.
    pub parts: u64,
    /// How long it waited for parts since statistics began, the wait in progress included. The
    /// statistics count it as idle, which waiting for parts is to the bottleneck rule.
    pub time_waiting_for_parts: SimTime,
}

/// How many MUs a Source with a limit has made since Init, and its limit (ADR 0036).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceMade {
    pub made: u64,
    pub limit: u64,
}

/// What a carrier carries directly, in place order (ADR 0036).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadState {
    pub carrier: u32,
    pub carried: Vec<CarriedState>,
}

/// One MU on a carrier, at its place, counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarriedState {
    pub place: u32,
    pub mu_id: u32,
    pub kind: crate::flows::MuKindId,
}

/// An Indexing table's places as they are now (ADR 0034): the MU on each, from place 1, where
/// MUs are loaded and unloaded, and whether the table is indexing, its places moving on together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableState {
    pub places: Vec<Option<u32>>,
    /// Counted from 0.
    pub load_place: u16,
    pub unload_place: u16,
    pub indexing: bool,
    pub figures: TableFigures,
}

/// An Indexing table's cycles since statistics began (ADR 0034): each from one indexing's end to
/// the next's, its dwell the part before that indexing began, so they add up over a stretch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TableFigures {
    pub cycles: u64,
    pub time_cycling: SimTime,
    pub time_dwelling: SimTime,
}

impl TableFigures {
    pub fn mean_cycle(&self) -> Option<SimTime> {
        (self.cycles > 0).then(|| SimTime::from_millis(self.time_cycling.as_millis() / self.cycles))
    }

    pub fn mean_dwell(&self) -> Option<SimTime> {
        (self.cycles > 0).then(|| SimTime::from_millis(self.time_dwelling.as_millis() / self.cycles))
    }
}

/// Where an MU on a conveyor is at a state's time and how it moves (ADR 0022).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeltPosition {
    pub mu_id: u32,
    /// Where its front is, in metres from the conveyor's start.
    pub front: f64,
    /// Metres per second, 0 standing.
    pub speed: f64,
    pub kind: crate::flows::MuKindId,
    /// It lies across its way, having turned at a cross conveyor: its width lies along the belt.
    pub crosswise: bool,
    /// On a cross conveyor, the side its way starts from, which `front` counts from.
    pub from_side: Option<crate::materialflow_objects::Side>,
}

/// The full current state of a simulation run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunState {
    pub time: SimTime,
    pub initialised: bool,
    /// When the objects' statistics began: t=0, or the last time they were cleared.
    pub statistics_since: SimTime,
    pub objects: Vec<ObjectState>,
    /// Each object's figures over the complete measuring periods since statistics began, when
    /// the run measures in periods. See `SimulationRun::set_measuring_period`.
    pub periods: Option<MeasuringPeriods>,
    /// What each watch the run was given has seen since statistics began (ADR 0030): how many MUs
    /// broke it and the first. Empty for a run that watches nothing. See `SimulationRun::watch`.
    pub watches: Vec<crate::watch::WatchState>,
    /// What each carrier in the run carries, nested carriers included, in order of the carriers'
    /// ids (ADR 0036). Empty for a run whose carriers carry nothing.
    pub loads: Vec<LoadState>,
    /// Every MU in the run with attributes and their values, by id (ADR 0036). Empty for a model
    /// that declares none.
    pub attributes: Vec<crate::attributes::MuAttributes>,
    /// Every object with attributes of its own and their values, by id (ADR 0044). Empty for a
    /// model that declares none.
    pub object_attributes: Vec<crate::attributes::ObjectAttributes>,
    /// Every table (ADR 0044), by id, its rows shared with the run rather than copied. Empty for a
    /// model without any.
    pub tables: Vec<crate::tables::TableRows>,
    /// How far each Source working off an order list has come (ADR 0044), by id. Empty for a model
    /// without any.
    pub orders: Vec<crate::orders::OrderProgress>,
    /// The texts the run added to its model's, as code or a user set a text attribute to one the
    /// model doesn't have: a value past the model's texts is the place of one of these.
    pub added_texts: Vec<String>,
    /// Each MU class's figures since statistics began (ADR 0036), in the order the run was given
    /// them. Empty for a run that counts none. See `SimulationRun::count_mu_classes`.
    pub mu_classes: Vec<crate::mu_classes::MuClassFigures>,
}

impl RunState {
    /// What the carrier carries directly, in place order: empty if it carries nothing.
    pub fn load_of(&self, carrier: u32) -> &[CarriedState] {
        self.loads
            .binary_search_by_key(&carrier, |load| load.carrier)
            .map_or(&[], |at| self.loads[at].carried.as_slice())
    }
}
